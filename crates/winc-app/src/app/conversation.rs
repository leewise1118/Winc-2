use super::*;
mod activity;
mod display;
pub(crate) use display::Detail;
pub(crate) mod config;
pub(crate) mod controls;
mod history;
pub(crate) mod knowledge;
mod mobile;
mod pictures;
mod navigation;
mod panel_state;
mod references;
mod review;
pub(crate) mod annotations;
mod sessions;
mod workspace_sessions;
pub(crate) mod tray;
pub(crate) use controls::Choice;
pub(crate) use sessions::SessionSidebar;
use std::collections::BTreeMap;
use winc_acp::{AsyncClient, Event};
use winc_config::Json;

pub(crate) struct Permission {
    pub(crate) row: usize,
    pub(crate) command: String,
    pub(crate) directory: String,
    diff: Tool,
    tool_id: Option<String>,
    pub(crate) choices: Vec<(String, String)>,
    once_index: Option<usize>,
    allow_index: Option<usize>,
}

fn auto_approve_option(options: &[(String, String, Option<String>)]) -> Option<usize> {
    options
        .iter()
        .position(|(_, _, kind)| kind.as_deref() == Some("allow_always"))
        .or_else(|| {
            options
                .iter()
                .position(|(_, _, kind)| kind.as_deref() == Some("allow_once"))
        })
        .or_else(|| {
            options.iter().position(|(_, _, kind)| {
                kind.as_deref()
                    .is_some_and(|k| k.to_ascii_lowercase().starts_with("allow"))
            })
        })
        .or_else(|| {
            options.iter().position(|(name, _, _)| {
                let lower = name.to_ascii_lowercase();
                let positive = lower.contains("allow")
                    || lower.contains("approve")
                    || lower.contains("accept")
                    || lower.contains("yes")
                    || name.contains("允许")
                    || name.contains("批准");
                let negative = lower.contains("reject")
                    || lower.contains("deny")
                    || lower.contains("cancel")
                    || name.contains("拒绝")
                    || name.contains("取消");
                positive && !negative
            })
        })
}
use activity::Tool;
#[derive(Default)]
pub(crate) struct Conversation {
    pub(crate) comments: Vec<annotations::Comment>,
    mobile: Option<mobile::Sharing>,
    restore_dsh: bool,
    custom_title: Option<String>,
    deleted: bool,
    sidebar_id: std::sync::OnceLock<u64>,
    pub(crate) unread: bool,
    pub(crate) input: TextField,
    pub(crate) draft_preview: crate::view::embedded::Draft,
    pub(crate) chips: Vec<Chip>,
    pub(crate) extra: Vec<String>,
    pub(crate) controls: controls::Controls,
    pub(crate) changes: BTreeMap<std::path::PathBuf, review::Change>,
    observed: BTreeMap<std::path::PathBuf, String>,
    destination: Option<(String, usize)>,
    followed: Option<(String, usize)>,
    pub(in crate::app) activity_time: u64,
    thought: Option<(usize, std::time::Instant)>,
    pub(crate) cwd: std::path::PathBuf,
    pub(crate) messages: Vec<(bool, String)>,
    pub(crate) transcript: Transcript,
    pub(crate) status: String,
    pub(crate) busy: bool,
    pub(crate) turn_clock: Option<std::time::Instant>,
    compaction: Option<(String, std::time::Instant)>,
    compaction_notice: Option<(NoticeKind, &'static str)>,
    pub(crate) approval: Option<(std::path::PathBuf, winc_config::AgentProfile)>,
    client: Option<AsyncClient>,
    pub(crate) session: Option<String>,
    resume: Option<String>,
    pub(crate) failed: bool,
    pub(crate) diagnostics: String,
    pub(crate) expanded: bool,
    started: bool,
    workspace: Option<std::path::PathBuf>,
    archived_prefix: Vec<(bool, String)>,
    // Absolute transcript rows include the prefix hidden by /clear.
    turns: BTreeMap<usize, knowledge::Turn>,
    draft_sources: Vec<(winc_knowledge::Id, u64)>,
    thread_sources: BTreeMap<String, Vec<winc_knowledge::Id>>,
    pub(crate) tray: tray::Tray,
    pending: BTreeMap<String, Permission>,
    open_groups: std::collections::BTreeSet<usize>,
    tools: BTreeMap<String, Tool>,
    next_prompt: usize,
    pub(crate) queue: std::collections::VecDeque<sessions::Prompt>,
    pub(crate) images_supported: bool,
    pub(crate) steering_supported: bool,
    // ACP request ID and stable local prompt ID, independent of queue position.
    pub(crate) steering: Option<(u64, usize)>,
    pub(crate) steer_failed: Option<usize>,
    git_result: Option<std::sync::mpsc::Receiver<Result<String, String>>>,
    refs: BTreeMap<String, String>,
    archived: bool,
    usage: Option<(u64, u64)>,
    turn_start: usize,
    pub(crate) active_reply: Option<usize>,
    pub(crate) streaming: bool,
    pub(crate) selectors: [Option<Rect>; 3],
    stopping: bool,
    pub(crate) buttons: Vec<(Rect, String, usize)>,
}

/// Cumulative layout and selection offsets after a message.
#[derive(Default, Clone, Copy)]
pub(crate) struct MessageEnd {
    pub(crate) y: f32,
    pub(crate) chars: usize,
    pub(crate) bytes: usize,
    pub(crate) paths: usize,
    pub(crate) prompt: f32,
}

#[derive(Default)]
pub(crate) struct Transcript {
    pub(crate) activity: BTreeMap<usize, display::ActivityRow>,
    pub(crate) detail: Detail,
    pub(crate) key: Option<super::preview::markdown::laid::Key>,
    pub(crate) blocks: Vec<crate::view::embedded::Blocks>,
    pub(crate) last_size: usize,
    pub(crate) last_count: usize,
    pub(crate) ends: Vec<MessageEnd>,
    pub(crate) animating: bool,
    pub(crate) pulse_due: Option<std::time::Instant>,
    pub(crate) last_frame: Option<std::time::Instant>,
    pub(crate) delta_at: Option<std::time::Instant>,
    pub(crate) scroll: Option<f32>,
    pub(crate) seek_message: Option<usize>,
    pub(crate) max: f32,
    pub(crate) top: f32,
    pub(crate) hits: Vec<(Rect, usize, usize)>,
    pub(crate) selection: Option<(usize, usize)>,
    pub(crate) all: String,
    pub(crate) links: Vec<(Rect, std::sync::Arc<str>)>,
    pub(crate) pressed: Option<(f32, f32, Option<std::sync::Arc<str>>)>,
    pub(crate) paths: Vec<navigation::TextPath>,
    pub(crate) last_prompt: f32,
    pub(crate) copies: Vec<(Rect, String)>,
}
impl Transcript {
    pub(crate) fn at(&self, x: f32, y: f32) -> Option<usize> {
        self.hits
            .iter()
            .min_by(|(a, ..), (b, ..)| {
                let distance =
                    |r: &Rect| (y - r.y - r.h / 2.).abs() * 1000. + (x - r.x - r.w / 2.).abs();
                distance(a).total_cmp(&distance(b))
            })
            .map(|(r, start, end)| if x < r.x + r.w / 2. { *start } else { *end })
    }
    pub(crate) fn selected(&self) -> Option<String> {
        let (a, b) = self.selection?;
        (a != b).then(|| {
            self.all
                .chars()
                .skip(a.min(b))
                .take(a.abs_diff(b))
                .collect()
        })
    }
}
impl Drop for Conversation {
    fn drop(&mut self) {
        self.stop();
        self.archive()
    }
}
impl Conversation {
    pub(crate) fn tool_links(&self, row: usize) -> (bool, bool) {
        self.tools
            .values()
            .find(|t| t.row == row)
            .map_or((false, false), |t| {
                (!t.locations.is_empty(), !t.diffs.is_empty())
            })
    }
    #[cfg(test)]
    pub(crate) fn is_tool(&self, row: usize) -> bool {
        self.tools.values().any(|t| t.row == row)
    }
    pub(crate) fn choose(&mut self, id: &str, index: usize) {
        if id.is_empty() {
            if let Some(tool) = self.tools.values_mut().find(|t| t.row == index) {
                tool.open = !self
                    .transcript
                    .activity
                    .get(&index)
                    .map_or(tool.open, |r| r.open);
                tool.toggled = true;
                if !tool.recorded {
                    self.messages[index].1 = tool.body();
                }
                self.transcript.blocks.truncate(index);
            }
            return;
        }
        let Some(p) = self.pending.remove(id) else {
            return;
        };
        self.tray.reset_detail();
        self.tray.request = self.tray.request.min(self.pending.len().saturating_sub(1));
        let choice = p.choices.get(index);
        let result = choice.map_or_else(
            || r#"{"outcome":{"outcome":"cancelled"}}"#.to_string(),
            |(_, option)| format!(r#"{{"outcome":{{"outcome":"selected","optionId":{option}}}}}"#),
        );
        if let Some(client) = &self.client
            && let Err(e) = client.reply(id, Ok(&result))
        {
            self.status = e.to_string();
        }
        self.messages[p.row]
            .1
            .push_str(&format!(" · {}", choice.map_or("cancelled", |v| &v.0)));
        self.transcript.blocks.truncate(p.row);
        self.mobile_permission(p.row, false);
        self.buttons.clear();
    }
    fn cancel_permissions(&mut self) {
        while let Some(id) = self.pending.keys().next().cloned() {
            self.choose(&id, usize::MAX)
        }
    }
    pub(super) fn approve_pending(&mut self) {
        let ready: Vec<_> = self
            .pending
            .iter()
            .filter_map(|(id, p)| p.allow_index.map(|i| (id.clone(), i)))
            .collect();
        for (id, index) in ready {
            self.choose(&id, index);
        }
    }
    pub(in crate::app) fn stop(&mut self) {
        self.cancel_permissions();
        if self.busy
            && !self.stopping
            && let Some(client) = &self.client
        {
            match client.cancel() {
                Ok(()) => {
                    self.stopping = true;
                    self.status = winc_i18n::t!("workspace-agent-stopping").into();
                    self.mobile_state(winc_protocol::State::Stopping);
                }
                Err(e) => self.status = e.to_string(),
            }
        }
    }
    pub(crate) fn show_pulse(&self) -> bool {
        self.busy
            && !self.failed
            && !self.stopping
            && !self.waiting_permission()
            && self.approval.is_none()
    }
    pub(crate) fn compaction_clock(&self) -> Option<std::time::Instant> {
        self.compaction.as_ref().filter(|_| self.show_pulse()).map(|(_, at)| *at)
    }

    fn update_compaction(&mut self, update: &Json) {
        let Some(id) = update.get("compactionId").and_then(Json::as_str) else { return };
        let status = update.get("status").and_then(Json::as_str);
        let current = self.compaction.as_ref().is_some_and(|(key, _)| key == id);
        if status == Some("in_progress") {
            if self.busy && !self.stopping && !current {
                self.compaction = Some((id.to_owned(), std::time::Instant::now()));
            }
            return;
        }
        if !current { return; }
        self.compaction_notice = Some(match status {
            Some("completed") => (NoticeKind::Info, winc_i18n::t!("workspace-agent-compacted")),
            Some("failed") => (NoticeKind::Warning, winc_i18n::t!("workspace-agent-compact-failed")),
            Some("cancelled") => (NoticeKind::Info, winc_i18n::t!("workspace-agent-compact-cancelled")),
            _ => return,
        });
        self.compaction = None;
    }

    pub(crate) fn progress_text(&self) -> &str {
        if self.waiting_permission() {
            return winc_i18n::t!("workspace-agent-waiting");
        }
        if self.compaction_clock().is_some() {
            return winc_i18n::t!("workspace-agent-compacting");
        }
        if self.show_pulse() && self.thought.is_some() {
            return winc_i18n::t!("workspace-agent-thinking");
        }
        if self.show_pulse()
            && !self.streaming
            && self.status == winc_i18n::t!("workspace-agent-generating")
        {
            return winc_i18n::t!("workspace-agent-running");
        }
        &self.status
    }
    fn finish_thought(&mut self) {
        let Some((row, _)) = self.thought.take() else {
            return;
        };
        if let Some(tool) = self.tools.get_mut(&format!("thought-{row}"))
            && tool.open
            && !tool.toggled
        {
            tool.open = false;
            self.messages[row].1 = tool.body();
            self.transcript.blocks.truncate(row);
        }
    }

    pub(in crate::app) fn incoming(&mut self, line: &str) {
        let Some(msg) = Json::parse(line) else { return };
        let Some(params) = msg.get("params") else {
            return;
        };
        match msg.get("method").and_then(Json::as_str) {
            Some("session/request_permission") => {
                let Some(id) = msg.get("id").map(Json::compact) else {
                    return;
                };
                if self.pending.contains_key(&id) {
                    return;
                }
                let raw_choices: Vec<_> = params
                    .get("options")
                    .and_then(Json::as_array)
                    .unwrap_or_default()
                    .iter()
                    .filter_map(|o| {
                        Some((
                            o.get("name")?.as_str()?.to_owned(),
                            o.get("optionId")?.compact(),
                            o.get("kind").and_then(Json::as_str).map(str::to_owned),
                        ))
                    })
                    .collect();
                let once_index=raw_choices.iter().position(|v| v.2.as_deref()==Some("allow_once"));
                let allow_index = auto_approve_option(&raw_choices);
                let choices: Vec<_> = raw_choices
                    .into_iter()
                    .map(|(name, option_id, _)| (name, option_id))
                    .collect();
                let title = params
                    .get("toolCall")
                    .and_then(|v| v.get("title"))
                    .and_then(Json::as_str)
                    .unwrap_or("Permission");
                let row = self.messages.len();
                self.streaming = false;
                let summary: String = title
                    .lines()
                    .next()
                    .unwrap_or_default()
                    .chars()
                    .take(80)
                    .collect();
                self.messages.push((
                    false,
                    format!(
                        "**{}** \u{b7} {summary}",
                        winc_i18n::t!("workspace-agent-access")
                    ),
                ));
                let cancel = self.stopping || !self.busy || choices.is_empty();
                let call = params.get("toolCall");
                let raw = call.and_then(|v| v.get("rawInput"));
                let command = raw
                    .and_then(|v| v.get("command").or_else(|| v.get("cmd")))
                    .map(|v| v.as_str().map(str::to_owned).unwrap_or_else(|| v.compact()))
                    .filter(|v| !v.is_empty())
                    .unwrap_or_else(|| title.to_owned());
                let directory = raw
                    .and_then(|v| v.get("cwd").or_else(|| v.get("workdir")))
                    .and_then(Json::as_str)
                    .map(str::to_owned)
                    .unwrap_or_else(|| self.cwd.display().to_string());
                let mut diff = Tool::default();
                if let Some(call) = call {
                    diff.update(call);
                }
                let tool_id = call
                    .and_then(|v| v.get("toolCallId"))
                    .and_then(Json::as_str)
                    .map(str::to_owned);
                self.pending.insert(
                    id.clone(),
                    Permission {
                        row,
                        choices,
                        once_index,
                        allow_index,
                        command,
                        directory,
                        diff,
                        tool_id,
                    },
                );
                self.mobile_permission(row, true);
                if cancel {
                    self.choose(&id, usize::MAX)
                } else if self.controls.full_access
                    && let Some(index) = allow_index
                {
                    self.choose(&id, index)
                }
            }
            Some("session/update") => {
                let Some(u) = params.get("update") else {
                    return;
                };
                if u.get("sessionUpdate").and_then(Json::as_str) == Some("compaction_update") {
                    if self.session.is_some() && params.get("sessionId").and_then(Json::as_str) == self.session.as_deref() {
                        self.update_compaction(u);
                    }
                    return;
                }
                self.controls.update(u);
                // session/load replays the same tool and reasoning events already
                // represented by the local transcript.
                if self.controls.readonly && self.resume.is_some() {
                    return;
                }
                if u.get("sessionUpdate").and_then(Json::as_str) == Some("agent_thought_chunk") {
                    if let Some(text) = u
                        .get("content")
                        .and_then(|v| v.get("text"))
                        .and_then(Json::as_str)
                    {
                        let (row, start) = *self.thought.get_or_insert_with(|| {
                            self.messages.push((false, String::new()));
                            (self.messages.len() - 1, std::time::Instant::now())
                        });
                        self.streaming = false;
                        let t = self
                            .tools
                            .entry(format!("thought-{row}"))
                            .or_insert_with(|| Tool {
                                row,
                                open: true,
                                reasoning: true,
                                title: winc_i18n::t!("workspace-agent-thinking").into(),
                                ..Default::default()
                            });
                        t.detail.push_str(text);
                        t.status = format!("{}s", start.elapsed().as_secs());
                        self.messages[row].1 = t.body();
                        self.transcript.blocks.truncate(row);
                    }
                    return;
                }
                if matches!(
                    u.get("sessionUpdate").and_then(Json::as_str),
                    Some("tool_call" | "agent_message_chunk")
                ) {
                    self.finish_thought();
                }
                self.activity(u);
                if self.busy && self.session.is_some()
                    && params.get("sessionId").and_then(Json::as_str) == self.session.as_deref()
                {
                    self.receive_pictures(u);
                }
            }
            _ => {
                if let (Some(id), Some(client)) = (msg.get("id"), &self.client) {
                    let _ = client.reply(&id.compact(), Err("Unsupported request"));
                }
            }
        }
    }
    fn apply_next_restore(&mut self) {
        if self.controls.pending.is_some() || self.controls.readonly {
            return;
        }
        let (Some(client), Some(sid)) = (&self.client, &self.session) else {
            self.controls.restore.clear();
            return;
        };
        while let Some((key, value)) = self.controls.next_restore() {
            let result = match &key {
                config::Key::Config(name) => client.set_config_option(sid, name, &value),
                config::Key::Model | config::Key::Mode => {
                    client.set_option(sid, key == config::Key::Model, &value)
                }
            };
            if let Ok(id) = result {
                self.controls.pending = Some((id, key, value));
                return;
            }
        }
    }
    fn receive(&mut self, event: Event) {
        if matches!(event, Event::Error { .. } | Event::Disconnected { .. })
            && let Some((_, id)) = self.steering.take()
        {
            self.steer_failed = Some(id);
        }
        match event {
            Event::Incoming(line) => self.incoming(&line),
            Event::SteeringSupport => self.steering_supported = true,
            Event::Setting(id, result)
                if self.steering.is_some_and(|(request, _)| request == id) =>
            {
                self.finish_steer(result);
            }
            Event::ImageSupport => self.images_supported = true,
            Event::Metadata(data) => self.controls.metadata(&data),
            Event::Setting(id, result) => {
                if self.controls.pending.as_ref().is_some_and(|p| p.0 == id)
                    && let Some((_, key, value)) = self.controls.pending.take()
                {
                    let restoring = !self.controls.restore.is_empty();
                    match result {
                        Ok(data) => {
                            self.controls.confirm(key, value, &data);
                            if restoring {
                                self.apply_next_restore();
                            } else {
                                self.controls.persist_prefs();
                                self.status = winc_i18n::t!("workspace-agent-updated").into();
                            }
                        }
                        Err(error) => {
                            if restoring {
                                self.apply_next_restore();
                            } else {
                                self.status = error;
                            }
                        }
                    }
                }
            }
            Event::Connected { session_id } => {
                if self.controls.readonly && self.resume.as_ref() != Some(&session_id) {
                    self.status = winc_i18n::t!("workspace-agent-restore-error").into();
                    self.client = None;
                    self.failed = true;
                    return;
                }
                self.mobile_connected(&session_id);
                self.controls.readonly = false;
                self.status = match self.resume.take() {
                    Some(old) if old == session_id => winc_i18n::t!("workspace-agent-restored"),
                    Some(_) => winc_i18n::t!("workspace-agent-fallback"),
                    None => winc_i18n::t!("workspace-agent-connected"),
                }
                .into();
                self.session = Some(session_id);
                self.failed = false;
                if let Some(profile) = self.controls.profile.clone()
                    && let Some(prefs) = config::load_prefs(&profile)
                {
                    self.controls.queue_saved_prefs(&prefs);
                    self.apply_next_restore();
                }
            }
            Event::TextDelta { session_id, text }
                if self.busy && self.session.as_ref() == Some(&session_id) =>
            {
                self.finish_thought();
                self.transcript.delta_at = Some(std::time::Instant::now());
                let row = self
                    .messages
                    .len()
                    .saturating_sub(usize::from(self.streaming));
                self.mobile_delta(row, &text);
                if self.streaming
                    && let Some((false, last)) = self.messages.last_mut()
                {
                    last.push_str(&text)
                } else {
                    self.active_reply = Some(self.messages.len());
                    self.messages.push((false, text));
                    self.streaming = true;
                }
            }
            Event::TurnFinished {
                session_id,
                stop_reason,
            } if self.session.as_ref() == Some(&session_id) => {
                self.compaction = None;
                if self.busy && stop_reason == "end_turn" {
                    self.collect_generated_images(&session_id);
                }
                self.busy = false;
                self.finish_activity(stop_reason == "end_turn");
                self.cancel_permissions();
                self.streaming = false;
                self.finish_thought();
                self.status = if stop_reason == "end_turn" {
                    winc_i18n::t!("workspace-agent-done").into()
                } else {
                    stop_reason
                };
                self.mobile_state(winc_protocol::State::Idle);
                self.archive();
            }
            Event::Error { message, stderr } => {
                self.compaction = None;
                self.finish_activity(false);
                self.finish_thought();
                self.cancel_permissions();
                if self.session.is_none() { self.mobile = None; }
                self.mobile_state(winc_protocol::State::Failed);
                self.status = message;
                self.diagnostics = stderr;
                self.failed = true;
                self.busy = false;
            }
            Event::Disconnected { stderr } => {
                self.mobile = None;
                self.compaction = None;
                self.finish_activity(false);
                self.finish_thought();
                self.cancel_permissions();
                self.status = winc_i18n::t!("workspace-agent-disconnected").into();
                self.diagnostics = stderr;
                self.failed = true;
                self.resume = self.session.take().or(self.resume.take());
                self.busy = false;
                self.session = None;
            }
            _ => {}
        }
    }
}
#[derive(Clone)]
pub(crate) struct Chip {
    png: Option<std::sync::Arc<[u8]>>,
    pub(crate) path: std::path::PathBuf,
    range: Option<std::ops::Range<usize>>,
    lines: Option<(usize, usize)>,
    snippet: Option<String>,
}
impl Chip {
    pub(crate) fn label(&self) -> String {
        let name = self
            .path
            .file_name()
            .map(|n| n.to_string_lossy())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| self.path.to_string_lossy());
        match self.lines {
            Some((start, end)) if start == end => format!("{name}:{start} ×"),
            Some((start, end)) => format!("{name}:{start}-{end} ×"),
            None if self.range.is_some() => format!("{name} (selection) ×"),
            None => format!("{name} ×"),
        }
    }
}
impl App {
    pub(in crate::app) fn agent_link(&mut self, id: &str, index: usize) {
        if id == "group" {
            let c = &mut self.conversation;
            if !c.open_groups.insert(index) {
                c.open_groups.remove(&index);
            }
            c.transcript.blocks.truncate(index);
            c.transcript.selection = None;
        } else if matches!(id, "diff" | "location") {
            self.tool_actions(index, id == "diff");
        } else if id == "copy" {
            if let Some((_, body)) = self.conversation.messages.get(index) {
                self.set_clipboard(body.clone(), false)
            }
        } else if id == "edit" {
            self.edit_prompt(index);
        } else {
            self.conversation.choose(id, index)
        }
    }
    fn agent_diff(&mut self, path: &std::path::Path, old: &str, new: &str) {
        use winc_editor::diff_view::{DiffSide, DiffView};
        let title = path.display().to_string();
        let language = winc_syntax::detect(&title);
        let left = DiffSide::new("Baseline", old, None, language);
        let right = DiffSide::new(title.clone(), new, Some(path.to_owned()), language);
        let mut view = DiffView::new(left, right);
        view.review_origin = Some((self.conversation.row_id(), path.to_owned(), false));
        self.show_compare(&title, view);
    }
    pub(in crate::app) fn attach_agent_context(&mut self) {
        let Some(doc) = self.editor.active() else {
            return;
        };
        if doc.title.as_deref().is_some_and(|title| title.starts_with(knowledge::SOURCE_TITLE)) {
            self.flash("请在工作日志中核对来源后从摘要继续");
            return;
        }
        if let Some(path) = doc.path.as_deref()
            && let Err(error) = self.check_knowledge_path(path)
        {
            self.flash(error);
            return;
        }
        let range = doc.selection.from()..doc.selection.to();
        let selected = !range.is_empty();
        let lines = doc.text().rope().and_then(|rope| {
            selected
                .then(|| {
                    (range.end <= rope.len_chars()).then(|| {
                        (
                            rope.char_to_line(range.start) + 1,
                            rope.char_to_line(range.end - 1) + 1,
                        )
                    })
                })
                .flatten()
        });
        let (path, range, snippet) = if let Some(path) = doc.path.clone() {
            (path, selected.then_some(range), None)
        } else {
            let Some(rope) = doc.text().rope() else {
                return;
            };
            let body = if selected && range.end <= rope.len_chars() {
                rope.slice(range).to_string()
            } else {
                rope.to_string()
            };
            (std::path::PathBuf::from(doc.name().as_ref()), None, Some(body))
        };
        self.conversation.chips.push(Chip {
            png: None,
            path,
            range,
            lines,
            snippet,
        });
        if !self.focus_agent_context_tab() {
            self.show_agent()
        }
        self.request_redraw();
    }
    fn agent_text(&self, path: &std::path::Path) -> Result<String, String> {
        self.check_knowledge_path(path)?;
        if let Some(doc) = self
            .editor
            .documents
            .iter()
            .find(|d| d.path.as_deref() == Some(path))
        {
            return doc
                .text()
                .rope()
                .map(ToString::to_string)
                .ok_or_else(|| "Not a text document".to_string());
        }
        std::fs::read_to_string(path).map_err(|e| e.to_string())
    }
    fn agent_context(&self) -> Result<Vec<String>, String> {
        let mut blocks = vec![self.conversation.input.text().to_owned()];
        for chip in &self.conversation.chips {
            self.check_knowledge_path(&chip.path)?;
            if references::mime(&chip.path).is_some() {
                continue;
            }
            if chip.path.is_dir() {
                blocks.push(format!("Folder: {}", chip.path.display()));
                continue;
            }
            if let Some(body) = &chip.snippet {
                let (start, end) = chip
                    .lines
                    .unwrap_or_else(|| (1, body.lines().count().max(1)));
                blocks.push(format!("{}:{start}-{end}\n{body}", chip.path.display()));
                continue;
            }
            let text = self.agent_text(&chip.path)?;
            let (start, end, body) = if let Some(r) = chip.range.clone() {
                let rope = ropey::Rope::from_str(&text);
                if r.end > rope.len_chars() {
                    return Err(winc_i18n::t!("workspace-agent-selection-changed").into());
                }
                (
                    rope.char_to_line(r.start) + 1,
                    rope.char_to_line(r.end - 1) + 1,
                    rope.slice(r).to_string(),
                )
            } else {
                (1, text.lines().count().max(1), text)
            };
            blocks.push(format!("{}:{start}-{end}\n{body}", chip.path.display()));
        }
        for kind in &self.conversation.extra {
            if knowledge::reference_id(kind).is_some() {
                // Resolve at actual dispatch, including queued and steered turns.
                continue;
            }
            let mut output = String::new();
            if let Some(value) = self.conversation.refs.get(kind) {
                output.clone_from(value)
            } else if kind == "@terminal" {
                if let Some(tab) = self.terminal.tabs.get(self.terminal.active) {
                    for line in &tab.rows {
                        output.push_str(&line.text);
                        output.push('\n')
                    }
                }
            } else {
                for doc in &self.editor.documents {
                    if kind == "@diagnostics:current"
                        && !self
                            .editor
                            .active()
                            .is_some_and(|active| std::ptr::eq(active, doc))
                    {
                        continue;
                    }
                    let Some(rope) = doc.text().rope() else {
                        continue;
                    };
                    for (range, item) in doc.diagnostics(0..usize::MAX) {
                        output.push_str(&format!(
                            "{}:{} {}\n",
                            doc.name(),
                            rope.char_to_line(range.start.min(rope.len_chars())) + 1,
                            item.message
                        ));
                    }
                }
            }
            blocks.push(format!("{kind}\n{output}"));
        }
        self.append_review_comments(&mut blocks[0])?;
        Ok(blocks)
    }
    fn read_agent_file(&self, line: &str) -> bool {
        let Some(msg) = Json::parse(line) else {
            return false;
        };
        if msg.get("method").and_then(Json::as_str) != Some("fs/read_text_file") {
            return false;
        }
        let Some(id) = msg.get("id") else { return true };
        let result = (|| -> Result<String, String> {
            let p = msg.get("params").ok_or("Missing params")?;
            if p.get("sessionId").and_then(Json::as_str) != self.conversation.session.as_deref() {
                return Err("Invalid session".into());
            }
            let path =
                std::path::Path::new(p.get("path").and_then(Json::as_str).ok_or("Missing path")?);
            if !path.is_absolute() {
                return Err("Expected absolute path".into());
            }
            let text = self.agent_text(path)?;
            let start = p.get("line").and_then(Json::as_number).unwrap_or(1.) as usize;
            let limit = p
                .get("limit")
                .and_then(Json::as_number)
                .map_or(usize::MAX, |n| n as usize);
            let value: String = text
                .split_inclusive('\n')
                .skip(start.saturating_sub(1))
                .take(limit)
                .collect();
            Ok(format!(
                r#"{{"content":{}}}"#,
                Json::String(value).compact()
            ))
        })();
        if let Some(client) = &self.conversation.client {
            let _ = client.reply(&id.compact(), result.as_deref().map_err(String::as_str));
        }
        true
    }
    pub(crate) fn agent_focused(&self) -> bool {
        self.focus == Focus::Agent || (self.focus == Focus::Editor && self.agent_in_editor())
    }
    pub(in crate::app) fn restart_agent(&mut self, fresh: bool) {
        let c = &mut self.conversation;
        c.mobile = None;
        c.stop();
        if fresh {
            let profile = c.controls.profile.clone();
            let changes = std::mem::take(&mut c.changes);
            let follow = c.controls.follow;
            *c = Conversation::default();
            c.controls.profile = profile;
            c.changes = changes;
            c.controls.follow = follow;
        } else {
            c.client = None;
            c.images_supported = false;
            c.steering_supported = false;
            if let Some((_, id)) = c.steering.take() {
                c.steer_failed = Some(id);
            }
            c.started = false;
            c.failed = false;
            c.expanded = false;
            c.busy = false;
            c.compaction = None;
            c.streaming = false;
            c.thought = None;
            c.controls.pending = None;
            c.controls.settings.clear();
            c.controls.commands.clear();
            c.controls.plan.clear();
            c.controls.legacy.clear();
            c.controls.menu.clear();
            // A reconnected adapter may reuse tool IDs from the previous connection.
            c.tools = std::mem::take(&mut c.tools)
                .into_values()
                .map(|tool| (format!("previous-{}", tool.row), tool))
                .collect();
            c.buttons.clear();
            c.resume = c.session.take().or(c.resume.take());
        }
        self.start_agent(false);
        self.request_redraw();
    }
    pub(in crate::app) fn refresh_agent_profiles(&mut self) {
        let project = self
            .editor
            .root()
            .and_then(Config::load_project)
            .and_then(|(cfg, _)| cfg);
        let profiles: Vec<_> = self
            .config
            .agent_profiles
            .keys()
            .chain(project.iter().flat_map(|p| p.agent_profiles.keys()))
            .cloned()
            .collect();
        for c in std::iter::once(&mut self.conversation).chain(&mut self.agent_sessions) {
            c.controls.profiles = profiles.clone();
            if c.client.is_none() && c.failed && c.messages.is_empty() {
                c.started = false;
                c.failed = false;
                c.expanded = false;
                c.controls.profile = None;
            }
        }
    }
    fn sync_agent_workspace(&mut self) {
        let root = self.editor.root();
        if self.conversation.started && self.conversation.workspace.as_deref() != root {
            self.agent_sidebar = Default::default();
            self.agent_sessions.clear();
            self.conversation = Conversation::default();
        }
    }
    pub(crate) fn start_agent(&mut self, approve: bool) {
        self.sync_agent_workspace();
        let c = &mut self.conversation;
        if c.started && !approve {
            return;
        }
        if !c.started && c.input.text().is_empty() {
            c.input = TextField::multiline();
        }
        if c.activity_time == 0 && c.resume.is_none() {
            c.activity_time = history::now_micros();
        }
        c.started = true;
        let root = self.editor.root();
        c.workspace = root.map(ToOwned::to_owned);
        let home = std::env::home_dir().unwrap_or_default();
        let active = self.editor.active().and_then(|d| d.path.as_deref());
        if c.cwd.as_os_str().is_empty() {
            c.cwd = winc_acp::working_directory(root, active, &home).to_owned();
        }
        let mut project = root.and_then(Config::load_project).and_then(|(cfg, _)| cfg);
        let mut config = self.config.clone();
        c.controls.profiles = config
            .agent_profiles
            .keys()
            .chain(project.iter().flat_map(|p| p.agent_profiles.keys()))
            .cloned()
            .collect();
        c.controls.profiles.sort();
        c.controls.profiles.dedup();
        if let Some(profile) = &c.controls.profile {
            if let Some(p) = &mut project
                && p.agent_default_profile.as_ref() != Some(profile)
            {
                p.agent_default_profile = None
            }
            config.agent_default_profile = Some(profile.clone());
        }
        c.controls.profile = project
            .as_ref()
            .and_then(|p| p.agent_default_profile.clone())
            .or_else(|| config.agent_default_profile.clone());
        let mut command = config.agent_profile(project.as_ref(), false);
        if matches!(
            command,
            Err(winc_config::AgentProfileError::ProjectApprovalRequired)
        ) && let (Some(root), Ok(profile)) = (root, config.agent_profile(project.as_ref(), true))
        {
            let current = (root.to_owned(), profile.clone());
            if !approve || c.approval.as_ref() != Some(&current) {
                c.status = format!(
                    "{}: {} {:?} (env: {:?})",
                    winc_i18n::t!("workspace-agent-command"),
                    profile.command,
                    profile.args,
                    profile.env.keys()
                );
                c.approval = Some(current);
                return;
            }
            command = config.agent_profile(project.as_ref(), true);
        }
        c.approval = None;
        let Ok(command) = command else {
            c.status = winc_i18n::t!("workspace-agent-configure").into();
            c.failed = true;
            c.diagnostics=r#"{"agent":{"defaultProfile":"local","profiles":{"local":{"command":"your-acp-agent","args":[],"env":{}}}}}"#.into();
            c.expanded = true;
            return;
        };
        let Some(command) = crate::app::settings::acp::command(command, root) else {
            c.failed = true;
            c.status = winc_i18n::t!("settings-acp-missing").into();
            return;
        };
        let Some(proxy) = self.link.proxy.clone() else {
            return;
        };
        c.status = winc_i18n::t!("workspace-agent-connecting").into();
        c.client = Some(AsyncClient::connect(
            command,
            c.cwd.clone(),
            c.resume.clone(),
            move || {
                let _ = proxy.send_event(UserEvent::Agent);
            },
        ));
    }
    pub(in crate::app) fn poll_agent(&mut self) {
        self.sync_agent_workspace();
        for index in 0..self.agent_sessions.len() {
            std::mem::swap(&mut self.conversation, &mut self.agent_sessions[index]);
            self.poll_conversation(false);
            std::mem::swap(&mut self.conversation, &mut self.agent_sessions[index]);
        }
        self.poll_conversation(true);
        self.resume_dsh();
        self.refresh_agent_menu();
        self.request_redraw();
    }
    fn poll_conversation(&mut self, active: bool) {
        self.poll_patch();
        if let Some(client) = &self.conversation.client {
            for event in client.drain() {
                let pending = self.conversation.pending.len();
                let was_busy = self.conversation.busy;
                let near_limit = self.conversation.near_limit();
                let mut handled = false;
                if let Event::Incoming(line) = &event {
                    handled = self.read_agent_file(line) || self.agent_write_request(line);
                }
                if handled
                    && let Event::Incoming(line) = &event
                    && let Some(data) = Json::parse(line)
                    && let Some(p) = data.get("params")
                    && let Some(path) = p.get("path").and_then(Json::as_str)
                {
                    self.conversation.destination = Some((
                        path.into(),
                        p.get("line").and_then(Json::as_number).unwrap_or(1.) as usize,
                    ));
                }
                if handled {
                    continue;
                }
                self.conversation.receive(event);
                if let Some((kind, note)) = self.conversation.compaction_notice.take() {
                    self.notify(kind, format!("{} · {note}", self.conversation.session_title()));
                }
                if was_busy && !self.conversation.busy {
                    self.capture_knowledge_turn();
                    self.conversation.unread = !(active && self.window.focused && self.agent_focused());
                }
                let c = &self.conversation;
                if !near_limit && c.near_limit() {
                    self.notify(
                        NoticeKind::Warning,
                        winc_i18n::t!("workspace-agent-compact-soon"),
                    );
                }
                let c = &self.conversation;
                if c.pending.len() > pending || (was_busy && !c.busy) {
                    let note = if c.pending.len() > pending {
                        winc_i18n::t!("workspace-agent-waiting")
                    } else if c.failed || c.stopping {
                        &c.status
                    } else {
                        winc_i18n::t!("workspace-agent-done")
                    };
                    self.notify(NoticeKind::Info, format!("{} · {note}", c.session_title()));
                }
                if self.conversation.client.is_none() {
                    break;
                }
            }
        }
        if active {
            self.follow_activity()
        }
        self.conversation.send_next();
    }
    pub(in crate::app) fn agent_submit(&mut self) {
        self.submit_input(false);
    }
    pub(in crate::app) fn submit_input(&mut self, steer: bool) {
        self.sync_agent_workspace();
        if self.conversation.busy && !self.conversation.has_prompt() {
            self.conversation.stop();
            return;
        }
        let input = self.conversation.input.text().trim();
        if input == "/history" || input.starts_with("/history ") {
            let query = input[8..].trim().to_owned();
            self.conversation.input.set_text("");
            self.conversation.history_filter(&query, false);
            let anchor = self.agent_parts(self.agent_in_editor()).1;
            self.show_agent_menu(anchor);
            return;
        }
        match input {
            "/new" => {
                self.conversation.input.set_text("");
                self.new_parallel();
                return;
            }
            "/clear" if !self.conversation.busy => {
                let c = &mut self.conversation;
                c.mobile = None;
                c.archive();
                c.archived_prefix.append(&mut c.messages);
                c.tools.clear();
                c.open_groups.clear();
                c.observed.clear();
                c.buttons.clear();
                c.thought = None;
                c.transcript = Default::default();
                c.input.set_text("");
                c.controls.menu.clear();
                return;
            }
            _ => {}
        }
        if self.conversation.controls.readonly || self.conversation.controls.pending.is_some() {
            return;
        }
        if self.conversation.git_result.is_some() {
            self.flash(winc_i18n::t!("workspace-agent-loading-diff"));
            return;
        }
        let blocks = match self.agent_context() {
            Ok(v) => v,
            Err(e) => {
                if !self.conversation.comments.is_empty() {
                    self.flash(&e);
                }
                self.conversation.status = e;
                return;
            }
        };
        let authorization = match self.knowledge_authorization() {
            Ok(value) => value,
            Err(error) => {
                self.flash(&error);
                self.conversation.status = error;
                return;
            }
        };
        let c = &mut self.conversation;
        if c.failed || c.session.is_none() || !c.has_prompt() {
            return;
        }
        let images = match c.images() {
            Ok(images) => images,
            Err(e) => {
                c.status = e;
                return;
            }
        };
        c.queue.push_back(sessions::Prompt {
            id: c.next_prompt,
            blocks,
            images,
            chips: std::mem::take(&mut c.chips),
            extra: std::mem::take(&mut c.extra),
            authorization,
        });
        c.draft_sources.clear();
        c.comments.clear();
        let queued = c.next_prompt;
        c.next_prompt += 1;
        c.controls.menu.clear();
        c.controls.query.clear();
        c.input = TextField::multiline();
        if !c.busy {
            c.stopping = false
        }
        if steer && c.can_steer() {
            c.steer_prompt(queued);
        } else {
            c.send_next();
        }
    }
    pub(crate) fn agent_follow_rect(&self, input: Rect, send: Rect) -> Rect {
        Rect::new(input.x + 3., send.y, 59., send.h)
    }
    // A 24px change in track height can put the same pointer alternately
    // above and below the bottom threshold. Keep the grab geometry stable.
    pub(in crate::app) fn agent_bottom_bar(&self) -> bool {
        match self.pointer.drag {
            Drag::AgentScroll { bottom_bar, .. } => bottom_bar,
            _ => self.conversation.transcript.scroll.is_some(),
        }
    }
    pub(crate) fn agent_bars(&self) -> Vec<(String, Choice)> {
        let c = &self.conversation;
        let mut bars = Vec::new();
        if self.agent_bottom_bar() {
            bars.push((
                winc_i18n::t!("workspace-agent-bottom").into(),
                Choice::Bottom,
            ))
        }
        if !c.comments.is_empty() {
            bars.push((winc_i18n::t!("review-pending", count = c.comments.len()), Choice::Comments));
        }
        if c.has_review() {
            bars.push((c.review_title(), Choice::Review))
        }
        if !c.controls.plan.is_empty() {
            bars.push((
                winc_i18n::t!("workspace-agent-plan", count = c.controls.plan.len()),
                Choice::Plan,
            ));
            if c.controls.plan_open {
                bars.extend(
                    c.controls
                        .plan
                        .iter()
                        .take(6)
                        .map(|p| (p.clone(), Choice::Plan)),
                )
            }
        }
        bars
    }
    pub(crate) fn agent_popup(&self, log: Rect) -> Rect {
        let menu = &self.conversation.controls;
        let width = log.w.min(320.);
        let rows = menu.menu.len().min(9).min(((log.h - 18.) / 32.) as usize);
        let h = (rows as f32 * 32. + 10.).min(log.h);
        Rect::new(log.x, log.y + log.h - h - 3., width, h)
    }
    pub(crate) fn agent_parts(&self, editor: bool) -> (Rect, Rect, Rect) {
        let (row, _, _) = self.agent_header(editor);
        let mut area = self.agent_area(editor);
        if let Some((side, false)) = self.session_panel(editor) {
            area.x += side.w;
            area.w -= side.w;
        }
        let bottom = area.y + area.h;
        let draft = &self.conversation.draft_preview;
        let preview = draft.source_extra.min((area.h * 0.4 - 60.).max(0.));
        let input = Rect::new(
            area.x + 8.,
            bottom
                - preview
                - if (0..3).any(|i| self.conversation.controls.primary(i).is_some()) {
                    140.
                } else {
                    110.
                },
            (area.w - 16.).max(0.),
            60. + preview,
        )
        .intersect(area);
        let button = Rect::new(area.right() - 84., bottom - 43., 68., 28.).intersect(area);
        let log = Rect::new(
            area.x + 8.,
            row.y + row.h,
            input.w,
            (input.y
                - row.y
                - row.h
                - 8.
                - 24. * (self.conversation.chips.len() + self.conversation.extra.len()) as f32
                - self.conversation.bar_height(self.agent_bottom_bar())
                - self.conversation.tray_height(input.y - row.bottom()))
            .max(0.),
        );
        (log, input, button)
    }
}

#[test]
fn agent_steering_ack_keeps_the_original_turn_and_queue_order() {
    let mut c = Conversation::default();
    c.busy = true;
    c.session = Some("local".into());
    assert!(!c.can_steer());
    c.receive(Event::SteeringSupport);
    assert!(c.can_steer());
    for id in 0..3 {
        c.queue.push_back(sessions::Prompt {
            id,
            blocks: vec![id.to_string()],
            images: vec![],
            chips: vec![],
            extra: vec![],
            authorization: None,
        });
    }
    c.steering = Some((42, 1));
    c.manage_queue(1, false);
    assert_eq!(c.queue.len(), 3);
    c.receive(Event::Setting(43, Ok("{}".into())));
    assert_eq!(c.steering, Some((42, 1)));
    for _ in 0..2 {
        c.receive(Event::Setting(42, Ok(r#"{"outcome":"injected"}"#.into())));
    }
    assert!(c.busy);
    assert_eq!(c.messages, [(true, "1".to_owned())]);
    assert_eq!(c.queue.iter().map(|p| p.id).collect::<Vec<_>>(), [0, 2]);
    c.steering = Some((44, 2));
    c.receive(Event::Setting(44, Err("rejected".into())));
    assert_eq!(c.steer_failed, Some(2));
    assert_eq!(c.queue.len(), 2);
    c.steering = Some((45, 2));
    c.receive(Event::Setting(
        45,
        Ok(r#"{"outcome":"promptRequired"}"#.into()),
    ));
    assert!(c.steering.is_none() && c.steer_failed.is_none());
    assert_eq!(c.queue.len(), 2);
    c.incoming(r#"{"id":1,"method":"session/request_permission","params":{"options":[{"optionId":"ok","name":"Once"}]}}"#);
    assert!(!c.can_steer());
}
#[test]
fn conversation_permissions_are_single_use() {
    let mut c = Conversation::default();
    c.busy = true;
    for id in [1, 2] {
        c.incoming(&format!(r#"{{"id":{id},"method":"session/request_permission","params":{{"options":[{{"optionId":"ok","name":"Once"}}]}}}}"#));
    }
    c.choose("1", 0);
    c.choose("1", 0);
    assert_eq!(c.pending.len(), 1);
    c.stop();
    assert!(c.pending.is_empty());
    assert_eq!(c.messages[0].1.matches("Once").count(), 1);
    assert!(c.messages[1].1.ends_with("cancelled"));
}

#[test]
fn conversation_keeps_only_current_turn() {
    let mut c = Conversation::default();
    c.receive(Event::Connected {
        session_id: "a".into(),
    });
    c.busy = true;
    for (id, text) in [("a", "你"), ("old", "x"), ("a", "好")] {
        c.receive(Event::TextDelta {
            session_id: id.into(),
            text: text.into(),
        });
    }
    c.receive(Event::TurnFinished {
        session_id: "a".into(),
        stop_reason: "cancelled".into(),
    });
    assert_eq!(c.messages, vec![(false, "你好".to_owned())]);
    assert!(!c.busy);
}
#[test]
fn agent_browse_resets_transient_state() {
    let mut c = Conversation::default();
    c.busy = true;
    c.controls.follow = true;
    c.controls.plan.push("old".into());
    c.extra.push("@terminal".into());
    c.input.set_text("private draft");
    c.browse(
        &Json::parse(
            r#"{"profile":"other","sessionId":"previous","messages":[[true,"question"]]}"#,
        )
        .unwrap(),
    );
    assert!(!c.busy && !c.controls.follow && c.controls.readonly);
    assert!(c.controls.plan.is_empty() && c.extra.is_empty() && c.input.text().is_empty());
    assert_eq!(c.messages, [(true, "question".into())]);
    assert_eq!(c.resume.as_deref(), Some("previous"));
    c.receive(Event::Connected {
        session_id: "different".into(),
    });
    assert!(c.controls.readonly && c.session.is_none());
    c.input.insert("pending draft");
    c.receive(Event::Disconnected {
        stderr: String::new(),
    });
    assert_eq!(c.resume.as_deref(), Some("previous"));
    c.receive(Event::Connected {
        session_id: "previous".into(),
    });
    assert!(!c.controls.readonly && !c.failed);
    assert_eq!(c.input.text(), "pending draft");
}

#[test]
fn agent_thought_folds_without_hiding_the_answer() {
    let mut c = Conversation::default();
    c.session = Some("local".into());
    c.busy = true;
    c.incoming(r#"{"method":"session/update","params":{"update":{"sessionUpdate":"agent_thought_chunk","content":{"text":"working"}}}}"#);
    assert!(c.messages[0].1.contains("working"));
    c.receive(Event::TextDelta {
        session_id: "local".into(),
        text: "final answer".into(),
    });
    assert_eq!(c.active_reply, Some(1));
    assert!(!c.messages[0].1.contains("working"));
    c.receive(Event::TurnFinished {
        session_id: "local".into(),
        stop_reason: "end_turn".into(),
    });
    assert_eq!(c.messages[1].1, "final answer");
    assert!(!c.is_tool(1));
    c.choose("", 0);
    assert!(c.messages[0].1.contains("working"));
}

#[test]
fn agent_compaction_tracks_live_session_and_resets_on_turn_end() {
    let mut c = Conversation::default();
    c.session = Some("main".into());
    c.status = "generating".into();
    let update = |c: &mut Conversation, sid: &str, id: &str, status: &str| {
        c.incoming(&format!(
            r#"{{"method":"session/update","params":{{"sessionId":"{sid}","update":{{"sessionUpdate":"compaction_update","compactionId":"{id}","status":"{status}"}}}}}}"#
        ));
    };
    update(&mut c, "main", "old", "completed");
    assert!(c.compaction_notice.is_none());
    c.busy = true;
    update(&mut c, "other", "a", "in_progress");
    assert!(c.compaction_clock().is_none());
    for status in ["completed", "failed", "cancelled"] {
        update(&mut c, "main", "a", "in_progress");
        let at = c.compaction_clock().unwrap();
        update(&mut c, "main", "a", "in_progress");
        update(&mut c, "main", "old", "completed");
        assert_eq!(c.compaction_clock(), Some(at));
        assert_eq!(c.progress_text(), winc_i18n::t!("workspace-agent-compacting"));
        update(&mut c, "main", "a", status);
        assert!(c.compaction_notice.take().is_some());
        assert_eq!(c.progress_text(), "generating");
    }
    update(&mut c, "main", "b", "in_progress");
    c.receive(Event::TurnFinished { session_id: "main".into(), stop_reason: "end_turn".into() });
    assert!(c.compaction.is_none());
}

#[test]
fn agent_updates_replace_commands_and_merge_tool_progress() {
    let mut c = Conversation::default();
    for update in [
        r#"{"sessionUpdate":"available_commands_update","availableCommands":[{"name":"old"}]}"#,
        r#"{"sessionUpdate":"available_commands_update","availableCommands":[{"name":"new"},{"name":"$drawio"}]}"#,
        r#"{"sessionUpdate":"agent_thought_chunk","content":{"text":"progress"}}"#,
        r#"{"sessionUpdate":"tool_call","toolCallId":"thought-0","title":"build"}"#,
        r#"{"sessionUpdate":"tool_call_update","toolCallId":"thought-0","status":"failed"}"#,
        r#"{"sessionUpdate":"plan","entries":[{"status":"completed","content":"build"}]}"#,
    ] {
        c.incoming(&format!(
            r#"{{"method":"session/update","params":{{"update":{update}}}}}"#
        ));
    }
    assert_eq!(c.controls.commands, ["/new", "$drawio"]);
    assert_eq!(c.controls.plan.len(), 1);
    assert_eq!(c.messages.len(), 2);
    assert!(
        c.messages[1]
            .1
            .contains(winc_i18n::t!("workspace-agent-failed"))
    );
    assert!(!c.messages[0].1.contains("progress"));
    c.choose("", 0);
    assert!(c.messages[0].1.contains("progress"));
}

#[test]
fn agent_config_updates_are_authoritative() {
    use config::Key;
    let mut c = Conversation::default();
    c.receive(Event::Metadata(r#"{"models":{"currentModelId":"old","availableModels":[{"modelId":"old"}]},"modes":{"currentModeId":"default","availableModes":[{"id":"default"}]},"configOptions":[{"id":"provider-model","type":"select","category":"model","currentValue":"a","options":[{"value":"a"},{"value":"b"}]}]}"#.into()));
    assert_eq!(c.controls.settings.len(), 2);
    assert_eq!(c.controls.primary(2).unwrap().key, Key::Mode);
    let key = Key::Config("provider-model".into());
    c.controls.pending = Some((4, key.clone(), "b".into()));
    c.receive(Event::Setting(5, Ok("{}".into())));
    assert!(c.controls.pending.is_some());
    c.receive(Event::Setting(4, Err("denied".into())));
    assert_eq!(c.status, "denied");
    assert_eq!(c.controls.primary(0).unwrap().label(), "a");
    c.controls.pending = Some((6, key, "b".into()));
    c.receive(Event::Setting(6,Ok(r#"{"configOptions":[{"id":"provider-model","type":"select","category":"model","currentValue":"b","options":[{"value":"b"}]},{"id":"reasoning_effort","type":"select","currentValue":"low","options":[{"value":"low"}]}]}"#.into())));
    assert_eq!(c.controls.primary(0).unwrap().label(), "b");
    assert_eq!(c.controls.primary(1).unwrap().current, "low");
    c.incoming(r#"{"method":"session/update","params":{"update":{"sessionUpdate":"config_option_update","configOptions":[]}}}"#);
    assert!(c.controls.primary(1).is_none());
    assert_eq!(c.controls.primary(0).unwrap().key, Key::Model);
}
