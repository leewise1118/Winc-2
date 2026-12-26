use super::context::Context;
use super::policy::{eligible, graph_ok};
use super::*;
use serde_json::{Value, json};

// Even an all-quotes fragment fits once JSON escaping and metadata are added.
const PART_BYTES: usize = 8000;
const LOG_BYTES: usize = 16 * 1024;
const MAX_LOGS: usize = 12;

fn phone_number(text: &str) -> bool {
    // Also catch grouped numbers with international prefixes, spaces or dashes.
    let mut digits = 0;
    for c in text.chars() {
        if c.is_ascii_digit() || matches!(c, '０'..='９') {
            digits += 1;
            if digits >= 11 {
                return true;
            }
        } else if !matches!(
            c,
            ' ' | '\t' | '-' | '–' | '－' | '(' | ')' | '（' | '）' | '　'
        ) {
            digits = 0;
        }
    }
    false
}

pub(crate) fn sensitive(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    crate::report::sensitive(text)
        || phone_number(text)
        || [
            "api key",
            "api-key",
            "apikey",
            "secret",
            "token:",
            "token =",
            "token：",
            "authorization:",
            "authorization =",
            "private key",
            "sk-",
            "ghp_",
            "github_pat_",
            "xoxb-",
            "凭据",
            "口令",
            "令牌",
            "验证码",
            "身份证",
            "手机号",
            "电话：",
            "私钥",
            "access_key",
            "://",
            ":/",
            "/root/",
            "/var/",
            "/etc/",
            "/opt/",
            "~/.",
            "data:image/",
            "javascript:",
            "<script",
            "<iframe",
            "<img ",
            "-----begin ",
            "-----end ",
        ]
        .iter()
        .any(|w| lower.contains(w))
}

fn cleaned(value: &str) -> String {
    // One copied path must not hide the rest of a long discussion.
    let mut private_block = false;
    let mut lines = Vec::new();
    for line in value.lines() {
        if line.contains("-----BEGIN ") {
            private_block = true;
        }
        if private_block {
            if line.contains("-----END ") {
                private_block = false;
            }
            continue;
        }
        if !sensitive(line) && !line.chars().any(|c| c.is_control() && c != '\t') {
            lines.push(line);
        }
    }
    lines.join("\n").trim().to_owned()
}

fn material(a: &Activity) -> String {
    let mut sections = Vec::new();
    if a.source != Source::Session || !a.original.trim().starts_with(a.text.trim()) {
        let text = cleaned(&a.text);
        if !text.is_empty() {
            sections.push(text);
        }
    }
    // Never export the previous, unedited version of a user's note. Collector
    // and Winc sessions do store more than the short prompt in their original.
    if a.source == Source::Session {
        let original = cleaned(&a.original);
        if !original.is_empty() {
            sections.push(original);
        }
    }
    for (label, value) in [
        ("任务", &a.task),
        ("贡献", &a.contribution),
        ("结果", &a.result),
        ("后续", &a.follow_up),
        ("依据", &a.evidence),
    ] {
        if label == "依据" && a.source != Source::Note {
            continue;
        }
        let v = cleaned(value);
        if !v.is_empty() {
            sections.push(format!("{label}　{v}"));
        }
    }
    sections.join("\n\n")
}

fn stamp(a: &Activity) -> String {
    // No workspace paths, collector identifiers or source excerpts in checkpoints.
    let mut h = Sha256::new();
    h.update(a.revision.to_le_bytes());
    h.update([a.kind as u8, a.source as u8, u8::from(a.reviewed)]);
    for field in [
        &a.source_key,
        &a.day,
        &a.text,
        &a.original,
        &a.task,
        &a.result,
        &a.evidence,
        &a.follow_up,
        &a.contribution,
    ] {
        h.update((field.len() as u64).to_le_bytes());
        h.update(field.as_bytes());
    }
    for id in &a.references {
        h.update(id.to_le_bytes());
    }
    format!("{:x}", h.finalize())
}

fn fragments(mut text: &str) -> Vec<&str> {
    let mut result = Vec::new();
    while text.len() > PART_BYTES {
        let mut cut = PART_BYTES;
        while !text.is_char_boundary(cut) {
            cut -= 1;
        }
        if let Some(pos) = text[..cut].rfind('\n')
            && pos > PART_BYTES / 2
        {
            cut = pos + 1;
        }
        let (part, rest) = text.split_at(cut);
        result.push(part);
        text = rest;
    }
    if !text.is_empty() {
        result.push(text);
    }
    result
}

struct Input {
    piece: Piece,
    log: Value,
}

