use super::*;
use crate::app::workspace::switcher::{SessionRow, Status};
use std::sync::atomic::{AtomicU64, Ordering};
use winc_i18n::t;

use std::path::PathBuf;
#[derive(Default)]
pub(super) struct Cache {
    file: Option<PathBuf>,
    root: Option<PathBuf>,
    revision: u64,
    saved: Vec<(SessionRow, Json)>,
}

fn same(a: &Json, b: &Json) -> bool {
    ["sessionId", "profile"]
        .iter()
        .all(|k| a.get(k) == b.get(k))
}

impl Conversation {
    pub(in crate::app) fn row_id(&self) -> u64 {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        *self
            .sidebar_id
            .get_or_init(|| NEXT.fetch_add(1, Ordering::Relaxed))
    }

    fn listed(&self) -> bool {
        self.started
            || self.busy
            || !self.queue.is_empty()
            || self.unread
            || self.draft()
            || !self.messages.is_empty()
            || self.session.is_some()
            || self.resume.is_some()
            || self.failed
            || !self.pending.is_empty()
    }

    fn sidebar_title(&self) -> impl Iterator<Item = char> + '_ {
        let prompt = self
            .messages
            .iter()
            .find(|m| m.0)
            .map_or(self.input.text(), |m| m.1.as_str());
        let text = if prompt.is_empty() {
            self.controls.profile.as_deref().unwrap_or("Agent")
        } else {
            prompt
        };
        self.custom_title
            .as_deref()
            .unwrap_or(text)
            .chars()
            .take(60)
            .map(|ch| if matches!(ch, '\r' | '\n') { ' ' } else { ch })
    }

    fn row_status(&self) -> Status {
        if !self.pending.is_empty() || self.approval.is_some() {
            Status::Waiting
        } else if self.failed {
            Status::Failed
        } else if self.compaction_clock().is_some() {
            Status::Compacting
        } else if self.busy || !self.queue.is_empty() {
            Status::Running
        } else if self.unread {
            Status::Unread
        } else {
            Status::Idle
        }
    }
}

impl App {
    #[cfg(test)]
    pub(in crate::app) fn attach_workspace_test_agent(&mut self, command: std::process::Command) {
        let cwd = self.editor.root().unwrap().to_owned();
        let c = &mut self.conversation;
        c.workspace = Some(cwd.clone());
        c.started = true;
        c.client = Some(AsyncClient::start(command, cwd, || {}));
    }

    fn sidebar_conversations(&self) -> impl Iterator<Item = &Conversation> {
        std::iter::once(&self.conversation)
            .chain(&self.agent_sessions)
            .filter(|c| c.listed())
    }

    pub(crate) fn refresh_session_history(&mut self) {
        let root = self.editor.root().unwrap_or(&self.conversation.cwd);
        let cache = &mut self.agent_sidebar.history_cache;
        let rev = history::REVISION.load(Ordering::Relaxed);
        if cache.root.as_deref() == Some(root) && cache.revision == rev {
            return;
        }
        cache.revision = rev;
        if cache.root.as_deref() != Some(root) {
            cache.saved.clear();
            cache.root = Some(root.to_owned());
            cache.file = Conversation::history_file(root);
        }
        let Some(file) = cache.file.clone() else {
            return;
        };
        static NEXT: AtomicU64 = AtomicU64::new(1 << 63);
        cache.saved = Conversation::records_at(file)
            .into_iter()
            .filter_map(|mut r| {
                r.get("sessionId")?.as_str()?;
                if let Json::Object(fields) = &mut r {
                    fields.remove("messages");
                }
                let id = cache
                    .saved
                    .iter()
                    .find(|(_, old)| same(old, &r))
                    .map(|(s, _)| s.id)
                    .unwrap_or_else(|| NEXT.fetch_add(1, Ordering::Relaxed));
                Some((
                    SessionRow {
                        id,
                        activity_time: history::activity_time(&r),
                        title: r
                            .get("title")
                            .and_then(Json::as_str)
                            .unwrap_or_default()
                            .replace(['\r', '\n'], " "),
                        archived: r.get("archived").and_then(Json::as_bool).unwrap_or(false),
                        status: Status::Idle,
                        unread: false,
                        current: false,
                    },
                    r,
                ))
            })
            .collect();
    }

    fn saved_rows(&self) -> impl Iterator<Item = &SessionRow> {
        self.agent_sidebar
            .history_cache
            .saved
            .iter()
            .filter(|(_, r)| !self.sidebar_conversations().any(|c| c.matches_record(r)))
            .map(|(row, _)| row)
    }

