//! ACP session selectors. Prefer configOptions to the older model/mode APIs.
use super::{Choice, Json, controls::Controls};
use winc_i18n::t;

#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) enum Key {
    Model,
    Mode,
    Config(String),
}

#[derive(Clone)]
pub(crate) struct Setting {
    pub(crate) key: Key,
    pub(crate) name: String,
    category: String,
    pub(crate) current: String,
    pub(crate) values: Vec<(String, String)>,
}

fn string<'a>(data: &'a Json, field: &str) -> Option<&'a str> {
    data.get(field)?.as_str()
}
fn choices(data: &Json, field: &str, id: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for item in data.get(field).and_then(Json::as_array).unwrap_or_default() {
        if let Some(value) = string(item, id) {
            out.push((value.into(), string(item, "name").unwrap_or(value).into()));
        } else if item.get("options").is_some() {
            out.extend(choices(item, "options", id));
        }
    }
    out
}
impl Setting {
    pub(crate) fn slot(&self) -> Option<usize> {
        match self.category.as_str() {
            "model" => Some(0),
            "thought_level" | "reasoning_effort" | "reasoning" | "effort" => Some(1),
            "mode" | "permissions" | "permission" | "approval_policy" | "access_mode" => Some(2),
            _ => None,
        }
    }
    // 仅翻译已知的显示名；发送给 Agent 的值始终取自协议。
    fn display<'a>(&self, name: &'a str) -> &'a str {
        match (self.slot(), name) {
            (Some(1), "Low") => t!("workspace-agent-low"),
            (Some(1), "Medium") => t!("workspace-agent-medium"),
            (Some(1), "High") => t!("workspace-agent-high"),
            (Some(1), "Xhigh" | "XHigh" | "Extra high") => t!("workspace-agent-xhigh"),
            (Some(2), "Read-only") => t!("workspace-agent-read-only"),
            (Some(2), "Workspace access") => t!("workspace-agent-workspace"),
            (Some(2), "Auto review") => t!("workspace-agent-auto-review"),
            (Some(2), "Full access") => t!("workspace-agent-full-access"),
            _ => name,
        }
    }
    pub(crate) fn label(&self) -> &str {
        self.values
            .iter()
            .find(|v| v.0 == self.current)
            .map_or(&self.current, |v| self.display(&v.1))
    }
    fn parse(item: &Json) -> Option<Self> {
        let id = string(item, "id")?;
        if string(item, "type")? != "select" {
            return None;
        }
        let values = choices(item, "options", "value");
        if values.is_empty() {
            return None;
        }
        Some(Self {
            key: Key::Config(id.into()),
            name: string(item, "name").unwrap_or(id).into(),
            category: string(item, "category")
                .filter(|c| !c.starts_with('_'))
                .unwrap_or(id)
                .into(),
            current: string(item, "currentValue")?.into(),
            values,
        })
    }
}

impl Controls {
    pub(crate) fn primary(&self, slot: usize) -> Option<&Setting> {
        if slot == 2
            && let Some(access) = self
                .settings
                .iter()
                .find(|s| s.slot() == Some(2) && s.category != "mode")
        {
            return Some(access);
        }
        self.settings.iter().find(|s| s.slot() == Some(slot))
    }
    pub(crate) fn open_options(&mut self, key: &Key) {
        self.menu.clear();
        self.page = 0;
        if let Some(s) = self.settings.iter().find(|s| &s.key == key) {
            self.menu.extend(s.values.iter().map(|(id, name)| {
                (
                    s.display(name).into(),
                    Choice::Setting(key.clone(), id.clone()),
                )
            }));
        }
    }
    pub(crate) fn selected(&self, item: &Choice) -> bool {
        match item {
            Choice::Setting(key, id) => self
                .settings
                .iter()
                .any(|s| s.key == *key && s.current == *id),
            Choice::Profile(name) => self.profile.as_ref() == Some(name),
            Choice::Follow => self.follow,
            Choice::FollowBackground(_, on) => *on,
            _ => false,
        }
    }
    pub(crate) fn metadata(&mut self, s: &str) {
        self.settings.clear();
        self.legacy.clear();
        let Some(data) = Json::parse(s) else { return };
        for (key, group, options, current, id, category, name) in [
            (
                Key::Model,
                "models",
                "availableModels",
                "currentModelId",
                "modelId",
                "model",
                t!("workspace-agent-model"),
            ),
            (
                Key::Mode,
                "modes",
                "availableModes",
                "currentModeId",
                "id",
                "mode",
                t!("workspace-agent-mode"),
            ),
        ] {
            let Some(config) = data.get(group) else {
                continue;
            };
            let values = choices(config, options, id);
            if !values.is_empty() {
                self.legacy.push(Setting {
                    key,
                    name: name.into(),
                    category: category.into(),
                    values,
                    current: string(config, current).unwrap_or_default().into(),
                });
            }
        }
        self.config_update(&data);
    }
    pub(super) fn config_update(&mut self, data: &Json) {
        self.refresh_menu = true;
        self.settings = data
            .get("configOptions")
            .and_then(Json::as_array)
            .unwrap_or_default()
            .iter()
            .filter_map(Setting::parse)
            .collect();
        for old in &self.legacy {
            if self.settings.iter().all(|s| s.slot() != old.slot()) {
                self.settings.push(old.clone());
            }
        }
    }
    pub(super) fn mode_update(&mut self, id: &str) {
        self.refresh_menu = true;
        for s in self.settings.iter_mut().chain(&mut self.legacy) {
            if s.category == "mode" {
                s.current = id.into()
            }
        }
    }
    pub(super) fn confirm(&mut self, key: Key, value: String, response: &str) {
        if let Some(data) = Json::parse(response)
            && data.get("configOptions").and_then(Json::as_array).is_some()
        {
            self.config_update(&data);
        } else {
            self.refresh_menu = true;
            for s in self.settings.iter_mut().chain(&mut self.legacy) {
                if s.key == key {
                    s.current = value.clone()
                }
            }
        }
    }
}
