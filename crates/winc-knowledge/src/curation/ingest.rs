//! Keep a local evidence row per revision. A continued session contributes its
//! suffix only. Earlier edits, confirmations and time entries are never reset.
use super::*;
use crate::{Activity, Source, sources::Record};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

fn fingerprint(text: &str) -> String {
    format!("{:x}", Sha256::digest(text.as_bytes()))
}

pub(super) fn ingest(
    s: &mut State,
    c: &SmartSettings,
    scope: &SmartScope,
    records: Vec<Record>,
) -> Result<(usize, usize), String> {
    let mut added = 0;
    let mut skipped = 0;
    let mut latest = BTreeMap::new();
    let mut native = BTreeSet::new();
    for a in &s.activities {
        if a.source != Source::Session {
            continue;
        }
        if a.source_key.starts_with("smart/") {
            if !a.session.is_empty() {
                latest.insert(a.session.clone(), a.project);
            }
        } else if !a.session.is_empty() {
            native.insert(sources::session_key(&a.session));
        }
    }
    let mut seen = BTreeSet::new();
    for record in records {
        let Record {
            index,
            origin,
            key,
            workspace,
            updated,
            text,
        } = record;
        // An external mirror cannot bypass restrictions on the native transcript.
        if native.contains(&key)
            || !c.sources.get(index).copied().unwrap_or(false)
            || text.trim().is_empty()
            || seen.contains(&key)
        {
            continue;
        }
        let project = if workspace.as_os_str().is_empty() {
            c.unbound_project
        } else {
            s.project_for(&workspace)
        };
        if project == 0
            || !c.projects.contains(&project)
            || matches!(scope, SmartScope::Project(id) if project!=*id)
            || latest.get(&key).is_some_and(|p| *p != project)
        {
            skipped += 1;
            continue;
        }
        seen.insert(key.clone());
        let mark = format!("ai/import/{project}/{key}");
        let hash = fingerprint(&text);
        let prior = s.checkpoints.get(&mark).and_then(|t| t.split_once('/'));
        if prior.is_some_and(|(_, digest)| digest == hash) {
            continue;
        }
        let suffix = prior.and_then(|(size, digest)| {
            let n = size.parse::<usize>().ok()?;
            if fingerprint(text.get(..n)?) == digest {
                text.get(n..)
            } else {
                None
            }
        });
        let body = suffix.unwrap_or(&text).trim();
        if body.is_empty() {
            continue;
        }
        let tag = match (prior, suffix) {
            (None, _) => "会话",
            (_, Some(_)) => "续聊",
            _ => "修订",
        };
        let summary = body
            .lines()
            .next()
            .unwrap_or_default()
            .chars()
            .take(140)
            .collect::<String>();
        let short = key
            .strip_prefix("session:")
            .unwrap_or(&key)
            .chars()
            .take(12)
            .collect::<String>();
        let (day, time) = local_at(if updated > 0 { updated } else { now() });
        let a = Activity {
            project,
            source: Source::Session,
            profile: origin.clone(),
            import_scope: c.source_paths[index].clone(),
            source_key: format!("smart/{index}/{key}/{hash}/{}", s.sequence),
            session: key,
            workspace,
            day,
            time,
            text: summary,
            original: body.to_owned(),
            evidence: format!("{origin} · {tag} · {short}"),
            ..Default::default()
        };
        s.save_activity(a)?;
        s.checkpoints.insert(mark, format!("{}/{hash}", text.len()));
        added += 1;
    }
    Ok((added, skipped))
}
