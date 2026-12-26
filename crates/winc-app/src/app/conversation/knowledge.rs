//! Agent / journal integration. An activity is keyed by its source, never by a
//! sidebar index. Knowledge is resolved immediately before an ACP send.
use super::{App, Conversation, Json, history};
use crate::app::knowledge::Action;
use crate::app::workspace::switcher::SessionAction;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use winc_knowledge::{Activity, Id, Source, local_at, now};

mod context;
mod import;
#[cfg(test)]
mod tests;
pub(super) use context::{Authorization, reference_id};
pub(crate) use import::SourceState;
pub(in crate::app) use import::smart_import;

pub(super) const SOURCE_TITLE: &str = "工作日志 · 原文 #";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Turn {
    at: i64,
    pub(super) references: Vec<Id>,
}

pub(super) fn turns_json(turns: &BTreeMap<usize, Turn>) -> Json {
    Json::Array(
        turns
            .iter()
            .map(|(&row, t)| {
                // IDs are strings in JSON to preserve all 64 bits.
                let refs = t
                    .references
                    .iter()
                    .map(|id| Json::String(id.to_string()))
                    .collect();
                Json::Array(vec![
                    Json::Number(row as f64),
                    Json::Number(t.at as f64),
                    Json::Array(refs),
                ])
            })
            .collect(),
    )
}

pub(super) fn turns(record: &Json) -> BTreeMap<usize, Turn> {
    let messages = record
        .get("messages")
        .and_then(Json::as_array)
        .unwrap_or_default();
    let mut result: BTreeMap<_, _> = record
        .get("turns")
        .and_then(Json::as_array)
        .unwrap_or_default()
        .iter()
        .filter_map(|item| {
            let fields = item.as_array()?;
            let row = fields.first()?.as_number()? as usize;
            if !messages.get(row)?.as_array()?.first()?.as_bool()? {
                return None;
            }
            let at = fields.get(1)?.as_number()? as i64;
            let references = fields
                .get(2)?
                .as_array()?
                .iter()
                .filter_map(|id| id.as_str()?.parse().ok())
                .collect();
            Some((row, Turn { at, references }))
        })
        .collect();
    // Legacy transcripts have only one last-active timestamp. Freeze this
    // approximation when the old conversation is resumed on a later date.
    if !messages.is_empty() && !result.contains_key(&0) {
        let at = (history::activity_time(record) / 1_000_000) as i64;
        result.insert(
            0,
            Turn {
                at: -at,
                references: Vec::new(),
            },
        );
    }
    result
}

impl Conversation {
    pub(in crate::app::conversation) fn mark_knowledge_turn(&mut self, references: Vec<Id>) {
        let row = self.archived_prefix.len() + self.messages.len();
        self.turns.insert(
            row,
            Turn {
                at: now(),
                references,
            },
        );
    }

    pub(super) fn knowledge_record(&self) -> Option<(PathBuf, Json)> {
        if self.deleted || self.cwd.as_os_str().is_empty() {
            return None;
        }
        let mut record = self.history_record()?;
        if self.busy {
            // Don't cache an incomplete response under a completed turn's key.
            if let Json::Object(map) = &mut record
                && let Some(Json::Array(messages)) = map.get_mut("messages")
            {
                messages.truncate(self.archived_prefix.len() + self.turn_start);
            }
        }
        Some((self.cwd.clone(), record))
    }
}

fn session_activities(workspace: &Path, record: &Json) -> Vec<Activity> {
    let Some(session) = record.get("sessionId").and_then(Json::as_str) else {
        return vec![];
    };
    let Some(profile) = record.get("profile").and_then(Json::as_str) else {
        return vec![];
    };
    let Some(messages) = record.get("messages").and_then(Json::as_array) else {
        return vec![];
    };
    let through = record
        .get("knowledgeThrough")
        .and_then(Json::as_number)
        .map_or(messages.len(), |n| (n as usize).min(messages.len()));
    let messages = &messages[..through];
    let mut items = Vec::new();
    let marks = turns(record);
    let mut ranges = marks.range(..through).peekable();
    let mut prior_refs = std::collections::BTreeSet::new();
    while let Some((&start, turn)) = ranges.next() {
        let end = ranges.peek().map_or(messages.len(), |(row, _)| **row);
        // A later response in the same session may still depend on earlier knowledge.
        prior_refs.extend(turn.references.iter().copied());
        let mut original = String::new();
        let mut prompt = String::new();
        for message in &messages[start..end] {
            let Some(fields) = message.as_array() else {
                continue;
            };
            // Do not ingest tool details, tool output or reasoning.
            if fields.len() != 2 {
                continue;
            }
            let (Some(user), Some(body)) = (fields[0].as_bool(), fields[1].as_str()) else {
                continue;
            };
            if user && prompt.is_empty() {
                prompt = body
                    .lines()
                    .find(|s| !s.trim().is_empty())
                    .unwrap_or_default()
                    .trim()
                    .chars()
                    .take(140)
                    .collect();
            }
            original.push_str(if user {
                "## 用户\n\n"
            } else {
                "## Agent\n\n"
            });
            original.push_str(body);
            original.push_str("\n\n");
        }
        if prompt.is_empty() {
            continue;
        }
        let mut evidence = format!("{profile} · {session} · 消息 {}–{end}", start + 1);
        if turn.at <= 0 {
            evidence.push_str(" · 旧历史缺少逐轮时间，按会话最后活动时间归档，日期待核对");
        }
        let (day, time) = if turn.at == 0 {
            evidence.push_str(" · 无时间戳，暂按导入日归档");
            local_at(now())
        } else {
            local_at(turn.at.saturating_abs())
        };
        let key = serde_json::json!([workspace.to_string_lossy(), profile, session, start]);
        items.push(Activity {
            source: Source::Session,
            source_key: format!("session:{key}"),
            workspace: workspace.to_owned(),
            profile: profile.to_owned(),
            session: session.to_owned(),
            day,
            time,
            recorded: now(),
            text: prompt,
            original,
            evidence,
            references: prior_refs.iter().copied().collect(),
            ..Default::default()
        });
    }
    items
}

