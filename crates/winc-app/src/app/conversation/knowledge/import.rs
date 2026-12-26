//! Background ingestion only reads local sources. Never hold the knowledge
//! database transaction while waiting for Git or enumerating history files.
use super::{
    Activity, App, Conversation, Path, PathBuf, Source, history, local_at, now, session_activities,
};
use crate::app::UserEvent;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use winc_editor::git::{self, Git, LogQuery};
use winc_knowledge::Store;
use winc_knowledge::{SmartScope, SmartSettings};

#[derive(Default, Debug)]
struct Imported {
    added: usize,
    warnings: Vec<String>,
}

#[derive(Default, Debug)]
pub(crate) struct SourceState {
    batch: Option<Receiver<Result<Imported, String>>>,
    live: Vec<Receiver<Result<(), String>>>,
    requested_full: bool,
    requested_by_user: bool,
    /// Session menu selections cover every archived turn, timeline checkboxes one row.
    pub(in crate::app) selecting_session: bool,
}

impl SourceState {
    pub(in crate::app) fn busy(&self) -> bool {
        self.batch.is_some() || self.requested_full || !self.live.is_empty()
    }
}

fn since_days(last_success: Option<i64>, started: i64) -> u32 {
    let Some(at) = last_success.filter(|&at| at > 0 && at <= started) else {
        return 7;
    };
    // Include yesterday on every scan: author and committer dates can differ,
    // and local time can jump over a daylight-saving boundary.
    ((started - at) / 86_400 + 2).min(i64::from(u32::MAX)) as u32
}

fn commits(
    git: &Git,
    workspace: &Path,
    root: &Path,
    days: Option<u32>,
) -> Result<Vec<Activity>, String> {
    let email = git.configured_email(root)?;
    if email.trim().is_empty() {
        return Err("未配置 Git 作者邮箱，已跳过提交".into());
    }
    if git.untrusted(root).is_some() {
        return Err("仓库配置尚未获信任，已跳过提交".into());
    }
    let query = LogQuery {
        authors: vec![email.clone()],
        branch_scope: git::BranchScope::Local,
        since_days: days,
        ..Default::default()
    };
    let mut stream = git.log_stream(root, &query)?;
    let mut rows = Vec::new();
    loop {
        let batch = stream.next(256)?;
        let done = batch.len() < 256;
        // The editor's author filter is a substring match. Require an exact
        // mailbox here and never infer work time from the commit timestamp.
        for commit in batch
            .into_iter()
            .filter(|c| c.email.eq_ignore_ascii_case(&email))
        {
            let (day, time) = local_at(commit.time);
            let subject = if commit.subject.trim().is_empty() {
                format!("无标题提交 {}", commit.oid)
            } else {
                commit.subject
            };
            rows.push(Activity {
                source: Source::Git,
                source_key: format!("git:{}:{}", workspace.display(), commit.oid),
                workspace: workspace.to_owned(),
                evidence: format!("Git · {} · {}", commit.author, commit.oid),
                oid: commit.oid,
                original: subject.clone(),
                text: subject,
                day,
                time,
                recorded: now(),
                ..Default::default()
            });
        }
        if done {
            break;
        }
    }
    Ok(rows)
}

pub(in crate::app) fn smart_import(
    store: &Store,
    git: Result<Git, String>,
    scope: &SmartScope,
    config: &SmartSettings,
) -> Result<(usize, usize), String> {
    let result = import(
        store,
        None,
        git,
        matches!(scope, SmartScope::Full),
        Some((scope, config)),
    )?;
    Ok((result.added, result.warnings.len()))
}

