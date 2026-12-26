use super::policy::same_title;
use super::*;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Answer {
    candidates: Vec<Suggestion>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Suggestion {
    article: Id,
    title: String,
    #[serde(default)]
    tags: Vec<String>,
    body: String,
    reason: String,
    sources: Vec<Id>,
    #[serde(default)]
    references: Vec<Id>,
}

fn safe(value: &str, limit: usize, multiline: bool) -> bool {
    !value.trim().is_empty()
        && value.chars().count() <= limit
        && !value
            .chars()
            .any(|c| c.is_control() && !(multiline && matches!(c, '\r' | '\n' | '\t')))
        && !sensitive(value)
}

fn same_body(left: &str, right: &str) -> bool {
    left.split_whitespace().eq(right.split_whitespace())
}

fn stage(
    s: &State,
    b: &Batch,
    mut reply: Suggestion,
    pending: &[Candidate],
) -> Result<Option<Candidate>, String> {
    if !safe(&reply.title, 120, false)
        || !safe(&reply.body, 24000, true)
        || !safe(&reply.reason, 600, true)
        || reply.tags.len() > 12
        || reply.tags.iter().any(|tag| !safe(tag, 40, false))
        || reply.sources.is_empty()
        || reply.sources.len() > b.pieces.len()
        || reply.references.len() > b.versions.len()
    {
        return Err(INVALID.into());
    }
    let mut c = Candidate {
        article: reply.article,
        project: b.project,
        title: reply.title.trim().to_owned(),
        body: reply.body.trim().to_owned(),
        reason: reply.reason.trim().to_owned(),
        ..Default::default()
    };
    for tag in reply.tags {
        let value = tag.trim();
        if !c.tags.iter().any(|t| same_title(t, value)) {
            c.tags.push(value.to_owned());
        }
    }
    if c.article != 0 {
        c.base_version = *b.versions.get(&c.article).ok_or(INVALID)?;
        if s.article(c.article).is_none_or(|a| a.title != c.title) {
            return Err(INVALID.into());
        }
    }
    for id in reply.references {
        let version = *b.versions.get(&id).ok_or(INVALID)?;
        if id == c.article || c.article_versions.insert(id, version).is_some() {
            return Err(INVALID.into());
        }
    }

    // Do not include unrelated rows from the same batch in the evidence key.
    // This keeps rejection and review stable across different batching choices.
    reply.sources.sort_unstable();
    let mut evidence = Vec::new();
    for id in reply.sources {
        let part = b.pieces.iter().find(|p| p.id == id).ok_or(INVALID)?;
        if c.source_versions.insert(id, part.revision).is_some() {
            return Err(INVALID.into());
        }
        c.sources.push(id);
        evidence.push((id, part.number, &part.stamp));
    }
    let group = format!("smart/{:x}/", digest(&(b.project, c.article, evidence)));
    let subject = (c.title.to_lowercase(), c.base_version, &c.article_versions);
    c.key = format!("{group}{:x}", digest(&subject));
    // A full run may rediscover an already-published note. A same-title
    // proposal with different wording still requires a versioned revision.
    if c.article == 0
        && b.versions
            .keys()
            .filter_map(|&id| s.article(id))
            .any(|a| same_title(&a.title, &c.title) && same_body(&a.body, &c.body))
    {
        return Ok(None);
    }
    validate_candidate(s, &c)?;

    // A rejected interpretation must not be recreated merely by rewording it.
    // Preserve edited and deferred proposals as well as accepted ones.
    let mut conflict = false;
    for previous in s
        .candidates
        .iter()
        .chain(pending)
        .filter(|p| p.project == c.project)
    {
        if previous.key == c.key
            || (previous.key.starts_with(&group) && previous.decision == Decision::Rejected)
        {
            return Ok(None);
        }
        if matches!(previous.decision, Decision::Pending | Decision::Deferred)
            && previous.article == c.article
            && previous.branch.is_empty()
        {
            if previous.base_version == c.base_version
                && same_body(&previous.body, &c.body)
                && validate_candidate(s, previous).is_ok()
            {
                return Ok(None);
            }
            conflict |= c.article != 0 || same_title(&previous.title, &c.title);
        }
    }
    if b.versions
        .keys()
        .filter_map(|&id| s.article(id))
        .any(|a| same_body(&a.body, &c.body))
    {
        return Ok(None);
    }
    if conflict {
        c.reason = format!(
            "冲突 · 已有同一主题的待审核建议，需对照核实。\n{}",
            c.reason
        );
    }
    Ok(Some(c))
}

/// Only a fully valid reply may advance any of the fragment checkpoints.
/// A valid empty array is an explicit decision that the batch has no suggestions.
pub fn apply(s: &mut State, batch: &Batch, reply: &str) -> Result<usize, String> {
    validate(s, &s.smart_config, batch)?;
    if reply.len() > 96 * 1024 {
        return Err(INVALID.into());
    }
    // Derived serde structs also accept positional arrays. Require named
    // fields, then deserialize from the original text to reject duplicate keys.
    let raw: serde_json::Value = serde_json::from_str(reply).map_err(|_| INVALID)?;
    let rows = raw["candidates"].as_array().ok_or(INVALID)?;
    if rows.len() > 12 || rows.iter().any(|r| !r.is_object()) {
        return Err(INVALID.into());
    }
    let result: Answer = serde_json::from_str(reply).map_err(|_| INVALID)?;
    let mut staged = Vec::new();
    for suggestion in result.candidates {
        if let Some(c) = stage(s, batch, suggestion, &staged)? {
            staged.push(c);
        }
    }
    let start = s.candidates.len();
    let sequence = s.sequence;
    sequence.checked_add(staged.len() as Id).ok_or(INVALID)?;
    for c in staged {
        // Smart proposals only append. Keep the API atomic even outside Store::update.
        if let Err(error) = s.propose(c) {
            s.candidates.truncate(start);
            s.sequence = sequence;
            return Err(error);
        }
    }
    for p in &batch.pieces {
        // Collapse completed fragments into a single persistent marker.
        // Never advance past a missing fragment even for out-of-order replies.
        let key = if p.last
            && (1..p.number)
                .all(|n| s.checkpoints.get(&checkpoint(batch.project, p.id, n)) == Some(&p.stamp))
        {
            for n in 1..p.number {
                s.checkpoints.remove(&checkpoint(batch.project, p.id, n));
            }
            checkpoint(batch.project, p.id, 0)
        } else {
            checkpoint(batch.project, p.id, p.number)
        };
        s.checkpoints.insert(key, p.stamp.clone());
    }
    Ok(s.candidates.len() - start)
}
