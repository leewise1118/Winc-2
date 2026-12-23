//! Per-window debugger. Only the UI thread mutates the session model.
mod actions;
mod breakpoints;
pub(crate) mod hover;
pub(crate) mod inspect;
pub(crate) mod launch;
pub(crate) mod layout;
mod mcp;
mod persistence;
pub(crate) mod process;
mod session;
#[cfg(windows)]
mod windows;
use crate::field::TextField;
pub(crate) use actions::{Action, Input};

use super::{App, UserEvent};
use std::{
    collections::{HashMap, VecDeque},
    path::{Path, PathBuf},
};
use winc_config::{NativeDebugConfig as DebugConfig, DebugRequest, Json};
use winc_dap::{Client, Message};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Phase {
    #[default]
    Idle,
    Launching,
    Running,
    Paused,
    Stopping,
}

pub(crate) struct DebugMenu {
    pub(crate) position: (f32, f32),
    pub(crate) items: Vec<(String, Action)>,
    pub(crate) offset: usize,
    pub(crate) selected: Option<usize>,
    pub(crate) rows: usize,
    pub(crate) first_hit: usize,
}

impl DebugMenu {
    fn new(position: (f32, f32), items: Vec<(String, Action)>) -> Self {
        Self {
            position,
            items,
            offset: 0,
            selected: None,
            rows: 1,
            first_hit: usize::MAX,
        }
    }
}

#[derive(Default)]
pub(crate) struct DebugState {
    pub(crate) panel: Option<layout::DebugView>,
    pub(crate) cursor: usize,
    pub(crate) row_count: usize,
    pub(crate) visible_rows: usize,
    pub(crate) current: Option<Action>,
    pub(crate) point_anchor: (f32, f32),
    pub(crate) hover: hover::DebugHover,
    pub(crate) inspect: inspect::Inspect,
    pub(crate) field: TextField,
    pub(crate) input: Option<Input>,
    pub(crate) menu: Option<DebugMenu>,
    pub(crate) drag: Option<(Action, f32, f32)>,
    pub(crate) offsets: HashMap<layout::DebugView, usize>,
    pub(crate) watches: Vec<(String, Option<Json>)>,
    watch_config: Option<String>,
    saved_watches: HashMap<String, Vec<String>>,
    pub(crate) history: Vec<String>,
    pub(crate) session_id: u64,
    pub(crate) selected: usize,
    pub(crate) configs: Vec<DebugConfig>,
    approval: Option<launch::Approval>,
    worker: Option<std::sync::mpsc::Receiver<Result<launch::Ready, String>>>,
    pub(crate) visible: bool,
    pub(crate) in_panel: bool,
    pub(crate) execution: Option<(PathBuf, usize, bool)>,
    pub(crate) layout: layout::DebugLayout,
    pub(crate) phase: Phase,
    pub(crate) console: VecDeque<(String, String)>,
    pub(crate) expression_mode: bool,
    pub(crate) threads: Vec<Json>,
    pub(crate) frames: Vec<Json>,
    pub(crate) scopes: Vec<Json>,
    pub(crate) variables: HashMap<i64, Vec<Json>>,
    pub(crate) thread: Option<i64>,
    pub(crate) frame: Option<i64>,
    pub(crate) filters: Vec<(String, String, bool)>,
    client: Option<Client>,
    root: PathBuf,
    pub(crate) adapter: PathBuf,
    pub(crate) config: Option<DebugConfig>,
    capabilities: Option<Json>,
    configured: bool,
    breakpoint_ids: HashMap<i64, (PathBuf, usize)>,
    pending: HashMap<u32, Query>,
    generation: u64,
    restart: bool,
    mcp: Option<mcp::McpServer>,
}

enum Query {
    Hover(u64, String),
    Inspect(inspect::Request),
    Repl,
    McpEval(u64),
    Watch(u64, String),
    Set(u64, i64),
    Init,
    Launch,
    Configure,
    Control(u64),
    Threads(u64),
    Frames(u64),
    Scopes(u64),
    Variables(u64, i64),
    Points(PathBuf, Vec<usize>),
    Other,
}

fn number(n: i64) -> Json {
    Json::Number(n as f64)
}
fn text(s: &str) -> Json {
    Json::String(s.into())
}
pub(crate) fn id(j: &Json, k: &str) -> Option<i64> {
    j.get(k)?.as_number().map(|v| v as i64)
}
pub(crate) fn string<'a>(j: &'a Json, k: &str) -> &'a str {
    j.get(k).and_then(Json::as_str).unwrap_or_default()
}
pub(crate) fn array<'a>(j: &'a Json, k: &str) -> &'a [Json] {
    j.get(k).and_then(Json::as_array).unwrap_or_default()
}
fn yes(j: &Json, k: &str) -> bool {
    j.get(k).and_then(Json::as_bool) == Some(true)
}
impl DebugState {
    fn log(&mut self, s: impl Into<String>) {
        self.output("console", &s.into());
    }
    fn output(&mut self, category: &str, value: &str) {
        for line in value.lines() {
            if self.console.len() >= 4096 {
                self.console.pop_front();
            }
            self.console
                .push_back((category.into(), line.chars().take(8192).collect()));
            if let Some(offset) = self.offsets.get_mut(&layout::DebugView::Console)
                && *offset > 0
            {
                *offset += 1;
            }
        }
    }
    fn request(&mut self, name: &str, args: Json, q: Query) {
        if let Some(c) = &self.client {
            self.pending.insert(c.request(name, args), q);
        }
    }
    fn invalidate(&mut self) {
        self.generation += 1;
        self.hover = Default::default();
        self.execution = None;
        for (_, result) in &mut self.watches {
            *result = None;
        }
        self.frame = None;
        self.frames.clear();
        self.scopes.clear();
        self.variables.clear();
    }
    fn resumed(&mut self) {
        self.invalidate();
        self.phase = Phase::Running;
    }
    fn supports(&self, key: &str) -> bool {
        self.capabilities.as_ref().is_some_and(|c| yes(c, key))
    }
    fn exceptions(&mut self) {
        let filters = self
            .filters
            .iter()
            .filter(|f| f.2)
            .map(|f| text(&f.0))
            .collect();
        self.request(
            "setExceptionBreakpoints",
            Json::object([("filters", Json::Array(filters))]),
            Query::Other,
        );
    }
    pub(crate) fn control(&mut self, command: &str) {
        let Some(thread) = self.thread else { return };
        if !matches!(
            (self.phase, command),
            (Phase::Paused, "continue" | "next" | "stepIn" | "stepOut") | (Phase::Running, "pause")
        ) {
            return;
        }
        self.request(
            command,
            Json::object([("threadId", number(thread))]),
            Query::Control(self.generation),
        );
    }
    pub(crate) fn stop(&mut self, restart: bool) {
        if self.client.is_some() {
            self.restart = restart;
            self.phase = Phase::Stopping;
            self.invalidate_after_disconnect();
        }
    }
    fn invalidate_after_disconnect(&mut self) {
        if let Some(c) = &self.client {
            c.disconnect(
                self.config
                    .as_ref()
                    .is_some_and(|c| c.request == DebugRequest::Launch),
            );
        }
        self.invalidate();
    }
}
