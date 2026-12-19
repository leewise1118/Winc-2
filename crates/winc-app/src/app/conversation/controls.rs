use super::*;
use std::path::PathBuf;
#[derive(Clone)]
pub(crate) enum Choice {
    Profile(String),
    Setting(bool, String),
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
    pub(crate) profile: Option<String>,
    pub(crate) profiles: Vec<String>,
    pub(crate) commands: Vec<String>,
    pub(crate) settings: Vec<(String, bool, String)>,
    pub(crate) current: [String; 2],
    pub(crate) pending: Option<(u64, bool, String)>,
    pub(crate) follow: bool,
    pub(crate) plan: Vec<String>,
    pub(crate) plan_open: bool,
    pub(crate) readonly: bool,
    pub(crate) query: String,
}
impl Controls {
    pub(super) fn metadata(&mut self, s: &str) {
        self.settings.clear();
        self.current = Default::default();
        let Some(data) = Json::parse(s) else { return };
        for (model, group, options, current, id) in [
            (false, "modes", "availableModes", "currentModeId", "id"),
            (
                true,
                "models",
                "availableModels",
                "currentModelId",
                "modelId",
            ),
        ] {
            let Some(config) = data.get(group) else {
                continue;
            };
            self.current[model as usize] = config
                .get(current)
                .and_then(Json::as_str)
                .unwrap_or_default()
                .into();
            for item in config
                .get(options)
                .and_then(Json::as_array)
                .unwrap_or_default()
            {
                if let Some(key) = item.get(id).and_then(Json::as_str) {
                    self.settings.push((
                        item.get("name")
                            .and_then(Json::as_str)
                            .unwrap_or(key)
                            .into(),
                        model,
                        key.into(),
                    ));
                }
            }
        }
    }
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
            Some("current_mode_update") => {
                if let Some(id) = u.get("currentModeId").and_then(Json::as_str) {
                    self.current[0] = id.into()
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
    pub(crate) fn toggle(&mut self) {
        self.page = 0;
        if !self.menu.is_empty() {
            self.menu.clear();
            return;
        }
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
        for name in &self.profiles {
            self.menu.push((
                format!(
                    "{} Agent · {name}",
                    if Some(name) == self.profile.as_ref() {
                        "✓"
                    } else {
                        " "
                    }
                ),
                Choice::Profile(name.clone()),
            ));
        }
        for (name, model, id) in &self.settings {
            let kind = if *model {
                winc_i18n::t!("workspace-agent-model")
            } else {
                winc_i18n::t!("workspace-agent-mode")
            };
            let check = if self.current[*model as usize] == *id {
                "✓"
            } else {
                " "
            };
            self.menu.push((
                format!("{check} {kind} · {name}"),
                Choice::Setting(*model, id.clone()),
            ));
        }
    }
}

impl App {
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
            Choice::Setting(model, id) => {
                if let (Some(client), Some(sid), None) =
                    (&c.client, &c.session, &c.controls.pending)
                {
                    match client.set_option(sid, model, &id) {
                        Ok(n) => c.controls.pending = Some((n, model, id)),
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