fn pack(
    s: &State,
    cfg: &SmartSettings,
    project: Id,
    kind: WorkKind,
    index: &Context<'_>,
    rows: Vec<Input>,
) -> Batch {
    let (pieces, logs): (Vec<_>, Vec<_>) = rows.into_iter().map(|i| (i.piece, i.log)).unzip();
    let sources: Vec<_> = pieces.iter().map(|p| p.id).collect();
    let docs = index.select(&logs);
    let versions = docs
        .iter()
        .filter_map(|d| {
            let id = d["id"].as_u64()?;
            Some((id, s.article(id)?.version))
        })
        .collect();
    let guidance = if cfg.prompt.trim().is_empty() {
        DEFAULT_PROMPT
    } else {
        cfg.prompt.trim()
    };
    let system = format!("{guidance}\n\n{CONTRACT}");
    let user = json!({"project":project,"activities":logs,"articles":docs}).to_string();
    let content = digest(&(&system, &user, project, &sources));
    Batch {
        system,
        user,
        project,
        sources,
        kind,
        pieces,
        versions,
        grant: digest(cfg),
        content,
    }
}

/// Plan bounded, project-isolated requests. Full and explicit selections can
/// re-examine a checkpointed source. A project run only examines changes.
pub fn plan(s: &State, cfg: &SmartSettings, scope: &SmartScope) -> Vec<Batch> {
    if !cfg.enabled || cfg.projects.is_empty() {
        return Vec::new();
    }
    let selected = if let SmartScope::Selected(ids) = scope {
        Some(ids.iter().copied().collect::<BTreeSet<_>>())
    } else {
        None
    };
    let force = matches!(scope, SmartScope::Selected(_) | SmartScope::Full);
    let mut groups = BTreeMap::new();
    for a in &s.activities {
        if selected.as_ref().is_some_and(|ids| !ids.contains(&a.id))
            || matches!(scope,SmartScope::Project(p) if *p!=a.project)
            || !eligible(s, cfg, a)
        {
            continue;
        }
        groups
            .entry((a.project, a.kind as u8))
            .or_insert_with(Vec::new)
            .push(a);
    }
    let mut result = Vec::new();
    for ((project, _), records) in groups {
        let kind = records[0].kind;
        let mut docs = None;
        let mut rows = Vec::<Input>::new();
        let mut size = 0;
        for a in records {
            let stamp = stamp(a);
            // A completed record needs no redaction, segmentation or indexing
            // on the next incremental scan. Part zero means fully processed.
            if !force && s.checkpoints.get(&checkpoint(project, a.id, 0)) == Some(&stamp) {
                continue;
            }
            let text = material(a);
            let parts = fragments(&text);
            for (index, part) in parts.iter().enumerate() {
                let number = index + 1;
                if !force && s.checkpoints.get(&checkpoint(project, a.id, number)) == Some(&stamp) {
                    continue;
                }
                let day = a
                    .day
                    .parse::<chrono::NaiveDate>()
                    .ok()
                    .map(|d| d.to_string());
                let log = json!({"id":a.id,"revision":a.revision,"source":a.source,"day":day,"reviewed":a.reviewed,
                    "part":number,"parts":parts.len(),"text":part});
                let len = log.to_string().len();
                let docs = docs.get_or_insert_with(|| Context::new(s, cfg, project, kind));
                if !rows.is_empty()
                    && (rows.len() >= MAX_LOGS
                        || size + len > LOG_BYTES
                        || rows.last().is_some_and(|last| last.piece.id == a.id))
                {
                    result.push(pack(s, cfg, project, kind, docs, std::mem::take(&mut rows)));
                    size = 0;
                }
                rows.push(Input {
                    piece: Piece {
                        id: a.id,
                        revision: a.revision,
                        number,
                        last: number == parts.len(),
                        stamp: stamp.clone(),
                    },
                    log,
                });
                size += len;
            }
        }
        if !rows.is_empty()
            && let Some(docs) = docs
        {
            result.push(pack(s, cfg, project, kind, &docs, rows));
        }
    }
    result
}

/// Recheck before dispatch and again in the transaction that consumes a reply.
/// Unrelated database updates do not invalidate an otherwise unchanged batch.
pub fn validate(s: &State, settings: &SmartSettings, batch: &Batch) -> Result<(), String> {
    if !settings.enabled
        || batch.grant != digest(settings)
        || batch.sources.is_empty()
        || batch.content != digest(&(&batch.system, &batch.user, batch.project, &batch.sources))
    {
        return Err(EXPIRED.into());
    }
    for p in &batch.pieces {
        let a = s.activity(p.id).ok_or(EXPIRED)?;
        if a.project != batch.project
            || a.kind != batch.kind
            || a.revision != p.revision
            || !eligible(s, settings, a)
            || p.stamp != stamp(a)
        {
            return Err(EXPIRED.into());
        }
    }
    if batch
        .versions
        .iter()
        .any(|(&id, &v)| s.article(id).is_none_or(|a| a.version != v))
        || !graph_ok(
            s,
            settings,
            batch.project,
            batch.kind,
            batch.versions.keys().copied(),
            0,
        )
    {
        return Err(EXPIRED.into());
    }
    Ok(())
}
