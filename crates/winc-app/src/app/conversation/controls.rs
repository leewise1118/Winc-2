use super::config::{Key, Setting};
use super::*;
use crate::app::input::context_menu::{MenuCommand, MenuEntry, MenuTarget, menu_below};
use std::path::PathBuf;
#[derive(Clone)]
pub(crate) enum Choice {
    Detail(Detail),
    Profile(String),
    Options(Key),
    Setting(Key, String),
    FullAccess,
    Command(String),
    File(PathBuf),
    Reference(String),
    Snapshot(String, String),
    ReferencedSession(String, String, Vec<winc_knowledge::Id>),
    KnowledgeSession(usize, crate::app::workspace::switcher::SessionAction),
    Comments,
    Comment(usize),
    EditComment(usize),
    DeleteComment(usize),
    GitDiff,
    Symbol(Chip),
    Preview(usize, usize),
    Jump(PathBuf, usize),
    Follow,
    Sessions,
    OpenSession(usize),
    CopyText(String),
    PasteInput,
    Switch(usize),
    Archive,
    Archived,
    New,
    Worktree(PathBuf),
    GitAction(winc_keymap::Action),
    Queue,
    Continue,
    Steer(usize),
    Queued(usize, bool),
    Stop,
    Bottom,
    Latest,
    Export(usize),
    FollowBackground(usize, bool),
    StopBackground(usize),
    ShowArchived,
    Compact,
    Usage(usize),
    History,
    Resume,
    Record(Json),
    Plan,
    Review,
    Change(PathBuf, Option<usize>, Option<bool>),
}
#[derive(Default)]
pub(crate) struct Controls {
    pub(crate) menu: Vec<(String, Choice)>,
    pub(crate) page: usize,
    pub(crate) selected_command: Option<usize>,
    // 菜单显示期间可能收到新的 ACP 配置；编号只解释为弹出时的选项。
    pub(in crate::app) popup: Vec<(String, Choice)>,
    anchor: Option<Rect>,
    pub(super) refresh_menu: bool,
    pub(crate) profile: Option<String>,
    pub(crate) profiles: Vec<String>,
    pub(crate) commands: Vec<String>,
    pub(crate) settings: Vec<Setting>,
    pub(super) legacy: Vec<Setting>,
    pub(crate) pending: Option<(u64, Key, String)>,
    pub(super) restore: std::collections::VecDeque<(usize, String)>,
    pub(crate) full_access: bool,
    pub(crate) follow: bool,
    pub(crate) plan: Vec<String>,
    pub(crate) plan_open: bool,
    pub(crate) readonly: bool,
    pub(crate) query: String,
}
impl Controls {
    pub(super) fn update(&mut self, u: &Json) {
        match u.get("sessionUpdate").and_then(Json::as_str) {
            Some("available_commands_update") => {
                self.query.clear();
                self.commands = u
                    .get("availableCommands")
                    .and_then(Json::as_array)
                    .unwrap_or_default()
                    .iter()
                    .filter_map(|v| {
                        let name = v.get("name")?.as_str()?.trim_start_matches('/');
                        if name.is_empty() || name.contains(char::is_whitespace) {
                            return None;
                        }
                        Some(if name.starts_with('$') { name.to_owned() } else { format!("/{name}") })
                    })
                    .collect()
            }
            Some("config_option_update") => self.config_update(u),
            Some("current_mode_update") => {
                if let Some(id) = u.get("currentModeId").and_then(Json::as_str) {
                    self.mode_update(id)
                }
            }
            Some("plan") => {
                self.plan = u
                    .get("entries")
                    .and_then(Json::as_array)
                    .unwrap_or_default()
                    .iter()
                    .filter_map(|v| {
                        Some(format!(
                            "{} · {}",
                            v.get("status")?.as_str()?,
                            v.get("content")?.as_str()?
                        ))
                    })
                    .collect()
            }
            _ => {}
        }
    }
    pub(crate) fn profile_menu(&mut self) {
        self.page = 0;
        self.menu.clear();
        self.menu.extend(
            self.profiles
                .iter()
                .map(|name| (name.clone(), Choice::Profile(name.clone()))),
        );
    }
    pub(super) fn extra_options(&self, items: &mut Vec<(String, Choice)>) {
        for setting in &self.settings {
            if setting
                .slot()
                .and_then(|slot| self.primary(slot))
                .is_none_or(|s| s.key != setting.key)
            {
                items.push((
                    format!("{}  \u{b7}  {}", setting.name, setting.label()),
                    Choice::Options(setting.key.clone()),
                ));
            }
        }
    }
}

