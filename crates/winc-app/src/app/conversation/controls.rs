use super::config::{Key, Setting};
use super::*;
use crate::app::input::context_menu::{MenuCommand, MenuEntry, MenuTarget, menu_below};
use std::path::PathBuf;
#[derive(Clone)]
pub(crate) enum Choice {
    Profile(String),
    Options(Key),
    Setting(Key, String),
    Command(String),
    File(PathBuf),
    Reference(String),
    Follow,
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
                    .filter_map(|v| Some(format!("/{}", v.get("name")?.as_str()?)))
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
        self.menu.push((
            winc_i18n::t!("workspace-agent-history").into(),
            Choice::History,
        ));
        if self.readonly {
            self.menu.push((
                winc_i18n::t!("workspace-agent-resume").into(),
                Choice::Resume,
            ))
        }
        self.menu.push((
            if self.follow {
                winc_i18n::t!("workspace-agent-follow-on")
            } else {
                winc_i18n::t!("workspace-agent-follow-off")
            }
            .into(),
            Choice::Follow,
        ));
        self.menu.extend(
            self.profiles
                .iter()
                .map(|name| (name.clone(), Choice::Profile(name.clone()))),
        );
        for setting in &self.settings {
            if setting
                .slot()
                .and_then(|slot| self.primary(slot))
                .is_none_or(|s| s.key != setting.key)
            {
                self.menu.push((
                    format!("{}  \u{b7}  {}", setting.name, setting.label()),
                    Choice::Options(setting.key.clone()),
                ));
            }
        }
    }
}

impl App {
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
            Some(Choice::History) => controls.profile_menu(),
            _ => return,
        }
        controls.popup = std::mem::take(&mut controls.menu);
        if controls.popup.is_empty() {
            self.dismiss_popup();
            return;
        }
        let entries = self.agent_menu_entries();
        let rows = self.popup_rows(&entries, crate::keymap::Context::Other, &mut 0);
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
                Choice::Profile(_) => 1,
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
        let submenu = matches!(choice, Choice::History | Choice::Options(_));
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
            Choice::Profile(name) => {
                if c.controls.profile.as_ref() != Some(&name) {
                    c.archive();
                    c.session = None;
                    c.resume = None;
                    c.controls.profile = Some(name);
                    self.restart_agent(true);
                }
            }
            Choice::Options(key) => c.controls.open_options(&key),
            Choice::Setting(key, id) => {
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
            Choice::Follow => c.controls.follow = !c.controls.follow,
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
                c.chips.push(Chip { path, range: None });
                c.remove_mention();
            }
            Choice::Reference(label) => {
                c.extra.push(label);
                c.remove_mention();
            }
            Choice::History => c.history(),
            Choice::Record(record) => c.browse(&record),
            Choice::Resume => self.restart_agent(false),
            Choice::Review => c.review_menu(),
            Choice::Change(path, hunk, accept) => self.review_change(path, hunk, accept),
        }
        self.request_redraw();
    }

    pub(crate) fn agent_suggestions(&mut self) {
        let c = &mut self.conversation;
        let input = c.input.text();
        let tail = input.split_whitespace().last().unwrap_or("");
        let query = if input.starts_with('/') && !input.contains(char::is_whitespace) {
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
        c.controls.menu.clear();
        if query.starts_with('/') {
            for cmd in ["/new", "/clear"]
                .into_iter()
                .chain(c.controls.commands.iter().map(String::as_str))
            {
                if cmd.starts_with(query) && !c.controls.menu.iter().any(|v| v.0 == cmd) {
                    c.controls
                        .menu
                        .push((cmd.into(), Choice::Command(cmd.into())));
                }
            }
        } else if let Some(mention) = query.strip_prefix('@') {
            for kind in [
                "@diagnostics",
                "@diagnostics:current",
                "@terminal",
                "@folder",
                "@file",
            ] {
                if kind.starts_with(query) {
                    let action = if matches!(kind, "@folder" | "@file") {
                        Choice::Command(format!("{kind}:"))
                    } else {
                        Choice::Reference(kind.into())
                    };
                    c.controls.menu.push((kind.into(), action));
                }
            }
            let folders = query.starts_with("@folder:");
            let filter = query.split_once(':').map_or(mention, |v| v.1).to_owned();
            self.prepare_index();
            let idx = &mut self.overlays.picker.index;
            let mut seen = std::collections::HashSet::new();
            for i in idx.search(&filter) {
                let Some(mut path) = idx.absolute(i) else {
                    continue;
                };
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
