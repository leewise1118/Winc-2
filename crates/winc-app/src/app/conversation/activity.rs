use super::*;
use std::path::PathBuf;
use winc_i18n::t;

pub(super) struct Patch {
    pub path: String,
    pub before: String,
    pub after: String,
    pub added: usize,
    pub removed: usize,
    preview: String,
}
impl Patch {
    pub(super) fn new(path: String, before: String, after: String) -> Self {
        let mut added = 0;
        let mut removed = 0;
        let mut preview = String::new();
        let left = winc_core::diff::lines(&before);
        let right = winc_core::diff::lines(&after);
        for h in winc_core::diff::line_hunks(&before, &after) {
            added += h.new.len();
            removed += h.old.len();
            for (prefix, lines) in [("-", &left[h.old]), ("+", &right[h.new])] {
                for line in lines {
                    if preview.len() > 32_768 {
                        break;
                    }
                    preview.push_str(&format!(
                        "{prefix} {}\n",
                        line.trim_end_matches(['\r', '\n'])
                    ));
                }
            }
        }
        Self {
            path,
            before,
            after,
            added,
            removed,
            preview,
        }
    }
}
#[derive(Default)]
pub(super) struct Tool {
    pub row: usize,
    pub reasoning: bool,
    pub recorded: bool,
    pub started: Option<std::time::Instant>,
    pub updated: Option<std::time::Instant>,
    pub title: String,
    pub status: String,
    pub detail: String,
    pub open: bool,
    pub toggled: bool,
    pub locations: Vec<(String, usize)>,
    pub diffs: Vec<Patch>,
    pub kind: String,
    pub terminal: String,
    pub output: String,
    pub exit: Option<i64>,
    pub native_write: bool,
}
fn field<'a>(v: &'a Json, key: &str) -> Option<&'a str> {
    v.get(key)?.as_str()
}
fn code(body: &mut String, text: &str, limit: usize) {
    for line in text.lines().take(limit) {
        body.push_str("    ");
        body.push_str(line);
        body.push('\n')
    }
    body.push('\n');
}
impl Tool {
    pub(super) fn label(&self) -> &str {
        match self.kind.as_str() {
            "observed" => t!("workspace-agent-observed"),
            "read" => t!("workspace-agent-read"),
            "edit" => t!("workspace-agent-edit"),
            "add" | "create" => t!("workspace-agent-create"),
            "delete" => t!("workspace-agent-delete"),
            "search" => t!("workspace-agent-search"),
            "execute" | "terminal" => t!("workspace-agent-run"),
            "agent" | "subagent" | "task" => t!("workspace-agent-subagent"),
            _ => t!("workspace-agent-details"),
        }
    }
    pub(super) fn body(&self) -> String {
        self.render_body(self.open)
    }
    pub(super) fn render_body(&self, expanded: bool) -> String {
        let marker = if self.open { "▾" } else { "▸" };
        let mut title = self
            .title
            .lines()
            .next()
            .unwrap_or_default()
            .chars()
            .take(70)
            .collect::<String>();
        if !self.diffs.is_empty() {
            title = format!(
                "{} +{} −{}",
                self.diffs[0].path,
                self.diffs.iter().map(|d| d.added).sum::<usize>(),
                self.diffs.iter().map(|d| d.removed).sum::<usize>()
            )
        }
        let title = title.replace(['*', '[', ']', '\x60'], " ");
        let status = match self.status.as_str() {
            "completed" | "idle" => t!("workspace-agent-done"),
            "pending" => t!("workspace-agent-pending"),
            "running" | "in_progress" => t!("workspace-agent-running"),
            "failed" => t!("workspace-agent-failed"),
            "requires_action" => t!("workspace-agent-child-wait"),
            s => s,
        };
        let mut body = format!("{marker} **{title}**");
        if !status.is_empty() {
            body.push_str(" · ");
            body.push_str(status)
        }
        if let Some(exit) = self.exit {
            body.push_str(&format!(" · {} {exit}", t!("workspace-agent-exit")))
        }
        body.push_str("\n\n");
        if expanded {
            if (self.kind == "execute" || !self.terminal.is_empty())
                && (self.title.chars().count() > 70 || self.title.contains('\n'))
            {
                code(&mut body, &self.title, 50)
            }
            if !self.detail.is_empty() {
                code(&mut body, &self.detail, 200)
            }
            if !self.output.is_empty() {
                let start = self
                    .output
                    .match_indices('\n')
                    .rev()
                    .nth(500)
                    .map_or(0, |(i, _)| i + 1);
                code(&mut body, &self.output[start..], 501)
            } else if !self.terminal.is_empty()
                && self.detail.is_empty()
                && self.status == "completed"
            {
                body.push_str(t!("workspace-agent-no-output"))
            }
            for patch in &self.diffs {
                if self.diffs.len() > 1 {
                    body.push_str(&format!(
                        "\n\n{} +{} −{}\n\n",
                        patch.path, patch.added, patch.removed
                    ))
                }
                code(
                    &mut body,
                    &patch.preview,
                    if self.toggled { 500 } else { 12 },
                );
                if !self.toggled && patch.preview.lines().count() > 12 {
                    body.push_str(t!("workspace-agent-more"));
                    body.push_str("\n\n")
                }
            }
        }
        body
    }
    pub(super) fn update(&mut self, u: &Json) {
        if let Some(title) = field(u, "title") {
            self.title = title.into()
        }
        if let Some(status) = field(u, "status") {
            self.status = status.into()
        }
        if let Some(kind) = field(u, "kind") {
            self.kind = kind.into()
        }
        if let Some(input) = u.get("rawInput")
            && (input.get("agentThreadId").is_some()
                || input.get("receiverThreadIds").is_some()
                || input.get("agentsStates").is_some())
        {
            self.kind = "subagent".into();
            if let Some(Json::Object(states)) = input.get("agentsStates") {
                self.detail = states
                    .iter()
                    .map(|(id, v)| format!("{} · {}", id, field(v, "status").unwrap_or("?")))
                    .collect::<Vec<_>>()
                    .join("\n");
            }
        }
        if let Some(exit) = u
            .get("rawOutput")
            .and_then(|o| o.get("exit_code"))
            .and_then(Json::as_number)
        {
            self.exit = Some(exit as i64)
        }
        if let Some(locs) = u
            .get("locations")
            .and_then(Json::as_array)
            .filter(|a| !a.is_empty())
        {
            self.locations = locs
                .iter()
                .filter_map(|l| {
                    Some((
                        field(l, "path")?.into(),
                        l.get("line").and_then(Json::as_number).unwrap_or(1.) as usize,
                    ))
                })
                .collect();
        }
        let mut diffs = Vec::new();
        let mut texts = Vec::new();
        for item in u
            .get("content")
            .and_then(Json::as_array)
            .unwrap_or_default()
        {
            match field(item, "type") {
                Some("diff") => {
                    if let (Some(path), Some(new)) = (field(item, "path"), field(item, "newText")) {
                        if let Some(kind) = item
                            .get("_meta")
                            .and_then(|v| field(v, "kind"))
                            .filter(|k| matches!(*k, "add" | "delete"))
                        {
                            self.kind = kind.into()
                        }
                        if !self.locations.iter().any(|l| l.0 == path) {
                            self.locations.push((path.into(), 1))
                        }
                        diffs.push(Patch::new(
                            path.into(),
                            field(item, "oldText").unwrap_or_default().into(),
                            new.into(),
                        ))
                    }
                }
                Some("terminal") => {
                    self.terminal = field(item, "terminalId").unwrap_or_default().into()
                }
                Some("content") => {
                    if let Some(text) = item.get("content").and_then(|c| field(c, "text")) {
                        texts.push(text)
                    }
                }
                _ => {}
            }
        }
        if !diffs.is_empty() {
            self.diffs = diffs;
            if !self.toggled {
                self.open = true
            }
        }
        if !texts.is_empty() {
            self.detail = texts.join("\n")
        } else if let Some(out) = u.get("rawOutput")
            && let Some(text) = out
                .as_str()
                .or_else(|| field(out, "output"))
                .or_else(|| field(out, "stdout"))
        {
            self.detail = text.into()
        }
        if let Some(meta) = u.get("_meta") {
            if let Some(id) = meta
                .get("terminal_info")
                .and_then(|v| field(v, "terminal_id"))
            {
                self.terminal = id.into()
            }
            if let Some(data) = meta
                .get("terminal_output")
                .or_else(|| meta.get("terminal_output_delta"))
                .and_then(|v| field(v, "data"))
            {
                self.output.push_str(data);
                if self.output.len() > 65536 {
                    let mut at = self.output.len() - 65536;
                    while !self.output.is_char_boundary(at) {
                        at += 1
                    }
                    self.output.drain(..at);
                }
            }
            if let Some(exit) = meta
                .get("terminal_exit")
                .and_then(|v| v.get("exit_code"))
                .and_then(Json::as_number)
            {
                self.exit = Some(exit as i64)
            }
        }
        if !self.toggled {
            if self.status == "failed" || self.exit.is_some_and(|e| e != 0) {
                self.open = true;
            } else if self.diffs.is_empty()
                && (self.kind == "execute" || !self.terminal.is_empty())
                && (self.status == "completed" || self.exit == Some(0))
            {
                self.open = false;
            } else if !self.output.is_empty() {
                self.open = true;
            }
        }
    }
}
impl Conversation {
    pub(crate) fn has_patch(&self, row: usize) -> bool {
        self.tools
            .values()
            .any(|t| t.row == row && !t.diffs.is_empty())
    }
    pub(super) fn activity(&mut self, u: &Json) {
        match field(u, "sessionUpdate") {
            Some("subagent_spawned" | "subagent_update") => {
                let Some(id) = field(u, "subagentSessionId").or_else(|| field(u, "sessionId"))
                else {
                    return;
                };
                let t = self.tools.entry(format!("child-{id}")).or_insert_with(|| {
                    self.streaming = false;
                    self.messages.push((false, String::new()));
                    Tool {
                        row: self.messages.len() - 1,
                        title: id.to_owned(),
                        kind: "subagent".into(),
                        status: "running".into(),
                        ..Default::default()
                    }
                });
                if let Some(name) = field(u, "title").or_else(|| field(u, "name")) {
                    t.title = name.to_owned()
                }
                if let Some(body) = field(u, "description").or_else(|| field(u, "task")) {
                    t.detail = body.to_owned()
                }
                if let Some(state) = u
                    .get("state")
                    .and_then(|s| field(s, "state").or_else(|| s.as_str()))
                {
                    t.status = state.into()
                }
                self.messages[t.row].1 = t.body();
                self.transcript.blocks.truncate(t.row);
                return;
            }
            Some("usage_update") => {
                if let (Some(used), Some(size)) = (
                    u.get("used").and_then(Json::as_number),
                    u.get("size").and_then(Json::as_number),
                ) && size > 0.
                {
                    self.usage = Some((used as u64, size as u64))
                }
                return;
            }
            Some("tool_call" | "tool_call_update") => {}
            _ => return,
        }
        let Some(id) = field(u, "toolCallId") else {
            return;
        };
        let terminal = u.get("_meta").and_then(|m| {
            ["terminal_output", "terminal_output_delta", "terminal_exit"]
                .iter()
                .find_map(|k| field(m.get(k)?, "terminal_id"))
        });
        let key = terminal
            .and_then(|id| {
                self.tools
                    .iter()
                    .find(|(_, t)| !id.is_empty() && t.terminal == id)
                    .map(|(k, _)| k.clone())
            })
            .unwrap_or_else(|| format!("tool-{id}"));
        let t = self.tools.entry(key).or_insert_with(|| {
            self.streaming = false;
            self.messages.push((false, String::new()));
            Tool {
                row: self.messages.len() - 1,
                title: id.to_owned(),
                status: "pending".into(),
                ..Default::default()
            }
        });
        let now = std::time::Instant::now();
        t.started.get_or_insert(now);
        t.updated = Some(now);
        t.update(u);
        if t.status == "completed" && !t.diffs.is_empty() {
            for patch in &t.diffs {
                let path = self.cwd.join(&patch.path);
                if !self.changes.contains_key(&path)
                    && let Some(current) = snapshot(&self.cwd, &path)
                    && !patch.after.is_empty()
                    && let Some(offset) = current.find(&patch.after)
                {
                    let line = current[..offset].bytes().filter(|b| *b == b'\n').count()
                        + 1
                        + winc_core::diff::line_hunks(&patch.before, &patch.after)
                            .first()
                            .map_or(0, |h| h.new.start);
                    if let Some(loc) = t.locations.iter_mut().find(|loc| loc.0 == patch.path) {
                        loc.1 = line
                    }
                    if self.observed.len() < 12 || self.observed.contains_key(&path) {
                        self.observed.insert(path, current);
                    }
                }
            }
        }
        if let Some(loc) = t.locations.last()
            && t.status != "failed"
        {
            self.destination = Some(loc.clone())
        }
        self.messages[t.row].1 = t.body();
        self.transcript.blocks.truncate(t.row);
        let check = t.status == "completed" && (t.kind == "execute" || !t.terminal.is_empty());
        let summary = match t.status.as_str() {
            "completed" => "工具调用完成",
            "failed" => "工具调用失败",
            _ => "正在调用工具",
        };
        let row = t.row;
        self.mobile_summary(row, winc_protocol::Role::Tool, summary);
        if check {
            self.check_observed();
        }
    }
    fn check_observed(&mut self) {
        // A shell can change files without fs/write_text_file. Keep these comparisons
        // read-only: another editor might also have touched them during the command.
        let mut diffs = vec![];
        let mut locations = vec![];
        for (path, old) in &mut self.observed {
            let Some(new) = snapshot(&self.cwd, path) else {
                continue;
            };
            if *old == new {
                continue;
            }
            let name = path
                .strip_prefix(&self.cwd)
                .unwrap_or(path)
                .to_string_lossy()
                .into_owned();
            let line = winc_core::diff::line_hunks(old, &new)
                .first()
                .map_or(1, |h| h.new.start + 1);
            locations.push((name.clone(), line));
            diffs.push(Patch::new(name, std::mem::replace(old, new.clone()), new));
        }
        if diffs.is_empty() {
            return;
        }
        self.destination = locations.last().cloned();
        self.streaming = false;
        let row = self.messages.len();
        let tool = Tool {
            row,
            kind: "observed".into(),
            open: true,
            locations,
            diffs,
            ..Default::default()
        };
        self.messages.push((false, tool.body()));
        self.tools.insert(format!("observed-{row}"), tool);
    }
    pub(super) fn previews(&self) -> impl Iterator<Item = (usize, usize, &Patch)> {
        self.tools
            .values()
            .filter(|t| t.row >= self.turn_start && !t.native_write && t.status != "failed")
            .flat_map(|t| t.diffs.iter().enumerate().map(move |(i, d)| (t.row, i, d)))
    }
    pub(super) fn near_limit(&self) -> bool {
        self.usage
            .is_some_and(|(used, size)| used.saturating_mul(5) >= size.saturating_mul(4))
    }
    pub(crate) fn usage_label(&self) -> String {
        self.usage.map_or_else(String::new, |(used, size)| {
            format!(
                "{}{}% · ",
                if used.saturating_mul(5) >= size.saturating_mul(4) {
                    "⚠ "
                } else {
                    ""
                },
                used.saturating_mul(100) / size.max(1)
            )
        })
    }
}
impl App {
    pub(super) fn preview_patch(&mut self, row: usize, index: usize) {
        if let Some(d) = self
            .conversation
            .tools
            .values()
            .find(|t| t.row == row)
            .and_then(|t| t.diffs.get(index))
        {
            use winc_editor::diff_view::{DiffSide, DiffView};
            let language = winc_syntax::detect(&d.path);
            let title = format!(
                "{} · {} #{}",
                t!("workspace-agent-preview-only"),
                d.path,
                index + 1
            );
            let left = DiffSide::new("−", &d.before, None, language);
            let right = DiffSide::new("+", &d.after, None, language);
            let mut view = DiffView::new(left, right);
            view.review_origin = Some((self.conversation.row_id(), self.conversation.cwd.join(&d.path), true));
            self.show_compare(&title, view);
        }
    }
    pub(super) fn tool_actions(&mut self, row: usize, diff: bool) {
        let Some(t) = self.conversation.tools.values().find(|t| t.row == row) else {
            return;
        };
        let items: Vec<_> = if diff {
            t.diffs
                .iter()
                .enumerate()
                .map(|(i, d)| {
                    (
                        format!("{} #{} +{} −{}", d.path, i + 1, d.added, d.removed),
                        Choice::Preview(row, i),
                    )
                })
                .collect()
        } else {
            t.locations
                .iter()
                .map(|(p, l)| (format!("{p}:{l}"), Choice::Jump(PathBuf::from(p), *l)))
                .collect()
        };
        if items.len() == 1 {
            self.agent_choice(items.into_iter().next().unwrap().1)
        } else if !items.is_empty() {
            self.conversation.controls.menu = items;
            let (x, y) = self.pointer.mouse;
            self.show_agent_menu(Rect::new(x, y, 1., 1.))
        }
    }
}

