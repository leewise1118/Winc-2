//! Workspace membership is explicit. Remote names are only suggestions.
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

use crate::{Id, Project, State, WorkKind};

fn identity(path: &Path) -> PathBuf {
    if path.as_os_str().is_empty() {
        return PathBuf::new();
    }
    let path = winc_config::files::canonicalize(path).unwrap_or_else(|_| path.to_owned());
    #[cfg(windows)]
    {
        let path = path.to_string_lossy().replace('/', "\\").to_lowercase();
        PathBuf::from(path)
    }
    #[cfg(not(windows))]
    path
}

/// Compare HTTPS, SSH and scp-style remotes without storing userinfo, query or fragment.
/// Preserve case in the repository path, because servers may distinguish it.
pub fn normalize_remote(value: &str) -> Option<String> {
    let value = value.trim().split(['?', '#']).next()?.trim_end_matches('/');
    if value.is_empty() || value.chars().any(char::is_control) {
        return None;
    }
    let (host, name) = if let Some((scheme, remote)) = value.split_once("://") {
        let (authority, name) = remote.split_once('/')?;
        let host = authority.rsplit('@').next()?.to_ascii_lowercase();
        let host = match scheme.to_ascii_lowercase().as_str() {
            "http" => host.strip_suffix(":80"),
            "https" => host.strip_suffix(":443"),
            "ssh" => host.strip_suffix(":22"),
            "git" => host.strip_suffix(":9418"),
            _ => return None,
        }
        .unwrap_or(&host)
        .to_owned();
        (host, name)
    } else {
        let (authority, name) = value.split_once(':')?;
        let host = authority.rsplit('@').next()?.to_ascii_lowercase();
        if host.len() == 1 || authority.contains('/') {
            return None;
        }
        (host, name)
    };
    let name = name.trim_matches('/');
    let name = name.strip_suffix(".git").unwrap_or(name);
    if host.is_empty()
        || host.contains(['\\', ' '])
        || name.is_empty()
        || name.contains(['@', '\\'])
        || name.split('/').any(|part| matches!(part, "" | ".." | "."))
    {
        return None;
    }
    Some(format!("git://{host}/{name}"))
}

fn alias_key(raw: &str) -> Option<String> {
    if let Some(path) = raw.strip_prefix("worktree:") {
        return (Path::new(path).is_absolute() && !path.contains(['@', '?', '#']))
            .then(|| raw.to_string());
    }
    if raw.contains(':') {
        return normalize_remote(raw);
    }
    // Explicit non-URL aliases cannot be inferred from folder names.
    let name = raw.trim();
    (!name.is_empty() && !name.contains(['@', '?', '#']) && !name.chars().any(char::is_control))
        .then(|| name.to_string())
}

fn local_text(path: &Path) -> Option<String> {
    let meta = path.symlink_metadata().ok()?;
    if !meta.is_file() || meta.len() > 1_048_576 {
        return None;
    }
    fs::read_to_string(path).ok()
}

fn repository_dirs(root: &Path) -> Option<(PathBuf, PathBuf)> {
    let dot_git = root
        .ancestors()
        .map(|p| p.join(".git"))
        .find(|p| p.exists())?;
    let git = if dot_git.is_dir() {
        dot_git
    } else {
        let text = local_text(&dot_git)?;
        dot_git
            .parent()?
            .join(text.trim().strip_prefix("gitdir:")?.trim())
    };
    let common = local_text(&git.join("commondir"))
        .map_or_else(|| git.clone(), |path| git.join(path.trim()));
    (common.is_dir() && git.join("HEAD").is_file()).then_some((git, common))
}

fn explicit_remotes(config: &str, aliases: &mut BTreeSet<String>) {
    let mut remote = false;
    for line in config.lines().map(str::trim) {
        if let Some(section) = line.strip_prefix('[') {
            remote = section
                .split_whitespace()
                .next()
                .is_some_and(|key| key.eq_ignore_ascii_case("remote"));
            continue;
        }
        if remote
            && let Some((name, value)) = line.split_once('=')
            && (name.trim().eq_ignore_ascii_case("url")
                || name.trim().eq_ignore_ascii_case("pushurl"))
        {
            let value = value
                .split_whitespace()
                .next()
                .unwrap_or_default()
                .trim_matches('"');
            aliases.extend(normalize_remote(value));
        }
    }
}

