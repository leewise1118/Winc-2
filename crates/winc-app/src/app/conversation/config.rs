//! ACP session selectors. Prefer configOptions to the older model/mode APIs.
use super::{Choice, Json, controls::Controls};
use std::collections::BTreeMap;
use winc_i18n::t;

#[derive(Clone, Default, PartialEq, Eq, Debug)]
pub(crate) struct SavedPrefs {
    pub(crate) slots: [Option<String>; 3],
    pub(crate) full_access: bool,
}

fn prefs_path() -> Option<std::path::PathBuf> {
    if cfg!(test) {
        return None;
    }
    Some(
        winc_config::config_path()?
            .parent()?
            .join("agent-preferences.json"),
    )
}

fn prefs_from_json(value: &Json) -> SavedPrefs {
    let str_field = |k: &str| value.get(k).and_then(Json::as_str).map(String::from);
    SavedPrefs {
        slots: [str_field("model"), str_field("effort"), str_field("mode")],
        full_access: value
            .get("fullAccess")
            .and_then(Json::as_bool)
            .unwrap_or(false),
    }
}

fn prefs_to_json(prefs: &SavedPrefs) -> Json {
    let mut map = BTreeMap::new();
    for (key, value) in [
        ("model", &prefs.slots[0]),
        ("effort", &prefs.slots[1]),
        ("mode", &prefs.slots[2]),
    ] {
        if let Some(v) = value {
            map.insert(key.into(), Json::String(v.clone()));
        }
    }
    map.insert("fullAccess".into(), Json::Bool(prefs.full_access));
    Json::Object(map)
}

pub(crate) fn load_prefs(profile: &str) -> Option<SavedPrefs> {
    let path = prefs_path()?;
    let data = std::fs::read_to_string(path).ok().and_then(|s| Json::parse(&s))?;
    data.get(profile).map(prefs_from_json)
}