fn import(
    store: &Store,
    current: Option<PathBuf>,
    git: Result<Git, String>,
    all: bool,
    grant: Option<(&SmartScope, &SmartSettings)>,
) -> Result<Imported, String> {
    let state = store.load()?;
    let mut roots: Vec<_> = state.bindings.keys().cloned().collect();
    if let Some(root) = current
        && !roots.contains(&root)
    {
        roots.push(root);
    }
    let started = now();
    let mut imported = Imported::default();
    for workspace in roots {
        if let Some((scope, config)) = grant {
            let id = state.project_for(&workspace);
            if state.smart_config != *config
                || !config.native
                || !config.projects.contains(&id)
                || matches!(scope, SmartScope::Project(p) if *p!=id)
            {
                continue;
            }
        }
        if workspace.as_os_str().is_empty() || winc_backend::is_remote(&workspace) {
            continue;
        }
        let mut rows = Vec::new();
        if let Some(path) = Conversation::history_file(&workspace) {
            // Background jobs never follow the optional interactive peer directory.
            for record in history::read_records(&path) {
                rows.extend(session_activities(&workspace, &record));
            }
        }
        let key = format!("git-scan:{}", workspace.display());
        let mut complete = false;
        if workspace.is_dir()
            && let Some(root) = git::find_root(&workspace)
        {
            let last = state.checkpoints.get(&key).and_then(|t| t.parse().ok());
            let days = (!all).then(|| since_days(last, started));
            let result = git
                .as_ref()
                .map_err(Clone::clone)
                .and_then(|g| commits(g, &workspace, &root, days));
            match result {
                Ok(commits) => {
                    rows.extend(commits);
                    complete = true;
                }
                Err(error) => imported
                    .warnings
                    .push(format!("{} · {error}", workspace.display())),
            }
        }
        if rows.is_empty() && !complete {
            continue;
        }
        let project = state.project_for(&workspace);
        imported.added += store.update(move |current| {
            if let Some((_, cfg)) = grant
                && current.smart_config != *cfg
            {
                return Err("采集范围已改变，请重新整理".into());
            }
            if project != current.project_for(&workspace) {
                return Err("采集期间项目绑定已更改，请重新整理".into());
            }
            let before = current.activities.len();
            current.ingest_workspace(&workspace, rows)?;
            if complete {
                current.checkpoints.insert(key, started.to_string());
            }
            Ok(current.activities.len().saturating_sub(before))
        })?;
    }
    Ok(imported)
}

impl App {
    /// Capture completed turns independently of the 50-session sidebar history.
    pub(in crate::app::conversation) fn capture_knowledge_turn(&mut self) {
        if self.link.proxy.is_none() || self.conversation.failed {
            return;
        }
        let Some((workspace, record)) = self.conversation.knowledge_record() else {
            return;
        };
        if winc_backend::is_remote(&workspace) {
            return;
        }
        let store = match self.knowledge_store() {
            Ok(store) => store,
            Err(error) => {
                self.flash(error);
                return;
            }
        };
        let (tx, rx) = mpsc::channel();
        self.knowledge.sources.live.push(rx);
        self.spawn_blocking_then(UserEvent::Agent, move || {
            let rows = session_activities(&workspace, &record);
            let result = store.update(move |state| {
                for row in rows {
                    state.ingest(row)?;
                }
                Ok(())
            });
            let _ = tx.send(result);
        });
    }

    pub(in crate::app) fn knowledge_import(&mut self, all: bool) {
        self.knowledge_scan(all, true);
    }

    pub(in crate::app) fn knowledge_scan(&mut self, all: bool, manual: bool) {
        let sources = &mut self.knowledge.sources;
        if sources.batch.is_some() {
            sources.requested_full |= all;
            if manual {
                self.k_message(if all {
                    "当前扫描结束后将继续整理全部历史"
                } else {
                    "本地扫描正在进行"
                });
            }
            return;
        }
        let store = match self.knowledge_store() {
            Ok(store) => store,
            Err(error) => {
                self.flash(error);
                return;
            }
        };
        // Background scans use confirmed bindings only. A manual request
        // can include the open checkout even before a project is chosen.
        let current = self.editor.root().filter(|_| manual).map(Path::to_owned);
        let (tx, rx) = mpsc::channel();
        self.knowledge.sources.batch = Some(rx);
        self.knowledge.sources.requested_by_user = manual;
        if manual {
            self.k_message("正在读取本地会话和本人提交…");
        }
        self.spawn_git(UserEvent::Agent, move |git| {
            let _ = tx.send(import(
                &store,
                current,
                git.map_err(|e| e.to_string()),
                all,
                None,
            ));
        });
    }

