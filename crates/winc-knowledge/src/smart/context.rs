//! Build an in-memory index once per project/work-kind pair. The search terms
//! come only from the cleaned text being sent, never from other batches.
use super::policy::graph_ok;
use super::*;
use serde_json::{Value, json};
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};

const ARTICLE_BYTES: usize = 8 * 1024;
const MAX_DOCS: usize = 12;

fn words(text: &str, mut visit: impl FnMut(String)) {
    let mut previous = None;
    for c in text.chars() {
        if matches!(c,'\u{3400}'..='\u{9fff}'|'\u{20000}'..='\u{2ffff}') {
            if let Some(p) = previous {
                visit(format!("{p}{c}"));
            }
            previous = Some(c);
        } else {
            previous = None;
        }
    }
    for word in text.split(|c: char| !c.is_ascii_alphanumeric() && c != '_') {
        if (2..=80).contains(&word.len()) && word.bytes().any(|b| b.is_ascii_alphabetic()) {
            visit(word.to_ascii_lowercase());
        }
    }
}

#[derive(Default)]
pub(super) struct Context<'a> {
    docs: Vec<(&'a Article, Value, usize)>,
    postings: HashMap<String, Vec<(usize, usize)>>,
}

impl<'a> Context<'a> {
    pub fn new(s: &'a State, cfg: &SmartSettings, project: Id, kind: WorkKind) -> Self {
        let mut result = Self::default();
        for a in &s.articles {
            // An update must see the complete prior article, never a clipped version.
            if a.project != project
                || a.body.len() + a.title.len() > ARTICLE_BYTES
                || !graph_ok(s, cfg, project, kind, [a.id], 0)
                || sensitive(&a.title)
                || sensitive(&a.body)
            {
                continue;
            }
            let doc = json!({"id":a.id,"version":a.version,"title":a.title,"body":a.body});
            let len = doc.to_string().len() + 1;
            if len + 1 > ARTICLE_BYTES {
                continue;
            }
            let index = result.docs.len();
            result.docs.push((a, doc, len));
            let mut terms = HashMap::new();
            words(&a.body, |word| {
                terms.insert(word, 1);
            });
            for tag in &a.tags {
                words(tag, |word| {
                    terms.insert(word, 5);
                });
            }
            words(&a.title, |word| {
                terms.insert(word, 8);
            });
            for (word, weight) in terms {
                result
                    .postings
                    .entry(word)
                    .or_default()
                    .push((index, weight));
            }
        }
        result
    }

    pub fn select(&self, logs: &[Value]) -> Vec<Value> {
        if self.docs.is_empty() {
            return Vec::new();
        }
        let mut scores = vec![0usize; self.docs.len()];
        let mut seen = HashSet::new();
        for row in logs {
            words(row["text"].as_str().unwrap_or_default(), |word| {
                let Some(hits) = self.postings.get(&word) else {
                    return;
                };
                let factor = if word.is_ascii() { 2 } else { 1 };
                if !seen.insert(word) {
                    return;
                }
                // Favor distinctive terms over common words. Use only integer
                // addition; random HashMap iteration cannot alter the ranking.
                let rarity = 1 + (self.docs.len() / hits.len()).ilog2() as usize;
                for &(index, weight) in hits {
                    scores[index] += weight * factor * rarity;
                }
            });
        }
        let mut ranked = (0..self.docs.len()).collect::<Vec<_>>();
        ranked.sort_unstable_by_key(|&index| {
            let a = self.docs[index].0;
            (Reverse(scores[index]), !a.pinned, Reverse(a.updated), a.id)
        });
        let mut result = Vec::new();
        let mut size = 1;
        for index in ranked {
            let (_, doc, len) = &self.docs[index];
            if size + len > ARTICLE_BYTES {
                continue;
            }
            size += len;
            result.push(doc.clone());
            if result.len() >= MAX_DOCS {
                break;
            }
        }
        result
    }
}
