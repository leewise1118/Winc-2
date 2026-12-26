use super::*;

/// Match the collector prefix exactly. A malformed collector key cannot fall back
/// to the generally broader grant for native Winc records.
pub fn origin_allowed(a: &Activity, settings: &SmartSettings) -> bool {
    let Some(rest) = a.source_key.strip_prefix("smart/") else {
        return settings.native;
    };
    let Some((index, key)) = rest.split_once('/') else {
        return false;
    };
    if a.source != Source::Session
        || key.trim().is_empty()
        || !matches!(index.as_bytes(), [b'0'..=b'4'])
    {
        return false;
    }
    let index = usize::from(index.as_bytes()[0] - b'0');
    settings.sources[index] && a.import_scope == settings.source_paths[index]
}

pub(super) fn source_ok(
    s: &State,
    cfg: &SmartSettings,
    a: &Activity,
    project: Id,
    kind: WorkKind,
) -> bool {
    a.id != 0
        && a.project == project
        && project != 0
        && a.kind == kind
        && !a.stale
        && origin_allowed(a, cfg)
        && cfg.projects.contains(&project)
        && s.project(project).is_some_and(|p| {
            p.kind == WorkKind::Unknown || kind == WorkKind::Unknown || p.kind == kind
        })
        && if a.workspace.as_os_str().is_empty() {
            !a.source_key.starts_with("smart/") || cfg.unbound_project == project
        } else {
            s.project_for(&a.workspace) == project
        }
}

/// A batch cannot prove that a specific branch or file is active. Traverse both
/// article references and journal sources, failing closed on missing dependencies.
pub(super) fn graph_ok(
    s: &State,
    cfg: &SmartSettings,
    project: Id,
    kind: WorkKind,
    roots: impl IntoIterator<Item = Id>,
    forbidden: Id,
) -> bool {
    let mut stack: Vec<_> = roots.into_iter().collect();
    let mut seen = BTreeSet::new();
    while let Some(id) = stack.pop() {
        if id == 0 || id == forbidden {
            return false;
        }
        if !seen.insert(id) {
            continue;
        }
        let Some(doc) = s.article(id) else {
            return false;
        };
        if doc.project != project
            || doc.no_ai
            || doc.protected
            || doc.stale
            || doc.archived
            || !doc.verified
            || !doc.module.is_empty()
            || !doc.branch.is_empty()
        {
            return false;
        }
        stack.extend(&doc.references);
        for &source in &doc.sources {
            let Some(a) = s.activity(source) else {
                return false;
            };
            if !source_ok(s, cfg, a, project, kind) {
                return false;
            }
            stack.extend(&a.references);
        }
    }
    true
}

pub(super) fn eligible(s: &State, cfg: &SmartSettings, a: &Activity) -> bool {
    source_ok(s, cfg, a, a.project, a.kind)
        && s.usable_activity(a)
        && graph_ok(s, cfg, a.project, a.kind, a.references.iter().copied(), 0)
}

pub(super) fn same_title(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

/// Revalidate on human approval, including proposals edited after generation.
/// Other candidate types retain their original review rules.
pub fn validate_candidate(s: &State, c: &Candidate) -> Result<(), String> {
    if !c.key.starts_with("smart/") {
        return Ok(());
    }
    let cfg = &s.smart_config;
    let Some(first) = c.sources.first().and_then(|&id| s.activity(id)) else {
        return Err(EXPIRED.into());
    };
    let kind = first.kind;
    if c.sources.len() != c.source_versions.len() || c.project == 0 || !c.branch.is_empty() {
        return Err(EXPIRED.into());
    }
    for &id in &c.sources {
        let a = s.activity(id).ok_or(EXPIRED)?;
        if c.source_versions.get(&id) != Some(&a.revision)
            || !source_ok(s, cfg, a, c.project, kind)
            || !s.usable_activity(a)
            || !graph_ok(
                s,
                cfg,
                c.project,
                kind,
                a.references.iter().copied(),
                c.article,
            )
        {
            return Err(EXPIRED.into());
        }
    }
    if c.article != 0 {
        let current = s.article(c.article).ok_or(EXPIRED)?;
        if current.version != c.base_version || !graph_ok(s, cfg, c.project, kind, [c.article], 0) {
            return Err(EXPIRED.into());
        }
    }
    if c.article_versions
        .iter()
        .any(|(&id, &version)| s.article(id).is_none_or(|a| a.version != version))
        || !graph_ok(
            s,
            cfg,
            c.project,
            kind,
            c.article_versions.keys().copied(),
            c.article,
        )
    {
        return Err(EXPIRED.into());
    }
    if s.articles
        .iter()
        .any(|a| a.project == c.project && a.id != c.article && same_title(&a.title, &c.title))
    {
        return Err("同一项目已有同名文章，请在审核中核对原文".into());
    }
    Ok(())
}
