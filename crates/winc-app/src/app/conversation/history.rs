use super::*;
use controls::Choice;
use std::path::PathBuf;

pub(super) fn now_micros() -> u64 {
    std::time::UNIX_EPOCH
        .elapsed()
        .unwrap_or_default()
        .as_micros() as u64
}

pub(super) fn activity_time(record: &Json) -> u64 {
    record
        .get("activityMicros")
        .and_then(Json::as_number)
        .map_or_else(
            || {
                (record
                    .get("time")
                    .and_then(Json::as_number)
                    .unwrap_or_default()
                    * 1_000_000.) as u64
            },
            |n| n as u64,
        )
}

pub(super) fn read_records(path: &std::path::Path) -> Vec<Json> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| Json::parse(&s))
        .and_then(|v| v.as_array().map(<[Json]>::to_vec))
        .unwrap_or_default()
}

fn merged_records(mut local: Vec<Json>, peer: Vec<Json>) -> Vec<Json> {
    local.extend(peer);
    // Stable ordering prefers this instance on equal timestamps.
    local.sort_by_cached_key(|r| {
        std::cmp::Reverse(match r.get("time") {
            Some(Json::Number(n)) => *n as u64,
            _ => 0,
        })
    });
    let mut seen = std::collections::HashSet::new();
    local.retain(|r| {
        let Some(profile) = r.get("profile").and_then(Json::as_str) else {
            return false;
        };
        let Some(id) = r.get("sessionId").and_then(Json::as_str) else {
            return false;
        };
        seen.insert((profile.to_owned(), id.to_owned()))
    });
    local.sort_by_key(|r| std::cmp::Reverse(activity_time(r)));
    local
}

#[test]
fn agent_history_merges_parallel_profiles_without_duplicate_sessions() {
    let row = |profile: &str, id: &str, time: f64| {
        Json::Object(BTreeMap::from([
            ("profile".into(), Json::String(profile.into())),
            ("sessionId".into(), Json::String(id.into())),
            ("time".into(), Json::Number(time)),
        ]))
    };
    let records = merged_records(
        vec![row("codex-acp", "old", 1.), row("codex-acp", "shared", 2.)],
        vec![row("codex-acp", "shared", 4.), row("agy-acp", "shared", 3.)],
    );
    assert_eq!(records.len(), 3);
    assert_eq!(records[0].get("time"), Some(&Json::Number(4.)));
    assert_eq!(
        records[2].get("sessionId").and_then(Json::as_str),
        Some("old")
    );
}

pub(super) static REVISION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

