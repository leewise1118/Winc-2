use super::*;
use controls::Choice;
use std::path::PathBuf;

impl Conversation {
    fn history_path(&self) -> Option<PathBuf> {
        use sha2::{Digest, Sha256};
        if self.cwd.as_os_str().is_empty() {
            return None;
        }
        let key = Sha256::digest(self.cwd.as_os_str().as_encoded_bytes());
        Some(
            winc_config::config_path()?
                .parent()?
                .join("agent-history")
                .join(format!("{key:x}.json")),
        )
    }
    fn records(&self) -> Vec<Json> {
        self.history_path()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|s| Json::parse(&s))
            .and_then(|v| v.as_array().map(<[Json]>::to_vec))
            .unwrap_or_default()
    }
    pub(super) fn archive(&self) {
        if self.controls.readonly || self.messages.is_empty() {
            return;
        }
        let (Some(path), Some(id), Some(profile)) = (
            self.history_path(),
            self.session.as_ref().or(self.resume.as_ref()),
            self.controls.profile.as_ref(),
        ) else {
            return;
        };
        let mut records = self.records();
        records.retain(|v| {
            v.get("sessionId").and_then(Json::as_str) != Some(id)
                || v.get("profile").and_then(Json::as_str) != Some(profile)
        });
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let title = self
            .archived_prefix
            .iter()
            .chain(&self.messages)
            .find(|v| v.0)
            .map_or_else(|| id.clone(), |v| v.1.chars().take(60).collect());
        let messages = self
            .archived_prefix
            .iter()
            .chain(&self.messages)
            .map(|(user, s)| Json::Array(vec![Json::Bool(*user), Json::String(s.clone())]))
            .collect();
        records.insert(
            0,
            Json::Object(BTreeMap::from([
                ("sessionId".into(), Json::String(id.clone())),
                ("profile".into(), Json::String(profile.clone())),
                ("title".into(), Json::String(title)),
                ("time".into(), Json::Number(now as f64)),
                ("messages".into(), Json::Array(messages)),
            ])),
        );
        records.truncate(50);
        let _ = winc_config::files::write_private(&path, Json::Array(records).compact());
    }
    pub(super) fn history(&mut self) {
        self.archive();
        for r in self.records() {
            let title = r.get("title").and_then(Json::as_str).unwrap_or_default();
            let profile = r.get("profile").and_then(Json::as_str).unwrap_or_default();
            self.controls
                .menu
                .push((format!("{profile} · {title}"), Choice::Record(r)));
        }
        if self.controls.menu.is_empty() {
            self.status = winc_i18n::t!("workspace-agent-empty").into()
        }
    }
    pub(super) fn browse(&mut self, r: &Json) {
        let profiles = std::mem::take(&mut self.controls.profiles);
        let changes = std::mem::take(&mut self.changes);
        let cwd = self.cwd.clone();
        let workspace = self.workspace.clone();
        *self = Conversation::default();
        self.started = true;
        self.workspace = workspace;
        self.cwd = cwd;
        self.changes = changes;
        self.controls.profiles = profiles;
        self.input = TextField::multiline();
        self.controls.readonly = true;
        self.controls.profile = r.get("profile").and_then(Json::as_str).map(String::from);
        self.resume = r.get("sessionId").and_then(Json::as_str).map(String::from);
        self.messages = r
            .get("messages")
            .and_then(Json::as_array)
            .unwrap_or_default()
            .iter()
            .filter_map(|v| {
                let a = v.as_array()?;
                Some((a.first()?.as_bool()?, a.get(1)?.as_str()?.into()))
            })
            .collect();
        self.status = winc_i18n::t!("workspace-agent-readonly").into();
        self.failed = false;
        self.expanded = false;
        self.approval = None;
    }
}