/// Inspect only explicit repository remotes. No subprocess, user config, includes, or network.
pub fn git_aliases(root: &Path) -> Vec<String> {
    if root.as_os_str().is_empty() {
        return Vec::new();
    }
    let mut aliases = BTreeSet::new();
    if let Some((git, common)) = repository_dirs(root) {
        let key = format!("worktree:{}", identity(&common).display());
        aliases.extend(alias_key(&key));
        for path in [common.join("config"), git.join("config.worktree")] {
            if let Some(config) = local_text(&path) {
                explicit_remotes(&config, &mut aliases);
            }
        }
    }
    aliases.into_iter().collect()
}

impl State {
    /// Zero means unbound. Nested independent workspaces do not inherit their parent's rules.
    pub fn project_for(&self, root: &Path) -> Id {
        if let Some(&id) = self.bindings.get(root) {
            return id;
        }
        let root = identity(root);
        self.bindings
            .iter()
            .find_map(|(path, &id)| (identity(path) == root).then_some(id))
            .unwrap_or(0)
    }

    pub fn add_project(&mut self, name: &str, kind: WorkKind) -> Result<Id, String> {
        let name = name.trim();
        if name.is_empty() {
            return Err("请输入项目名称".into());
        }
        if self
            .projects
            .iter()
            .any(|p| p.name.to_lowercase() == name.to_lowercase())
        {
            return Err("项目名已存在，请选择已有项目或使用另一个名称".into());
        }
        let id = self.alloc();
        self.projects.push(Project {
            id,
            name: name.to_owned(),
            kind,
            aliases: Vec::new(),
        });
        Ok(id)
    }

    /// Return all matches so that even a single remote with multiple projects requires a choice.
    pub fn recommend(&self, aliases: &[String]) -> Vec<Id> {
        let keys: BTreeSet<_> = aliases.iter().filter_map(|v| alias_key(v)).collect();
        self.projects
            .iter()
            .filter(|p| p.aliases.iter().any(|v| keys.contains(v)))
            .map(|p| p.id)
            .collect()
    }

    /// Shared articles that need checking after removing the current binding.
    pub fn binding_impact(&self, root: &Path) -> Vec<Id> {
        let root = identity(root);
        let old = self.project_for(&root);
        if old == 0 {
            return Vec::new();
        }
        let inputs: BTreeSet<_> = self
            .activities
            .iter()
            .filter(|a| a.project == old && identity(&a.workspace) == root)
            .map(|a| a.id)
            .collect();
        let mut affected: BTreeSet<_> = self
            .articles
            .iter()
            .filter(|a| a.project == old && a.sources.iter().any(|id| inputs.contains(id)))
            .map(|a| a.id)
            .collect();
        self.expand_dependents(&mut affected);
        affected.into_iter().collect()
    }

    /// Change future membership. Historical activity attribution remains untouched.
    pub fn bind(&mut self, root: &Path, project: Id, aliases: Vec<String>) -> Result<(), String> {
        if root.as_os_str().is_empty() {
            return Err("请先打开工作区".into());
        }
        if project != 0 && self.project(project).is_none() {
            return Err("项目不存在".into());
        }
        if self.project_for(root) != project {
            let affected = self.binding_impact(root);
            self.invalidate(&affected, true);
        }
        let key = identity(root);
        self.bindings.retain(|path, _| identity(path) != key);
        if let Some(p) = self.projects.iter_mut().find(|p| p.id == project) {
            p.aliases
                .extend(aliases.iter().filter_map(|key| alias_key(key)));
            p.aliases.sort();
            p.aliases.dedup();
            self.bindings.insert(root.to_owned(), project);
        }
        Ok(())
    }
}