impl App {
    pub(in crate::app) fn agent_context_menu(
        &mut self,
        hit: crate::app::workspace::AgentHit,
        x: f32,
        y: f32,
    ) {
        use crate::app::workspace::AgentHit;
        use winc_i18n::t;
        let editor = self.agent_in_editor();
        self.set_focus(if editor { Focus::Editor } else { Focus::Agent });
        let mut items = Vec::new();
        let list = self
            .session_panel(editor)
            .is_some_and(|(r, _)| r.contains(x, y));
        if list {
            if let AgentHit::SessionRow(i) = hit {
                let (_, title) = self.session_label(i);
                if i != 0 || self.agent_sidebar.archived {
                    items.push((t!("workspace-agent-open").into(), Choice::OpenSession(i)));
                }
                self.session_actions(i, title, &mut items);
            } else {
                self.session_menu();
                items = std::mem::take(&mut self.conversation.controls.menu);
            }
        } else if hit == AgentHit::Input {
            self.conversation.transcript.selection = None;
            let text = self.conversation.input.selected_text();
            if !text.is_empty() {
                items.push((
                    t!("workspace-agent-copy").into(),
                    Choice::CopyText(text.to_owned()),
                ));
            }
            items.push((t!("cmd-paste").into(), Choice::PasteInput));
        } else if self.agent_parts(editor).0.contains(x, y) {
            let t = &self.conversation.transcript;
            if let Some(text) = t.selected() {
                items.push((t!("workspace-agent-copy").into(), Choice::CopyText(text)));
            } else if let Some(at) = t.at(x, y) {
                let i = t.ends.partition_point(|end| end.chars <= at);
                if let Some((_, text)) = self.conversation.messages.get(i) {
                    items.push((
                        t!("workspace-agent-copy").into(),
                        Choice::CopyText(text.clone()),
                    ));
                }
            }
        }
        if !items.is_empty() {
            let controls = &mut self.conversation.controls;
            controls.menu.clear();
            controls.popup = items;
            controls.anchor = Some(Rect::new(x, y, 1., 1.));
            self.open_context_menu(MenuTarget::AgentPanel, (x, y));
        }
    }

