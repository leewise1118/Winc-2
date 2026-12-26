//! Local knowledge records. Dates are local calendar dates, timestamps are UNIX seconds.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

pub type Id = u64;
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum WorkKind {
    #[default]
    Unknown,
    Company,
    Personal,
}
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Source {
    #[default]
    Note,
    Session,
    Git,
}
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Decision {
    #[default]
    Pending,
    Deferred,
    Rejected,
    Accepted,
}
macro_rules! records {
    ($($name:ident { $($field:ident : $ty:ty),* $(,)? })*) => {$(
        #[derive(Default,Debug,Clone,PartialEq,Eq,Serialize,Deserialize)]
        #[serde(default)]
        pub struct $name { $(pub $field:$ty,)* }
    )*}
}
records! {
    Project {id:Id, name:String, kind:WorkKind, aliases:Vec<String>}
    Activity {
        id:Id, project:Id, kind:WorkKind, day:String, time:String, recorded:i64,
        source:Source, source_key:String, import_scope:String, workspace:PathBuf, profile:String, session:String, oid:String,
        original:String, text:String, task:String, minutes:u32, confirmed:bool, registered:bool,
        reviewed:bool, result:String, follow_up:String, contribution:String, evidence:String,
        group:Id, duplicate_of:Id, summary:String, modified:i64, revision:u64,
        references:Vec<Id>, stale:bool,
    }
    Article {
        id:Id, project:Id, title:String, body:String, tags:Vec<String>, branch:String, module:String,
        pinned:bool, protected:bool, no_ai:bool, archived:bool, verified:bool,
        stale:bool, updated:i64, read:i64, version:u64, sources:Vec<Id>, references:Vec<Id>,
    }
    Candidate {
        id:Id, article:Id, project:Id, title:String, body:String, base_version:u64,
        decision:Decision, reason:String, key:String, sources:Vec<Id>, created:i64, branch:String,
        source_versions:BTreeMap<Id,u64>, edited:bool,
        tags:Vec<String>, article_versions:BTreeMap<Id,u64>,
    }
    Draft {text:String, day:String, project:Id, time:String}
    State {
        revision:u64, sequence:Id, projects:Vec<Project>, bindings:BTreeMap<PathBuf,Id>,
        activities:Vec<Activity>, articles:Vec<Article>, history:Vec<Article>, candidates:Vec<Candidate>,
        drafts:BTreeMap<String,Draft>, settings:Settings, checkpoints:BTreeMap<String,String>,
        smart_config:SmartSettings, smart_history:Vec<String>,
    }
}
/// A grant is specific to this local model, source set and project list.
/// No API key is persisted. A restored backup always starts disarmed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SmartSettings {
    pub enabled: bool,
    pub scheduled: bool,
    pub minute: u16,
    pub cadence: SmartCadence,
    pub native: bool,
    pub sources: [bool; 5],
    pub source_paths: [String; 5],
    pub projects: Vec<Id>,
    pub unbound_project: Id,
    pub endpoint: String,
    pub model: String,
    pub key_env: String,
    pub prompt: String,
}
impl Default for SmartSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            scheduled: false,
            minute: 17 * 60 + 30,
            cadence: SmartCadence::Daily,
            native: true,
            sources: [false; 5],
            source_paths: Default::default(),
            projects: Vec::new(),
            unbound_project: 0,
            endpoint: String::new(),
            model: String::new(),
            key_env: String::new(),
            prompt: String::new(),
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SmartCadence {
    #[default]
    Daily,
    Friday,
    MonthEnd,
}

impl SmartCadence {
    pub fn label(self) -> &'static str {
        match self {
            Self::Daily => "每日",
            Self::Friday => "每周五",
            Self::MonthEnd => "月末",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SmartScope {
    Incremental,
    Project(Id),
    Selected(Vec<Id>),
    Full,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub enabled: [bool; 4],
    pub times: [u16; 4],
    pub reminder: bool,
    pub dismissed: String,
    pub results: [String; 4],
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: [true; 4],
            times: [15, 1040, 1020, 1020],
            reminder: true,
            dismissed: String::new(),
            results: Default::default(),
        }
    }
}
impl State {
    pub fn alloc(&mut self) -> Id {
        self.sequence += 1;
        self.sequence
    }
    pub fn project(&self, id: Id) -> Option<&Project> {
        self.projects.iter().find(|p| p.id == id)
    }
    pub fn activity(&self, id: Id) -> Option<&Activity> {
        // Records are appended with monotonically increasing IDs. A restored or
        // imported snapshot may have a different order, so retain a search fallback.
        self.activities
            .binary_search_by_key(&id, |a| a.id)
            .ok()
            .map(|i| &self.activities[i])
            .or_else(|| self.activities.iter().find(|a| a.id == id))
    }
    pub fn article(&self, id: Id) -> Option<&Article> {
        self.articles
            .binary_search_by_key(&id, |a| a.id)
            .ok()
            .map(|i| &self.articles[i])
            .or_else(|| self.articles.iter().find(|a| a.id == id))
    }
    pub fn candidate(&self, id: Id) -> Option<&Candidate> {
        self.candidates.iter().find(|a| a.id == id)
    }
}