    pub(crate) fn workspace_sessions_match(&self, rows: &[SessionRow]) -> bool {
        let mut sessions = self.sidebar_conversations();
        let mut saved = self.saved_rows();
        for row in rows {
            let Some(c) = sessions.next() else {
                if saved.next() != Some(row) {
                    return false;
                }
                continue;
            };
            if row.current != std::ptr::eq(c, &self.conversation) || row.archived != c.archived {
                return false;
            }
            if row.id != c.row_id()
                || row.status != c.row_status()
                || row.unread != c.unread
                || row.activity_time != c.activity_time
            {
                return false;
            }
            if !c.sidebar_title().eq(row.title.chars()) {
                return false;
            }
        }
        sessions.next().is_none() && saved.next().is_none()
    }

    pub(crate) fn workspace_sessions(&self) -> Vec<SessionRow> {
        self.sidebar_conversations()
            .map(|c| SessionRow {
                id: c.row_id(),
                activity_time: c.activity_time,
                title: c.sidebar_title().collect(),
                status: c.row_status(),
                unread: c.unread,
                current: std::ptr::eq(c, &self.conversation),
                archived: c.archived,
            })
            .chain(self.saved_rows().cloned())
            .collect()
    }

    pub(crate) fn visit_workspace_session(&mut self, id: Option<u64>) {
        if let Some(id) = id {
            if let Some((_, meta)) = self
                .agent_sidebar
                .history_cache
                .saved
                .iter()
                .find(|(s, _)| s.id == id)
            {
                let Some(path) = self.agent_sidebar.history_cache.file.clone() else {
                    return;
                };
                let Some(record) = Conversation::records_at(path)
                    .into_iter()
                    .find(|r| same(r, meta))
                else {
                    return;
                };
                if self.conversation.cwd.as_os_str().is_empty() {
                    self.conversation.cwd = self
                        .agent_sidebar
                        .history_cache
                        .root
                        .clone()
                        .unwrap_or_default();
                    self.conversation.workspace = self.editor.root().map(|p| p.to_owned());
                }
                self.agent_choice(Choice::Record(record));
            } else if self.conversation.row_id() != id {
                let Some(index) = self.agent_sessions.iter().position(|c| c.row_id() == id) else {
                    return;
                };
                self.agent_choice(Choice::Switch(index));
            }
        } else {
            self.new_parallel();
        }
        self.conversation.unread = false;
        if !self.focus_agent_context_tab() {
            self.show_agent();
        }
        self.request_redraw();
    }
}

use crate::app::workspace::switcher::SessionAction;

fn edit_record(
    path: &std::path::Path,
    meta: &Json,
    action: SessionAction,
    text: &str,
) -> Option<()> {
    use SessionAction::*;
    let raw = std::fs::read_to_string(path).ok()?;
    let Json::Array(mut records) = Json::parse(&raw)? else {
        return None;
    };
    let index = records.iter().position(|r| same(r, meta))?;
    if action == Delete {
        records.remove(index);
    } else if let Json::Object(fields) = &mut records[index] {
        match action {
            Rename => {
                for k in ["customTitle", "title"] {
                    fields.insert(k.into(), Json::String(text.to_owned()));
                }
            }
            Archive | Restore => {
                fields.insert("archived".into(), Json::Bool(action == Archive));
            }
            _ => return None,
        }
    }
    winc_config::files::write_private(path, Json::Array(records).compact()).ok()?;
    history::REVISION.fetch_add(1, Ordering::Relaxed);
    Some(())
}

impl App {
    pub(crate) fn session_action(&mut self, id: u64, action: SessionAction) {
        use SessionAction::*;
        if matches!(action, Summarize | ContinueSummary | SelectForMerge) {
            let cache = &self.agent_sidebar.history_cache;
            let source = if let Some(c) = self.sidebar_conversations().find(|c| c.row_id() == id) {
                c.knowledge_record()
            } else {
                cache.saved.iter().find(|(row, _)| row.id == id).and_then(|(_, meta)| {
                    let root = cache.root.clone()?;
                    let record = Conversation::records_at(cache.file.clone()?)
                        .into_iter().find(|r| same(r, meta))?;
                    Some((root, record))
                })
            };
            self.knowledge_session_action(source, action);
        } else if matches!(action, Rename | Delete) {
            let mut name = crate::app::TextField::default();
            if let Some(row) = self.workspace_sessions().iter().find(|s| s.id == id) {
                if action == Rename {
                    name.set_text(&row.title);
                }
            } else {
                return;
            }
            self.show_form_dialog(
                crate::app::git::form::FormKind::Thread(id, action),
                name,
                winc_layout::DialogPart::Branch,
            );
        } else {
            self.apply_thread_action(id, action, "");
        }
    }