    pub(in crate::app) fn show_agent_menu(&mut self, anchor: Rect) {
        let controls = &mut self.conversation.controls;
        if controls.menu.is_empty() {
            return;
        }
        controls.popup = std::mem::take(&mut controls.menu);
        controls.anchor = Some(anchor);
        self.open_context_menu(MenuTarget::AgentPanel, menu_below(anchor));
        self.align_popup(anchor.x + 10., Some((anchor.y, anchor.y + anchor.h)));
    }
    pub(super) fn refresh_agent_menu(&mut self) {
        let controls = &mut self.conversation.controls;
        if !std::mem::take(&mut controls.refresh_menu)
            || !self
                .overlays
                .context_menu
                .as_ref()
                .is_some_and(|m| m.target == MenuTarget::AgentPanel && m.popup.is_some())
        {
            return;
        }
        match controls.popup.first().map(|(_, item)| item) {
            Some(Choice::Setting(key, _)) => controls.open_options(&key.clone()),
            Some(Choice::Profile(_)) => controls.profile_menu(),
            _ => return,
        }
        controls.popup = std::mem::take(&mut controls.menu);
        if controls.popup.is_empty() {
            self.dismiss_popup();
            return;
        }
        let entries = self.agent_menu_entries();
        let rows = self.popup_rows(&entries, winc_keymap::Context::Other, &mut 0);
        if let Some(open) = self.overlays.context_menu.as_mut()
            && let Some(popup) = open.popup.as_mut()
        {
            open.entries = entries;
            popup.replace_rows(rows);
        }
    }
    pub(in crate::app) fn agent_menu_entries(&self) -> Vec<MenuEntry> {
        let mut entries = vec![];
        let mut group = None;
        for (i, (_, choice)) in self.conversation.controls.popup.iter().enumerate() {
            let next = match choice {
                Choice::Detail(_) => 6,
                Choice::Profile(_) | Choice::GitAction(_) | Choice::Worktree(_) => 1,
                Choice::CopyText(_) | Choice::Export(_) | Choice::KnowledgeSession(..) => 3,
                Choice::Usage(_)
                | Choice::Compact
                | Choice::Follow
                | Choice::FollowBackground(..) => 4,
                Choice::Stop | Choice::StopBackground(_) | Choice::Archive => 5,
                Choice::Options(_) => 2,
                _ => 0,
            };
            if group.is_some_and(|g| g != next) {
                entries.push(MenuEntry::Separator)
            }
            group = Some(next);
            entries.push(MenuEntry::Item(MenuCommand::AgentChoice(i), true));
        }
        entries
    }
    pub(in crate::app) fn run_agent_menu(&mut self, index: usize) {
        let controls = &mut self.conversation.controls;
        let Some((_, choice)) = std::mem::take(&mut controls.popup).into_iter().nth(index) else {
            return;
        };
        let anchor = controls.anchor.take();
        let submenu = matches!(
            choice,
            Choice::Comment(_) | Choice::History | Choice::Archived | Choice::Options(_)
        );
        self.agent_choice(choice);
        if submenu && let Some(rect) = anchor {
            self.show_agent_menu(rect)
        }
    }