fn snapshot(root: &std::path::Path, path: &std::path::Path) -> Option<String> {
    use std::io::Read;
    let safe = super::review::checked_path(root, path).ok()?;
    let file = std::fs::File::open(safe).ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut text = String::new();
    file.take(131073).read_to_string(&mut text).ok()?;
    (text.len() <= 131072 && !text.contains('\0')).then_some(text)
}

#[test]
fn agent_activity_keeps_hunks_outputs_and_locations() {
    let mut c = Conversation::default();
    for update in [
        r#"{"sessionUpdate":"tool_call","toolCallId":"exec","kind":"execute","title":"cargo test","content":[{"type":"terminal","terminalId":"tty"}]}"#,
        r#"{"sessionUpdate":"tool_call_update","toolCallId":"other","_meta":{"terminal_output":{"terminal_id":"tty","data":"result ok"}}}"#,
        r#"{"sessionUpdate":"tool_call_update","toolCallId":"exec","status":"completed","_meta":{"terminal_exit":{"terminal_id":"tty","exit_code":0}}}"#,
        r#"{"sessionUpdate":"tool_call","toolCallId":"edit","kind":"edit","content":[{"type":"diff","path":"a.md","oldText":"one","newText":"two"},{"type":"diff","path":"a.md","oldText":"x","newText":"y"},{"type":"diff","path":"b.md","oldText":null,"newText":"three"}]}"#,
        r#"{"sessionUpdate":"tool_call_update","toolCallId":"edit","status":"completed"}"#,
        r#"{"sessionUpdate":"usage_update","used":99,"size":100}"#,
    ] {
        c.activity(&Json::parse(update).unwrap())
    }
    assert_eq!(c.messages.len(), 2);
    assert!(!c.messages[0].1.contains("result ok"));
    c.choose("", 0);
    assert!(c.messages[0].1.contains("result ok"));
    assert!(!c.messages[0].1.contains("terminalId"));
    assert_eq!(c.tools["tool-exec"].exit, Some(0));
    assert_eq!(c.previews().count(), 3);
    assert!(c.messages[1].1.contains("+ three"));
    assert_eq!(c.destination, Some(("b.md".into(), 1)));
    assert!(c.review_title().contains("+3"));
    assert!(c.usage_label().contains("99%"));
}

#[test]
fn agent_subagent_status_merges_and_stays_separate_from_command() {
    let mut c = Conversation::default();
    for event in [
        r#"{"sessionUpdate":"subagent_spawned","subagentSessionId":"w","name":"worker","task":"check files"}"#,
        r#"{"sessionUpdate":"subagent_update","sessionId":"w","state":{"state":"idle"}}"#,
        r#"{"sessionUpdate":"tool_call","toolCallId":"w","title":"spawnAgent","kind":"other","rawInput":{"receiverThreadIds":["w"],"agentsStates":{"w":{"status":"completed"}}}}"#,
    ] {
        c.activity(&Json::parse(event).unwrap())
    }
    assert_eq!(c.messages.len(), 2);
    assert_eq!(c.tools["child-w"].status, "idle");
    assert_eq!(c.tools["tool-w"].kind, "subagent");
    assert!(c.tools["tool-w"].detail.contains("completed"));
}
