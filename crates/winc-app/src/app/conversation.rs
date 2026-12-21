use super::*;
pub(crate) mod config;
pub(crate) mod controls;
mod history;
mod review;
pub(crate) use controls::Choice;
use std::collections::BTreeMap;
use winc_acp::{AsyncClient, Event};
use winc_config::Json;

struct Permission {
    row: usize,
    choices: Vec<(String, String)>,
}
#[derive(Default)]
struct Tool {
    row: usize,
    title: String,
    status: String,
    detail: String,
    open: bool,
    location: Option<(String, usize)>,
    diff: Option<(String, String, String)>,
}
impl Tool {
    fn body(&self) -> String {
        let marker = if self.open { "▾" } else { "▸" };
        let detail = if self.open { self.detail.as_str() } else { "" };
        format!(
            "{marker} **{}** · {}\n\n{}",
            self.title, self.status, detail
        )
    }
}

#[derive(Default)]
pub(crate) struct Conversation {
    pub(crate) input: TextField,
    pub(crate) chips: Vec<Chip>,
    pub(crate) extra: Vec<String>,
    pub(crate) controls: controls::Controls,
    pub(crate) changes: BTreeMap<std::path::PathBuf, review::Change>,
    thought: Option<(usize, std::time::Instant)>,
    pub(crate) cwd: std::path::PathBuf,
    pub(crate) messages: Vec<(bool, String)>,
    pub(crate) transcript: Transcript,
    pub(crate) status: String,
    pub(crate) busy: bool,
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
    pending: BTreeMap<String, Permission>,
    tools: BTreeMap<String, Tool>,
    streaming: bool,
    stopping: bool,
    pub(crate) buttons: Vec<(Rect, String, usize)>,
}