    pub(in crate::app) fn agent_choice(&mut self, item: Choice) {
        let c = &mut self.conversation;
        c.controls.menu.clear();
        c.controls.page = 0;
        match item {
            Choice::Detail(mode) => {
                self.agent_sidebar.detail = mode;
                for c in std::iter::once(&mut self.conversation).chain(&mut self.agent_sessions) {
                    c.open_groups.clear();
                    for tool in c.tools.values_mut().filter(|t| !t.reasoning) {
                        tool.toggled = false;
                    }
                    c.transcript.blocks.clear();
                    c.transcript.selection = None;
                }
                self.save_agent_panel();
                self.request_redraw();
            }
            Choice::Sessions => self.show_sessions(false),
            Choice::CopyText(text) => self.set_clipboard(text, false),
            Choice::PasteInput => self.paste(),
            Choice::OpenSession(i) => {
                if i < self.session_count() {
                    let overlay = self
                        .session_panel(self.agent_in_editor())
                        .is_some_and(|(_, overlay)| overlay);
                    self.select_session_row(i, overlay);
                }
            }
            Choice::New => self.new_parallel(),
            Choice::Switch(i) => self.switch_session(i),
            Choice::Archive => self.archive_session(),
            Choice::Archived => c.history_filter("", true),
            Choice::Worktree(path) => {
                if self.git.worktrees.iter().any(|w| w.path == path) {
                    self.open_in_new_window(&path)
                }
            }
            Choice::GitAction(a) => {
                self.run_action(a);
            }
            Choice::ShowArchived => self.show_sessions(true),
            Choice::FollowBackground(i, _) => {
                if let Some(other) = self.agent_sessions.get_mut(i) {
                    other.controls.follow = !other.controls.follow;
                    other.followed = None;
                }
            }
            Choice::StopBackground(i) => {
                if let Some(other) = self.agent_sessions.get_mut(i) {
                    other.stop();
                }
            }
            Choice::Usage(i) => {
                let label = self
                    .live_session(i)
                    .and_then(|session| session.usage)
                    .map_or_else(
                        || winc_i18n::t!("workspace-agent-unsupported").to_string(),
                        |(used, size)| format!("{used} / {size} tokens"),
                    );
                self.flash(label)
            }
            Choice::Compact => {
                if c.input.text().is_empty() && c.chips.is_empty() && c.extra.is_empty() {
                    c.input.insert("/compact");
                    self.agent_submit()
                } else {
                    self.flash(winc_i18n::t!("workspace-agent-empty-draft"))
                }
            }
            Choice::Steer(id) => c.steer_prompt(id),
            Choice::Continue => {
                c.steer_failed = None;
                c.stopping = false;
                c.send_next()
            }
            Choice::Queue => c.queue_menu(),
            Choice::Stop => c.stop(),
            Choice::Queued(i, edit) => c.manage_queue(i, edit),
            Choice::Bottom => c.transcript.scroll = None,
            Choice::Latest => {
                c.transcript.scroll = (c.transcript.last_prompt < c.transcript.max)
                    .then_some(c.transcript.last_prompt)
            }
            Choice::Export(i) => {
                if let Some(body) = self.session_markdown(i) {
                    self.set_clipboard(body, false);
                }
            }
            Choice::KnowledgeSession(i, action) => {
                let source = if let Some(c) = self.live_session(i) {
                    c.knowledge_record()
                } else {
                    self.saved_session(i).cloned().map(|r| (self.conversation.cwd.clone(), r))
                };
                self.knowledge_session_action(source, action);
            }
            Choice::Profile(name) => {
                if c.controls.profile.as_ref() != Some(&name) {
                    if c.busy || !c.queue.is_empty() || c.draft() {
                        self.flash(winc_i18n::t!("workspace-agent-busy-session"));
                        return;
                    }
                    c.archive();
                    c.session = None;
                    c.resume = None;
                    c.controls.profile = Some(name);
                    c.controls.full_access = false;
                    self.restart_agent(true);
                }
            }
            Choice::Options(key) => c.controls.open_options(&key),
            Choice::FullAccess => {
                c.controls.restore.clear();
                c.controls.full_access = true;
                c.controls.persist_prefs();
                if let (Some(client), Some(sid), None) =
                    (&c.client, &c.session, &c.controls.pending)
                    && let Some(setting) = c.controls.primary(2)
                    && let Some(mode_id) = setting.non_plan_mode()
                {
                    let key = setting.key.clone();
                    let result = match &key {
                        Key::Config(name) => client.set_config_option(sid, name, &mode_id),
                        Key::Model | Key::Mode => {
                            client.set_option(sid, key == Key::Model, &mode_id)
                        }
                    };
                    match result {
                        Ok(n) => {
                            c.controls.pending = Some((n, key, mode_id));
                            c.status = winc_i18n::t!("workspace-agent-updating").into()
                        }
                        Err(e) => c.status = e.to_string(),
                    }
                }
                c.approve_pending();
            }
            Choice::Setting(key, id) => {
                c.controls.restore.clear();
                if c.controls.primary(2).is_some_and(|s| s.key == key) {
                    c.controls.full_access = false;
                    c.controls.persist_prefs();
                }
                if let (Some(client), Some(sid), None) =
                    (&c.client, &c.session, &c.controls.pending)
                    && c.controls.settings.iter().any(|s| {
                        s.key == key && s.current != id && s.values.iter().any(|v| v.0 == id)
                    })
                {
                    let result = match &key {
                        Key::Config(name) => client.set_config_option(sid, name, &id),
                        Key::Model | Key::Mode => client.set_option(sid, key == Key::Model, &id),
                    };
                    match result {
                        Ok(n) => {
                            c.controls.pending = Some((n, key, id));
                            c.status = winc_i18n::t!("workspace-agent-updating").into()
                        }
                        Err(e) => c.status = e.to_string(),
                    }
                }
            }
            Choice::Preview(row, i) => self.preview_patch(row, i),
            Choice::Jump(path, line) => self.agent_jump(&path.to_string_lossy(), line),
            Choice::Follow => {
                c.controls.follow = !c.controls.follow;
                c.followed = None;
                if c.controls.follow {
                    c.destination = c
                        .tools
                        .values()
                        .filter(|t| !t.locations.is_empty())
                        .max_by_key(|t| t.row)
                        .and_then(|t| t.locations.last().cloned());
                    self.follow_activity();
                }
            }
            Choice::Plan => c.controls.plan_open = !c.controls.plan_open,
            Choice::Command(s) => {
                if s.starts_with('@') {
                    c.remove_mention();
                    c.input.insert(&s);
                } else {
                    c.input.select_all();
                    c.input.insert(&format!("{s} "));
                }
            }
            Choice::File(path) => {
                c.chips.push(Chip {
                    path,
                    range: None,
                    lines: None,
                    snippet: None,
                    png: None,
                });
                c.remove_mention();
            }
            Choice::Symbol(chip) => {
                c.chips.push(chip);
                c.remove_mention();
            }
            Choice::Snapshot(name, body) => {
                c.thread_sources.remove(&name);
                c.refs.insert(name.clone(), body);
                c.extra.push(name);
                c.remove_mention()
            }
            Choice::ReferencedSession(name, body, sources) => {
                c.thread_sources.insert(name.clone(), sources);
                c.refs.insert(name.clone(), body);
                c.extra.push(name);
                c.remove_mention()
            }
            Choice::GitDiff => {
                c.remove_mention();
                self.attach_patch()
            }
            Choice::Reference(label) => {
                c.extra.push(label);
                c.remove_mention();
            }
            Choice::History => c.history(),
            Choice::Record(record) => self.open_record(&record),
            Choice::Resume => self.restart_agent(false),
            Choice::Review => c.review_menu(),
            Choice::Comments => c.comment_menu(),
            Choice::Comment(i) => self.visit_comment(i),
            Choice::EditComment(i) => self.edit_comment(i),
            Choice::DeleteComment(i) => {
                if i < c.comments.len() {
                    c.comments.remove(i);
                    self.request_redraw();
                }
            }
            Choice::Change(path, hunk, accept) => self.review_change(path, hunk, accept),
        }
        self.request_redraw();
    }