impl App {
    pub(super) fn knowledge_session_action(
        &mut self,
        source: Option<(PathBuf, Json)>,
        action: SessionAction,
    ) {
        let items = source
            .map(|(path, record)| session_activities(&path, &record))
            .unwrap_or_default();
        if items.is_empty() {
            self.flash("尚无已完成的会话内容");
            return;
        }
        let result = self.knowledge_store().and_then(|store| {
            store.update(move |state| {
                let mut id = 0;
                for item in items {
                    id = state.ingest(item)?;
                }
                Ok(id)
            })
        });
        match result {
            Ok(id) => {
                let command = match action {
                    SessionAction::Summarize => Action::Summary(id),
                    SessionAction::ContinueSummary => Action::Continue(id),
                    SessionAction::SelectForMerge => Action::Select(id),
                    _ => return,
                };
                self.knowledge_refresh();
                self.knowledge.sources.selecting_session = true;
                self.knowledge_action(command);
                self.knowledge.sources.selecting_session = false;
            }
            Err(error) => self.flash(error),
        }
    }

    /// Open a live conversation or browse the saved record without starting an
    /// adapter in the wrong workspace. A retained excerpt remains available after eviction.
    pub(in crate::app) fn knowledge_source(&mut self, activity: &Activity) {
        if activity.source == Source::Git
            && winc_editor::git::is_commit_hash(&activity.oid)
            && !winc_backend::is_remote(&activity.workspace)
            && let Some(root) = winc_editor::git::find_root(&activity.workspace)
        {
            self.show_log_commit(root, &activity.oid, true);
            return;
        }
        if activity.source == Source::Session {
            let row = activity
                .source_key
                .strip_prefix("session:")
                .and_then(|key| serde_json::from_str::<(String, String, String, usize)>(key).ok())
                .map(|(_, _, _, row)| row)
                .unwrap_or_default();
            let same = |c: &Conversation| {
                c.cwd == activity.workspace
                    && c.session.as_ref().or(c.resume.as_ref()) == Some(&activity.session)
                    && c.controls.profile.as_ref() == Some(&activity.profile)
                    && row >= c.archived_prefix.len()
                    && row < c.archived_prefix.len() + c.messages.len()
            };
            if same(&self.conversation) {
                self.seek_knowledge_message(row);
                return;
            }
            if let Some(i) = self.agent_sessions.iter().position(same) {
                self.switch_session(i);
                self.seek_knowledge_message(row);
                return;
            }
            if let Some(path) = Conversation::history_file(&activity.workspace)
                && let Some(record) = Conversation::records_at(path).into_iter().find(|r| {
                    r.get("sessionId").and_then(Json::as_str) == Some(activity.session.as_str())
                        && r.get("profile").and_then(Json::as_str)
                            == Some(activity.profile.as_str())
                })
            {
                if self.editor.root() != Some(activity.workspace.as_path())
                    || self.conversation.cwd == activity.workspace
                        && self.conversation.archived_prefix.len() > row
                {
                    // Keep other clones' sessions in their original workspace, including after restart.
                    if let Some(original) = session_activities(&activity.workspace, &record)
                        .into_iter()
                        .find(|item| item.source_key == activity.source_key)
                    {
                        self.show_knowledge_source(activity.id, &original.original);
                        return;
                    }
                } else {
                    self.park_conversation(false);
                    self.conversation.cwd = activity.workspace.clone();
                    self.conversation.workspace = self.editor.root().map(ToOwned::to_owned);
                    self.conversation.browse(&record);
                    self.seek_knowledge_message(row);
                    return;
                }
            }
        }
        let text = if activity.original.is_empty() {
            &activity.text
        } else {
            &activity.original
        };
        self.show_knowledge_source(activity.id, text);
        if activity.source != Source::Note {
            self.flash("原来源不可用，已打开本地留存的记录");
        }
    }

    fn show_knowledge_source(&mut self, id: Id, body: &str) {
        self.editor
            .show_output(&format!("{SOURCE_TITLE}{id}"), body);
        self.set_focus(crate::app::Focus::Editor);
        self.relayout();
        self.ensure_caret_visible();
        self.request_redraw();
    }

    fn seek_knowledge_message(&mut self, row: usize) {
        let c = &mut self.conversation;
        c.transcript.seek_message = row.checked_sub(c.archived_prefix.len());
        c.transcript.scroll = Some(0.);
        self.show_knowledge_agent();
    }

    fn show_knowledge_agent(&mut self) {
        if !self.focus_agent_context_tab() {
            self.show_agent();
        }
        self.request_redraw();
    }
}