    pub(in crate::app) fn apply_thread_action(
        &mut self,
        id: u64,
        action: SessionAction,
        text: &str,
    ) {
        use SessionAction::*;
        if (action == Delete && text != "DELETE") || (action == Rename && text.is_empty()) {
            return;
        }
        if self.change_thread(id, action, text).is_none() {
            self.flash(t!("ws-failed"));
        }
        self.request_redraw();
    }

    fn change_thread(&mut self, id: u64, action: SessionAction, text: &str) -> Option<()> {
        use SessionAction::*;
        let cache = &self.agent_sidebar.history_cache;
        if let Some((_, meta)) = cache.saved.iter().find(|(s, _)| s.id == id) {
            return edit_record(cache.file.as_deref()?, meta, action, text);
        }
        let current = self.conversation.row_id() == id;
        let index = self.agent_sessions.iter().position(|c| c.row_id() == id);
        let c = if current {
            &mut self.conversation
        } else {
            self.agent_sessions.get_mut(index?)?
        };
        if action == Stop {
            c.stop();
            return Some(());
        }
        if action == Rename {
            c.custom_title = Some(text.to_owned());
            c.archive();
            if c.controls.readonly
                && let Some((_, meta)) = cache.saved.iter().find(|(_, r)| c.matches_record(r))
            {
                edit_record(cache.file.as_deref()?, meta, action, text)?;
            }
        } else {
            if c.busy
                || !c.pending.is_empty()
                || c.approval.is_some()
                || !c.queue.is_empty()
                || !c.changes.is_empty()
                || c.git_result.is_some()
                || (action == Archive && c.draft())
            {
                self.flash(t!("workspace-agent-busy-session"));
                return Some(());
            }
            if action == Restore {
                let (_, meta) = cache.saved.iter().find(|(_, r)| c.matches_record(r))?;
                edit_record(cache.file.as_deref()?, meta, action, text)?;
                c.archived = false;
            } else {
                if action == Archive {
                    c.archive();
                    let path = c.history_path()?;
                    let records = history::read_records(&path);
                    let meta = records.iter().find(|r| c.matches_record(r))?;
                    edit_record(&path, meta, action, text)?;
                } else if action == Delete {
                    if let Some(path) = c.history_path()
                        && path.exists()
                    {
                        let records = history::read_records(&path);
                        if let Some(meta) = records.iter().find(|r| c.matches_record(r)) {
                            edit_record(&path, meta, action, text)?;
                        }
                    }
                } else {
                    return None;
                }
                // Drop normally checkpoints a conversation. Do not recreate a removed record.
                c.deleted = true;
                if current {
                    if let Some(other) = self.agent_sessions.pop() {
                        self.conversation = other;
                    } else {
                        self.restart_agent(true);
                    }
                } else {
                    self.agent_sessions.remove(index?);
                }
            }
        }
        self.save_agent_panel();
        Some(())
    }
}

#[test]
fn local_session_edits_preserve_messages_and_other_profiles() {
    use SessionAction::*;
    let path =
        std::env::temp_dir().join(format!("winc-session-actions-{}.json", std::process::id()));
    let data = r#"[{"profile":"one","sessionId":"123","messages":[[true,"hello"]]},{"profile":"two","sessionId":"123","title":"unchanged"}]"#;
    std::fs::write(&path, data).unwrap();
    let records = history::read_records(&path);
    let meta = &records[0];
    edit_record(&path, meta, Rename, "focus").unwrap();
    edit_record(&path, meta, Archive, "").unwrap();
    let changed = history::read_records(&path);
    assert_eq!(
        changed[0].get("title").and_then(Json::as_str),
        Some("focus")
    );
    assert_eq!(
        changed[0].get("archived").and_then(Json::as_bool),
        Some(true)
    );
    assert_eq!(changed[0].get("messages"), meta.get("messages"));
    edit_record(&path, meta, Restore, "").unwrap();
    assert_eq!(
        history::read_records(&path)[0]
            .get("archived")
            .and_then(Json::as_bool),
        Some(false)
    );
    edit_record(&path, meta, Delete, "").unwrap();
    assert_eq!(history::read_records(&path), records[1..]);
    std::fs::remove_file(path).unwrap();
}