#[derive(Default)]
pub(crate) struct Transcript {
    pub(crate) key: Option<super::preview::markdown::laid::Key>,
    pub(crate) blocks: Vec<Vec<(u64, winc_typeset::LaidBlock, Option<String>)>>,
    pub(crate) last_size: usize,
    pub(crate) scroll: Option<f32>,
    pub(crate) max: f32,
    pub(crate) top: f32,
    pub(crate) hits: Vec<(Rect, usize, usize)>,
    pub(crate) drag: bool,
    pub(crate) selection: Option<(usize, usize)>,
    pub(crate) all: String,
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
    pub(crate) fn options(&self, row: usize) -> Option<(&str, &[(String, String)])> {
        self.pending
            .iter()
            .find(|(_, p)| p.row == row)
            .map(|(id, p)| (id.as_str(), p.choices.as_slice()))
    }
    pub(crate) fn tool_links(&self, row: usize) -> (bool, bool) {
        self.tools
            .values()
            .find(|t| t.row == row)
            .map_or((false, false), |t| (t.location.is_some(), t.diff.is_some()))
    }
    pub(crate) fn is_tool(&self, row: usize) -> bool {
        self.tools.values().any(|t| t.row == row)
    }
    pub(crate) fn choose(&mut self, id: &str, index: usize) {
        if id.is_empty() {
            if let Some(tool) = self.tools.values_mut().find(|t| t.row == index) {
                tool.open = !tool.open;
                self.messages[index].1 = tool.body();
                self.transcript.blocks.truncate(index);
            }
            return;
        }
        let Some(p) = self.pending.remove(id) else {
            return;
        };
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
        self.buttons.clear();
    }
    fn cancel_permissions(&mut self) {
        while let Some(id) = self.pending.keys().next().cloned() {
            self.choose(&id, usize::MAX)
        }
    }
    pub(in crate::app) fn stop(&mut self) {
        self.cancel_permissions();
        if self.busy
            && !self.stopping
            && let Some(client) = &self.client
        {
            self.stopping = true;
            self.status = client.cancel().map_or_else(
                |e| e.to_string(),
                |()| winc_i18n::t!("workspace-agent-stopping").into(),
            );
        }
    }
    fn incoming(&mut self, line: &str) {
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
                let choices: Vec<_> = params
                    .get("options")
                    .and_then(Json::as_array)
                    .unwrap_or_default()
                    .iter()
                    .filter_map(|o| {
                        Some((
                            o.get("name")?.as_str()?.to_owned(),
                            o.get("optionId")?.compact(),
                        ))
                    })
                    .collect();
                let title = params
                    .get("toolCall")
                    .and_then(|v| v.get("title"))
                    .and_then(Json::as_str)
                    .unwrap_or("Permission");
                let row = self.messages.len();
                self.streaming = false;
                self.messages
                    .push((false, format!("**Permission** · {title}")));
                let cancel = self.stopping || !self.busy || choices.is_empty();
                self.pending.insert(id.clone(), Permission { row, choices });
                if cancel {
                    self.choose(&id, usize::MAX)
                }
            }
            Some("session/update") => {
                let Some(u) = params.get("update") else {
                    return;
                };
                self.controls.update(u);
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
                if !matches!(
                    u.get("sessionUpdate").and_then(Json::as_str),
                    Some("tool_call" | "tool_call_update")
                ) {
                    return;
                }
                let Some(id) = u.get("toolCallId").and_then(Json::as_str) else {
                    return;
                };
                self.streaming = false;
                let t = self.tools.entry(format!("tool-{id}")).or_insert_with(|| {
                    self.messages.push((false, String::new()));
                    Tool {
                        row: self.messages.len() - 1,
                        title: id.to_owned(),
                        status: "pending".into(),
                        ..Default::default()
                    }
                });
                if let Some(title) = u.get("title").and_then(Json::as_str) {
                    t.title = title.into()
                }
                if let Some(status) = u.get("status").and_then(Json::as_str) {
                    t.status = status.into()
                }
                if let Some(location) = u
                    .get("locations")
                    .and_then(Json::as_array)
                    .and_then(|v| v.first())
                    && let Some(path) = location.get("path").and_then(Json::as_str)
                {
                    t.location = Some((
                        path.into(),
                        location.get("line").and_then(Json::as_number).unwrap_or(1.) as usize,
                    ));
                }
                if let Some(diff) = u.get("content").and_then(Json::as_array).and_then(|v| {
                    v.iter()
                        .find(|x| x.get("type").and_then(Json::as_str) == Some("diff"))
                }) && let Some(path) = diff.get("path").and_then(Json::as_str)
                    && let Some(new) = diff.get("newText").and_then(Json::as_str)
                {
                    t.diff = Some((
                        path.into(),
                        diff.get("oldText")
                            .and_then(Json::as_str)
                            .unwrap_or_default()
                            .into(),
                        new.into(),
                    ));
                }
                if let Some(detail) = u
                    .get("content")
                    .or_else(|| u.get("rawOutput"))
                    .or_else(|| u.get("rawInput"))
                {
                    t.detail = format!("    {}", detail.compact());
                }
                self.messages[t.row].1 = t.body();
                self.transcript.blocks.truncate(t.row);
            }
            _ => {
                if let (Some(id), Some(client)) = (msg.get("id"), &self.client) {
                    let _ = client.reply(&id.compact(), Err("Unsupported request"));
                }
            }
        }
    }
    fn receive(&mut self, event: Event) {
        match event {
            Event::Incoming(line) => self.incoming(&line),
            Event::Metadata(data) => self.controls.metadata(&data),
            Event::Setting(id, result) => {
                if self.controls.pending.as_ref().is_some_and(|p| p.0 == id)
                    && let Some((_, key, value)) = self.controls.pending.take()
                {
                    match result {
                        Ok(data) => {
                            self.controls.confirm(key, value, &data);
                            self.status = winc_i18n::t!("workspace-agent-updated").into();
                        }
                        Err(error) => self.status = error,
                    }
                }
            }
            Event::Connected { session_id } => {
                if self.controls.readonly && self.resume.as_ref() != Some(&session_id) {
                    self.status = winc_i18n::t!("workspace-agent-restore-error").into();
                    self.client = None;
                    return;
                }
                self.controls.readonly = false;
                self.status = match self.resume.take() {
                    Some(old) if old == session_id => winc_i18n::t!("workspace-agent-restored"),
                    Some(_) => winc_i18n::t!("workspace-agent-fallback"),
                    None => winc_i18n::t!("workspace-agent-connected"),
                }
                .into();
                self.session = Some(session_id);
                self.failed = false;
            }
            Event::TextDelta { session_id, text }
                if self.busy && self.session.as_ref() == Some(&session_id) =>
            {
                if self.streaming
                    && let Some((false, last)) = self.messages.last_mut()
                {
                    last.push_str(&text)
                } else {
                    self.messages.push((false, text));
                    self.streaming = true;
                }
            }
            Event::TurnFinished {
                session_id,
                stop_reason,
            } if self.session.as_ref() == Some(&session_id) => {
                self.busy = false;
                self.cancel_permissions();
                self.streaming = false;
                self.thought = None;
                self.status = stop_reason;
                self.archive();
            }
            Event::Error { message, stderr } => {
                self.cancel_permissions();
                self.status = message;
                self.diagnostics = stderr;
                self.failed = true;
                self.busy = false;
            }
            Event::Disconnected { stderr } => {
                self.cancel_permissions();
                self.status = winc_i18n::t!("workspace-agent-disconnected").into();
                self.diagnostics = stderr;
                self.failed = true;
                self.resume = self.session.take();
                self.busy = false;
                self.session = None;
            }
            _ => {}
        }
    }
}
pub(crate) struct Chip {
    pub(crate) path: std::path::PathBuf,
    range: Option<std::ops::Range<usize>>,
}
impl Chip {
    pub(crate) fn label(&self) -> String {
        format!(
            "{}{} ×",
            self.path.file_name().unwrap_or_default().to_string_lossy(),
            if self.range.is_some() {
                " (selection)"
            } else {
                ""
            }
        )
    }
}
impl App {
    pub(in crate::app) fn agent_link(&mut self, id: &str, index: usize) {
        let t = self.conversation.tools.values().find(|t| t.row == index);
        if id == "diff" {
            if let Some((path, old, new)) = t.and_then(|t| t.diff.clone()) {
                self.agent_diff(&self.conversation.cwd.join(path), &old, &new);
            }
        } else if id == "location" {
            if let Some((path, line)) = t.and_then(|t| t.location.clone()) {
                self.agent_jump(&path, line)
            }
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
        self.show_compare(&title, DiffView::new(left, right));
    }
    fn agent_jump(&mut self, path: &str, line: usize) {
        let target = self.conversation.cwd.join(path);
        if target.is_file() {
            self.open_file_tab(&target, false, false, None, None);
            self.goto_line(&line.max(1).to_string());
        }
    }
    pub(in crate::app) fn agent_text_link(&mut self, at: usize) -> bool {
        let s = &self.conversation.transcript.all;
        let Some((byte, _)) = s.char_indices().nth(at.saturating_sub(1)) else {
            return false;
        };
        let delim = |c: char| c.is_whitespace() || "()[]{}\u{60},\"".contains(c);
        let begin = s[..byte]
            .rmatch_indices(delim)
            .next()
            .map_or(0, |(i, ch)| i + ch.len());
        let end = s[byte..].find(delim).map_or(s.len(), |i| byte + i);
        let Some((file, line)) = s[begin..end].trim_end_matches('.').rsplit_once(':') else {
            return false;
        };
        let Ok(line) = line.parse::<usize>() else {
            return false;
        };
        let path = file.to_owned();
        if !self.conversation.cwd.join(&path).is_file() {
            return false;
        }
        self.agent_jump(&path, line);
        true
    }
    pub(in crate::app) fn attach_agent_context(&mut self) {
        let Some(doc) = self.editor.active() else {
            return;
        };
        let Some(path) = doc.path.clone() else { return };
        let range = doc.selection.from()..doc.selection.to();
        self.conversation.chips.push(Chip {
            path,
            range: (!range.is_empty()).then_some(range),
        });
        if !self.focus_agent_context_tab() {
            self.show_agent()
        }
        self.request_redraw();
    }
    fn agent_text(&self, path: &std::path::Path) -> Result<String, String> {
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
            if chip.path.is_dir() {
                blocks.push(format!("Folder: {}", chip.path.display()));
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
            let mut output = String::new();
            if kind == "@terminal" {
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
        c.stop();
        if fresh {
            let profile = c.controls.profile.clone();
            let changes = std::mem::take(&mut c.changes);
            *c = Conversation::default();
            c.controls.profile = profile;
            c.changes = changes;
        } else {
            c.client = None;
            c.started = false;
            c.failed = false;
            c.expanded = false;
            c.busy = false;
            c.streaming = false;
            c.thought = None;
            c.controls.pending = None;
            c.controls.settings.clear();
            c.controls.commands.clear();
            c.controls.plan.clear();
            c.controls.legacy.clear();
            c.controls.menu.clear();
            c.tools.clear();
            c.buttons.clear();
            c.resume = c.session.take().or(c.resume.take());
        }
        self.start_agent(false);
        self.request_redraw();
    }
    fn sync_agent_workspace(&mut self) {
        let root = self.editor.root();
        if self.conversation.started && self.conversation.workspace.as_deref() != root {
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
        let mut command = config.agent_command(project.as_ref(), false);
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
            command = config.agent_command(project.as_ref(), true);
        }
        c.approval = None;
        let Ok(command) = command else {
            c.status = winc_i18n::t!("workspace-agent-configure").into();
            c.failed = true;
            c.diagnostics=r#"{"agent":{"defaultProfile":"local","profiles":{"local":{"command":"your-acp-agent","args":[],"env":{}}}}}"#.into();
            c.expanded = true;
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
        if let Some(client) = &self.conversation.client {
            for event in client.drain() {
                let mut handled = false;
                if let Event::Incoming(line) = &event {
                    handled = self.read_agent_file(line) || self.agent_write_request(line);
                }
                if self.conversation.controls.follow
                    && let Event::Incoming(line) = &event
                    && let Some(data) = Json::parse(line)
                    && let Some(params) = data.get("params")
                    && let Some(loc) = params
                        .get("update")
                        .and_then(|u| u.get("locations"))
                        .and_then(Json::as_array)
                        .and_then(|a| a.first())
                        .or(Some(params))
                    && let Some(path) = loc.get("path").and_then(Json::as_str)
                {
                    self.agent_jump(
                        path,
                        loc.get("line").and_then(Json::as_number).unwrap_or(1.) as usize,
                    );
                }
                if handled {
                    continue;
                }
                self.conversation.receive(event);
                if self.conversation.client.is_none() {
                    break;
                }
            }
        }
        self.refresh_agent_menu();
        self.request_redraw();
    }
    pub(in crate::app) fn agent_submit(&mut self) {
        self.sync_agent_workspace();
        if self.conversation.busy {
            self.conversation.stop();
            return;
        }
        match self.conversation.input.text().trim() {
            "/new" => {
                self.restart_agent(true);
                return;
            }
            "/clear" if !self.conversation.busy => {
                let c = &mut self.conversation;
                c.archive();
                c.archived_prefix.append(&mut c.messages);
                c.tools.clear();
                c.buttons.clear();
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
        let blocks = match self.agent_context() {
            Ok(v) => v,
            Err(e) => {
                self.conversation.status = e;
                return;
            }
        };
        let c = &mut self.conversation;
        let Some(client) = &c.client else { return };
        if c.busy {
            c.stop();
            return;
        }
        if c.failed {
            return;
        }
        let text = c.input.text();
        if c.session.is_none() || text.trim().is_empty() {
            return;
        }
        match client.prompt_blocks(blocks) {
            Ok(_) => {
                c.messages.push((true, text.to_owned()));
                c.chips.clear();
                c.extra.clear();
                c.controls.menu.clear();
                c.input = TextField::multiline();
                c.busy = true;
                c.streaming = false;
                c.stopping = false;
                c.status = winc_i18n::t!("workspace-agent-generating").into();
            }
            Err(e) => c.status = e.to_string(),
        }
    }
    pub(crate) fn agent_bars(&self) -> Vec<(String, Choice)> {
        let c = &self.conversation;
        let mut bars = Vec::new();
        if !c.changes.is_empty() {
            bars.push((
                winc_i18n::t!("workspace-agent-review", count = c.changes.len()),
                Choice::Review,
            ))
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
    pub(crate) fn agent_selectors(&self, input: Rect) -> [Rect; 3] {
        let x = input.x + 5.;
        let width = (input.w - 10.).max(0.);
        let bounds = [0., 0.40, 0.66, 1.];
        std::array::from_fn(|i| {
            Rect::new(
                x + width * bounds[i],
                input.y + input.h + 1.,
                width * (bounds[i + 1] - bounds[i]),
                46.,
            )
        })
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
        let area = if editor {
            self.layout.editor
        } else {
            self.sidebar_view_rect(crate::layout::SidebarView::Agent)
        };
        let bottom = area.y + area.h;
        let input =
            Rect::new(area.x + 8., bottom - 158., (area.w - 16.).max(0.), 60.).intersect(area);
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
                - self.conversation.bar_height())
            .max(0.),
        );
        (log, input, button)
    }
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
}

#[test]
fn agent_updates_replace_commands_and_merge_tool_progress() {
    let mut c = Conversation::default();
    for update in [
        r#"{"sessionUpdate":"available_commands_update","availableCommands":[{"name":"old"}]}"#,
        r#"{"sessionUpdate":"available_commands_update","availableCommands":[{"name":"new"}]}"#,
        r#"{"sessionUpdate":"agent_thought_chunk","content":{"text":"progress"}}"#,
        r#"{"sessionUpdate":"tool_call","toolCallId":"thought-0","title":"build"}"#,
        r#"{"sessionUpdate":"tool_call_update","toolCallId":"thought-0","status":"failed"}"#,
        r#"{"sessionUpdate":"plan","entries":[{"status":"completed","content":"build"}]}"#,
    ] {
        c.incoming(&format!(
            r#"{{"method":"session/update","params":{{"update":{update}}}}}"#
        ));
    }
    assert_eq!(c.controls.commands, ["/new"]);
    assert_eq!(c.controls.plan.len(), 1);
    assert_eq!(c.messages.len(), 2);
    assert!(c.messages[1].1.contains("failed"));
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