    pub(in crate::app) fn command_suggestion_key(&mut self, key: winit::keyboard::NamedKey) -> bool {
        use winit::keyboard::NamedKey::{ArrowDown, ArrowUp, Enter, Tab};
        if !matches!(key, ArrowDown | ArrowUp | Enter | Tab)
            || !self.conversation.input.text().starts_with(['/', '$'])
            || !self.ime.field_preedit.is_empty()
        {
            return false;
        }
        self.agent_suggestions();
        let log = self.agent_parts(self.agent_in_editor()).0;
        let visible = (((log.h - 18.) / 32.) as usize).min(9);
        let c = &mut self.conversation;
        let menu = &mut c.controls;
        if visible == 0 || log.w < 40. || menu.menu.is_empty()
            || menu.query != c.input.text() || !menu.query.starts_with(['/', '$']) {
            return false;
        }
        let count = menu.menu.len();
        if matches!(key, ArrowDown | ArrowUp) {
            let i = match (key, menu.selected_command) {
                (ArrowDown, Some(i)) => (i + 1) % count,
                (ArrowUp, Some(i)) => (i + count - 1) % count,
                (ArrowDown, None) => menu.page.min(count - 1),
                _ => count - 1,
            };
            menu.selected_command = Some(i);
            menu.page = menu.page.min(i).max((i + 1).saturating_sub(visible));
            return true;
        }
        let i = menu.selected_command.unwrap_or(menu.page);
        let Some((_, Choice::Command(cmd))) = menu.menu.get(i) else {return false};
        if key == Enter && menu.selected_command.is_none() && cmd == &menu.query {
            return false;
        }
        let choice = Choice::Command(cmd.clone());
        self.agent_choice(choice);
        true
    }