    pub(in crate::app) fn knowledge_poll(&mut self) {
        let sources = &mut self.knowledge.sources;
        if sources.batch.is_none() && sources.live.is_empty() {
            return;
        }
        let mut changed = false;
        let mut notice = None;
        let mut restart = false;
        sources.live.retain(|rx| {
            match rx.try_recv() {
                Ok(Ok(())) => changed = true,
                Ok(Err(error)) => notice = Some(error),
                Err(TryRecvError::Empty) => return true,
                Err(TryRecvError::Disconnected) => {
                    notice = Some("保存会话时中断，请重试整理".into())
                }
            }
            false
        });
        if let Some(rx) = &sources.batch {
            let result = rx.try_recv();
            if !matches!(result, Err(TryRecvError::Empty)) {
                sources.batch = None;
                let manual = std::mem::take(&mut sources.requested_by_user);
                restart = std::mem::take(&mut sources.requested_full);
                changed = true;
                match result {
                    Ok(Ok(report)) => {
                        if let Some(warning) = report.warnings.first() {
                            notice = Some(format!(
                                "新增 {} 条，{} 个来源待核对 · {warning}",
                                report.added,
                                report.warnings.len()
                            ));
                        } else if report.added > 0 {
                            notice = Some(format!("新增 {} 条工作记录", report.added));
                        } else if manual {
                            notice = Some("扫描已完成，没有新增记录".into());
                        }
                    }
                    Ok(Err(error)) => notice = Some(error),
                    Err(_) => notice = Some("采集已中断，请重试整理".into()),
                }
            }
        }
        if changed {
            self.knowledge_refresh();
            self.knowledge.runtime.next = None;
        }
        if let Some(note) = notice {
            if self.knowledge.active() {
                self.k_message(note);
            } else {
                self.flash(note);
            }
        }
        if restart {
            self.knowledge_import(true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn missing_days_are_replayed_with_overlap() {
        assert_eq!(since_days(Some(100), 100 + 3 * 86_400), 5);
        assert_eq!(since_days(Some(500), 400), 7);
        assert_eq!(since_days(None, 400), 7);
    }

    #[test]
    fn local_log_uses_exact_mailbox_and_never_infers_duration() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path();
        let run = |args: &[&str]| {
            let output = std::process::Command::new("git")
                .current_dir(repo)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_CONFIG_GLOBAL", repo.join("empty.gitconfig"))
                .env_remove("GIT_AUTHOR_EMAIL")
                .env_remove("GIT_COMMITTER_EMAIL")
                .args(args)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
        };
        run(&["init", "-q"]);
        run(&["config", "user.name", "Fixture"]);
        run(&["config", "user.email", "t@example.test"]);
        run(&["commit", "--allow-empty", "-m", "CAD-1842 accepted"]);
        run(&[
            "commit",
            "--allow-empty",
            "--author=Another <not@example.test>",
            "-m",
            "unrelated",
        ]);
        let mut vars: Vec<_> = std::env::vars_os()
            .filter(|(key, _)| !key.to_string_lossy().starts_with("GIT_"))
            .collect();
        vars.push(("GIT_CONFIG_NOSYSTEM".into(), "1".into()));
        vars.push((
            "GIT_CONFIG_GLOBAL".into(),
            repo.join("empty.gitconfig").into_os_string(),
        ));
        let shell = winc_editor::shell::Shell::with_vars(vars);
        let git = Git::find(&shell).unwrap();
        let rows = commits(&git, repo, repo, None).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].text, "CAD-1842 accepted");
        assert!(rows[0].oid.len() >= 40);
        assert!(!rows[0].confirmed);
        assert_eq!(rows[0].minutes, 0);
    }
}