impl Conversation {
    pub(super) fn history_path(&self) -> Option<PathBuf> {
        Self::history_file(&self.cwd)
    }
    pub(super) fn history_file(cwd: &std::path::Path) -> Option<PathBuf> {
        use sha2::{Digest, Sha256};
        if cwd.as_os_str().is_empty() {
            return None;
        }
        let key = Sha256::digest(cwd.as_os_str().as_encoded_bytes());
        Some(
            winc_config::config_path()?
                .parent()?
                .join("agent-history")
                .join(format!("{key:x}.json")),
        )
    }
    pub(super) fn records(&self) -> Vec<Json> {
        let Some(path) = self.history_path() else {
            return Vec::new();
        };
        Self::records_at(path)
    }
    pub(super) fn records_at(path: PathBuf) -> Vec<Json> {
        let local = read_records(&path);
        let Some(dir) = std::env::var_os("WINC_AGENT_HISTORY_PEER") else {
            return merged_records(local, Vec::new());
        };
        let peer = PathBuf::from(dir).join(path.file_name().unwrap());
        merged_records(local, read_records(&peer))
    }
    pub(super) fn archive(&self) {
        if self.deleted || (self.controls.readonly && !self.archived) || self.messages.is_empty() {
            return;
        }
        let (Some(path), Some(id), Some(profile)) = (
            self.history_path(),
            self.session.as_ref().or(self.resume.as_ref()),
            self.controls.profile.as_ref(),
        ) else {
            return;
        };
        // Never write another running instance's history back into this file.
        let mut records = read_records(&path);
        records.retain(|v| {
            v.get("sessionId").and_then(Json::as_str) != Some(id)
                || v.get("profile").and_then(Json::as_str) != Some(profile)
        });
        let Some(record) = self.history_record() else { return };
        records.insert(0, record);
        records.sort_by_key(|r| std::cmp::Reverse(activity_time(r)));
        records.truncate(50);
        if winc_config::files::write_private(&path, Json::Array(records).compact()).is_ok() {
            REVISION.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    }

    pub(super) fn history_record(&self) -> Option<Json> {
        let id = self.session.as_ref().or(self.resume.as_ref())?;
        let profile = self.controls.profile.as_ref()?;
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
        // Preserve row types without persisting extra tool output or reasoning.
        let activity: BTreeMap<_, _> = self
            .tools
            .values()
            .map(|tool| (self.archived_prefix.len() + tool.row, tool))
            .collect();
        let messages = self
            .archived_prefix
            .iter()
            .chain(&self.messages)
            .enumerate()
            .map(|(i, (user, s))| {
                let mut fields = vec![Json::Bool(*user), Json::String(s.clone())];
                if let Some(tool) = activity.get(&i) {
                    fields.push(Json::Object(BTreeMap::from([
                        ("kind".into(), Json::String(tool.kind.clone())),
                        (
                            "title".into(),
                            Json::String(
                                tool.title
                                    .lines()
                                    .next()
                                    .unwrap_or_default()
                                    .chars()
                                    .take(100)
                                    .collect(),
                            ),
                        ),
                        (
                            "status".into(),
                            Json::String(if tool.exit.is_some_and(|code| code != 0) {
                                "failed".into()
                            } else {
                                tool.status.clone()
                            }),
                        ),
                        ("reasoning".into(), Json::Bool(tool.reasoning)),
                    ])));
                }
                Json::Array(fields)
            })
            .collect();
        Some(
            Json::Object(BTreeMap::from([
                ("sessionId".into(), Json::String(id.clone())),
                ("profile".into(), Json::String(profile.clone())),
                ("title".into(), Json::String(self.custom_title.clone().unwrap_or(title))),
                ("customTitle".into(), self.custom_title.clone().map(Json::String).unwrap_or(Json::Null)),
                ("archived".into(), Json::Bool(self.archived)),
                ("time".into(), Json::Number(now as f64)),
                (
                    "activityMicros".into(),
                    Json::Number(self.activity_time as f64),
                ),
                ("messages".into(), Json::Array(messages)),
                ("turns".into(), knowledge::turns_json(&self.turns)),
                // A panel/session save can occur mid-answer. A background
                // import must not reserve its stable source key until completion.
                ("knowledgeThrough".into(), Json::Number((self.archived_prefix.len()
                    + if self.busy { self.turn_start } else { self.messages.len() }) as f64)),
            ])),
        )
    }
    pub(super) fn history(&mut self) {
        self.history_filter("", false);
    }
    pub(super) fn history_filter(&mut self, query: &str, archived: bool) {
        self.archive();
        self.controls.menu.clear();
        if !archived {
            self.controls.menu.push((
                winc_i18n::t!("workspace-agent-archived").into(),
                Choice::Archived,
            ));
            self.controls.menu.push((
                winc_i18n::t!("workspace-agent-find").into(),
                Choice::Command("/history".into()),
            ));
        }
        for r in self.records() {
            if r.get("archived").and_then(Json::as_bool).unwrap_or(false) != archived
                || (!query.is_empty()
                    && !r.compact().to_lowercase().contains(&query.to_lowercase()))
            {
                continue;
            }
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
        self.activity_time = activity_time(r);
        self.turns = knowledge::turns(r);
        self.custom_title = r.get("customTitle").and_then(Json::as_str).map(str::to_owned);
        self.controls.readonly = true;
        self.archived = r.get("archived").and_then(Json::as_bool).unwrap_or(false);
        self.controls.profile = r.get("profile").and_then(Json::as_str).map(String::from);
        self.resume = r.get("sessionId").and_then(Json::as_str).map(String::from);
        for message in r
            .get("messages")
            .and_then(Json::as_array)
            .unwrap_or_default()
        {
            let Some(a) = message.as_array() else {
                continue;
            };
            let (Some(user), Some(body)) = (
                a.first().and_then(Json::as_bool),
                a.get(1).and_then(Json::as_str),
            ) else {
                continue;
            };
            let row = self.messages.len();
            if !user && let Some(meta @ Json::Object(_)) = a.get(2) {
                let string = |key| {
                    meta.get(key)
                        .and_then(Json::as_str)
                        .unwrap_or_default()
                        .to_owned()
                };
                let status = string("status");
                let status = match status.as_str() {
                    "pending" | "running" | "in_progress" | "requires_action" => {
                        "interrupted".into()
                    }
                    _ => status,
                };
                self.tools.insert(
                    format!("recorded-{row}"),
                    Tool {
                        row,
                        recorded: true,
                        kind: string("kind"),
                        title: string("title"),
                        status,
                        reasoning: meta
                            .get("reasoning")
                            .and_then(Json::as_bool)
                            .unwrap_or(false),
                        ..Default::default()
                    },
                );
            }
            self.messages.push((user, body.into()));
        }
        self.restore_generated_images();
        self.status = winc_i18n::t!("workspace-agent-readonly").into();
        self.failed = false;
        self.expanded = false;
        self.approval = None;
    }
}