    pub(crate) fn agent_suggestions(&mut self) {
        let c = &mut self.conversation;
        let input = c.input.text();
        let tail = input.split_whitespace().last().unwrap_or("");
        let query = if input.starts_with(['/', '$']) && !input.contains(char::is_whitespace) {
            input
        } else if tail.starts_with('@') && !input.ends_with(char::is_whitespace) {
            tail
        } else {
            ""
        };
        if c.controls.query == query {
            return;
        }
        c.controls.query = query.to_owned();
        c.controls.page = 0;
        c.controls.selected_command = None;
        c.controls.menu.clear();
        if query.starts_with(['/', '$']) {
            // Codex ACP publishes skills as $name. Keep that spelling in the prompt.
            let prefix = query.strip_prefix('/').unwrap_or(query);
            let skills_only = prefix.starts_with('$');
            let filter = prefix.trim_start_matches('$').to_lowercase();
            let mut seen = std::collections::HashSet::new();
            for cmd in ["/new", "/clear", "/history"].into_iter()
                .chain(c.controls.commands.iter().map(String::as_str)) {
                let skill = cmd.starts_with('$');
                if (skills_only && !skill) || !cmd[1..].to_lowercase().starts_with(&filter)
                    || !seen.insert(cmd) {
                    continue;
                }
                let label = if skill { format!("/{}  ·  Skill", &cmd[1..]) } else { cmd.into() };
                c.controls.menu.push((label, Choice::Command(cmd.into())));
            }
            c.controls.menu.sort_by_key(|(_, choice)| match choice {
                Choice::Command(s) if s[1..].eq_ignore_ascii_case(&filter) => 0,
                Choice::Command(s) if matches!(s.as_str(), "/new" | "/clear" | "/history") => 1,
                Choice::Command(s) if s.starts_with('$') => 2,
                _ => 3,
            });
        } else if let Some(mention) = query.strip_prefix('@') {
            for kind in [
                "@symbol",
                "@git",
                "@image",
                "@thread",
                "@diagnostics",
                "@diagnostics:current",
                "@terminal",
                "@folder",
                "@file",
            ] {
                if kind.starts_with(query) {
                    let action = if kind == "@git" {
                        Choice::GitDiff
                    } else if matches!(kind, "@folder" | "@file" | "@thread" | "@image" | "@symbol")
                    {
                        Choice::Command(format!("{kind}:"))
                    } else {
                        Choice::Reference(kind.into())
                    };
                    c.controls.menu.push((kind.into(), action));
                }
            }
            let folders = query.starts_with("@folder:");
            let filter = query.split_once(':').map_or(mention, |v| v.1).to_owned();
            if query.starts_with("@thread:") {
                c.thread_refs(&filter);
                return;
            }
            if query.starts_with("@symbol:") {
                self.symbol_refs(&filter);
                return;
            }
            let images = query.starts_with("@image:");
            self.prepare_index();
            let idx = &mut self.overlays.picker.index;
            let mut seen = std::collections::HashSet::new();
            for i in idx.search(&filter) {
                let Some(mut path) = idx.absolute(i) else {
                    continue;
                };
                if images && super::references::mime(&path).is_none() {
                    continue;
                }
                if folders {
                    path.pop();
                }
                if !seen.insert(path.clone()) {
                    continue;
                }
                let name = path
                    .strip_prefix(&self.conversation.cwd)
                    .unwrap_or(&path)
                    .display()
                    .to_string();
                self.conversation
                    .controls
                    .menu
                    .push((name, Choice::File(path)));
                if seen.len() >= 100 {
                    break;
                }
            }
            if !idx.is_ready() {
                self.conversation.controls.query.clear()
            }
        }
    }
}
impl Conversation {
    fn remove_mention(&mut self) {
        if let Some(start) = self.input.text().rfind('@') {
            self.input.set_caret(self.input.text().len(), false);
            self.input.set_caret(start, true);
            self.input.delete(crate::field::Unit::Char, false);
        }
    }
}

#[test]
fn agent_mention_preserves_prompt_and_caret() {
    let mut c = Conversation::default();
    c.input.insert("检查 @fi");
    c.remove_mention();
    assert_eq!(c.input.text(), "检查 ");
    c.input.insert("@file:");
    assert_eq!(c.input.text(), "检查 @file:");
}