pub(crate) fn save_prefs(profile: &str, prefs: &SavedPrefs) {
    let Some(path) = prefs_path() else { return };
    let mut map = match std::fs::read_to_string(&path)
        .ok()
        .and_then(|s| Json::parse(&s))
    {
        Some(Json::Object(m)) => m,
        _ => BTreeMap::new(),
    };
    map.insert(profile.to_owned(), prefs_to_json(prefs));
    if let Err(e) = winc_config::files::write_private(&path, Json::Object(map).compact()) {
        eprintln!("Winc Agent preferences: {e}");
    }
}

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
    pub(crate) fn has_native_full_access(&self) -> bool {
        self.values.iter().any(|(id, name)| {
            let id = id.to_ascii_lowercase();
            let name = name.to_ascii_lowercase();
            id.contains("full-access")
                || id.contains("full_access")
                || id.contains("bypass")
                || id.contains("yolo")
                || id.contains("danger")
                || name.contains("full access")
                || name.contains("bypass")
        })
    }
    pub(crate) fn non_plan_mode(&self) -> Option<String> {
        if !self.current.to_ascii_lowercase().contains("plan") {
            return None;
        }
        self.values
            .iter()
            .find(|(id, _)| {
                let lower = id.to_ascii_lowercase();
                lower == "accept-edits" || lower == "acceptedits" || lower == "accept_edits"
            })
            .or_else(|| {
                self.values
                    .iter()
                    .find(|(id, _)| id.eq_ignore_ascii_case("default"))
            })
            .or_else(|| {
                self.values
                    .iter()
                    .find(|(id, _)| !id.to_ascii_lowercase().contains("plan"))
            })
            .map(|(id, _)| id.clone())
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
    pub(crate) fn snapshot_prefs(&self) -> SavedPrefs {
        SavedPrefs {
            slots: [
                self.primary(0).map(|s| s.current.clone()),
                self.primary(1).map(|s| s.current.clone()),
                self.primary(2).map(|s| s.current.clone()),
            ],
            full_access: self.full_access,
        }
    }
    pub(crate) fn persist_prefs(&self) {
        if self.readonly || self.settings.is_empty() {
            return;
        }
        if let Some(profile) = &self.profile {
            save_prefs(profile, &self.snapshot_prefs());
        }
    }
    pub(crate) fn queue_saved_prefs(&mut self, prefs: &SavedPrefs) {
        self.restore.clear();
        for (slot, value) in prefs.slots.iter().enumerate() {
            if let Some(v) = value {
                self.restore.push_back((slot, v.clone()));
            }
        }
        if prefs.full_access
            && let Some(setting) = self.primary(2)
            && !setting.has_native_full_access()
        {
            let mode = setting.non_plan_mode();
            self.full_access = true;
            if let Some(mode) = mode {
                self.restore.retain(|(slot, _)| *slot != 2);
                self.restore.push_back((2, mode));
            }
        }
    }
    pub(crate) fn next_restore(&mut self) -> Option<(Key, String)> {
        while let Some((slot, wanted)) = self.restore.pop_front() {
            let Some(setting) = self.primary(slot) else {
                continue;
            };
            if setting.current != wanted && setting.values.iter().any(|v| v.0 == wanted) {
                return Some((setting.key.clone(), wanted));
            }
        }
        None
    }
    pub(crate) fn primary_label(&self, slot: usize) -> Option<&str> {
        let setting = self.primary(slot)?;
        if slot == 2 && self.full_access && !setting.has_native_full_access() {
            return Some(t!("workspace-agent-full-access"));
        }
        Some(setting.label())
    }
    pub(crate) fn open_options(&mut self, key: &Key) {
        self.menu.clear();
        self.page = 0;
        let is_access_primary = self.primary(2).is_some_and(|s| &s.key == key);
        if let Some(s) = self.settings.iter().find(|s| &s.key == key) {
            self.menu.extend(s.values.iter().map(|(id, name)| {
                (
                    s.display(name).into(),
                    Choice::Setting(key.clone(), id.clone()),
                )
            }));
            if is_access_primary && !s.has_native_full_access() {
                self.menu
                    .push((t!("workspace-agent-full-access").into(), Choice::FullAccess));
            }
        }
    }
    pub(crate) fn selected(&self, item: &Choice) -> bool {
        match item {
            Choice::FullAccess => self.full_access,
            Choice::Setting(key, id) => {
                if self.full_access && self.primary(2).is_some_and(|s| s.key == *key) {
                    return false;
                }
                self.settings
                    .iter()
                    .any(|s| s.key == *key && s.current == *id)
            }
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
        if self
            .primary(2)
            .is_some_and(Setting::has_native_full_access)
        {
            self.full_access = false;
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_full_access_option_added_when_backend_lacks_it() {
        let mut controls = Controls::default();
        controls.metadata(
            r#"{
                "configOptions": [{
                    "id": "mode",
                    "name": "Mode",
                    "category": "mode",
                    "type": "select",
                    "currentValue": "plan",
                    "options": [
                        {"value": "default", "name": "Default"},
                        {"value": "accept-edits", "name": "Accept edits"},
                        {"value": "plan", "name": "Plan"}
                    ]
                }]
            }"#,
        );
        let key = Key::Config("mode".into());
        assert_eq!(
            controls.primary(2).and_then(Setting::non_plan_mode).as_deref(),
            Some("accept-edits")
        );
        controls.open_options(&key);
        assert!(controls.menu.iter().any(|(_, c)| matches!(c, Choice::FullAccess)));
        assert!(!controls.selected(&Choice::FullAccess));
        assert!(controls.selected(&Choice::Setting(key.clone(), "plan".into())));

        controls.full_access = true;
        assert_eq!(controls.primary_label(2), Some(t!("workspace-agent-full-access")));
        assert!(controls.selected(&Choice::FullAccess));
        assert!(!controls.selected(&Choice::Setting(key, "plan".into())));
    }

    #[test]
    fn client_full_access_not_duplicated_when_backend_provides_native_option() {
        let mut controls = Controls::default();
        controls.metadata(
            r#"{
                "configOptions": [{
                    "id": "access",
                    "name": "Access",
                    "category": "access_mode",
                    "type": "select",
                    "currentValue": "workspace",
                    "options": [
                        {"value": "read-only", "name": "Read-only"},
                        {"value": "workspace", "name": "Workspace access"},
                        {"value": "full-access", "name": "Full access"}
                    ]
                }]
            }"#,
        );
        controls.open_options(&Key::Config("access".into()));
        assert!(!controls.menu.iter().any(|(_, c)| matches!(c, Choice::FullAccess)));
    }

    #[test]
    fn saved_prefs_roundtrip_and_queue_non_default_slots() {
        let mut controls = Controls::default();
        controls.metadata(
            r#"{
                "configOptions": [
                    {"id":"model","category":"model","type":"select","currentValue":"m1","options":[{"value":"m1","name":"M1"},{"value":"m2","name":"M2"}]},
                    {"id":"thought_level","category":"thought_level","type":"select","currentValue":"high","options":[{"value":"low","name":"Low"},{"value":"medium","name":"Medium"},{"value":"high","name":"High"}]},
                    {"id":"mode","category":"mode","type":"select","currentValue":"default","options":[{"value":"default","name":"Default"},{"value":"accept-edits","name":"Accept edits"},{"value":"plan","name":"Plan"}]}
                ]
            }"#,
        );
        let saved = SavedPrefs {
            slots: [Some("m2".into()), Some("medium".into()), Some("accept-edits".into())],
            full_access: true,
        };
        let roundtrip = prefs_from_json(&prefs_to_json(&saved));
        assert_eq!(roundtrip, saved);

        controls.queue_saved_prefs(&roundtrip);
        assert!(controls.full_access);
        assert_eq!(controls.next_restore(), Some((Key::Config("model".into()), "m2".into())));
        assert_eq!(controls.next_restore(), Some((Key::Config("thought_level".into()), "medium".into())));
        assert_eq!(controls.next_restore(), Some((Key::Config("mode".into()), "accept-edits".into())));
        assert_eq!(controls.next_restore(), None);
    }
}
