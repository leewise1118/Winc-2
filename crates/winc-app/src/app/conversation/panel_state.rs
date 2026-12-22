//! Local workspace state. Never persist adapter credentials or clipboard image data.
use super::*;
use crate::app::workspace::agent::Location;
use crate::layout::SidebarView;
use sha2::{Digest, Sha256};
use winc_editor::panes::{Axis, Node, PaneId};

fn number(v: &Json, name: &str) -> Option<f32> {
    match v.get(name)? {
        Json::Number(n) if n.is_finite() => Some(*n as f32),
        _ => None,
    }
}

// The editor restores the document panes. Only recreate the Agent leaf if
// its virtual tab was the sole content of a pane.
fn parent_path(mut node: &Node, pane: PaneId) -> Vec<bool> {
    let mut path = Vec::new();
    while let Node::Split { first, second, .. } = node {
        let right = second.contains(pane);
        path.push(right);
        node = if right { second } else { first };
    }
    path
}

impl App {
    fn agent_panel_path(&self) -> Option<std::path::PathBuf> {
        let root = self.editor.root()?;
        let key = Sha256::digest(root.as_os_str().as_encoded_bytes());
        Some(
            winc_config::config_path()?
                .parent()?
                .join("agent-panels")
                .join(format!("{key:x}.json")),
        )
    }

    pub(in crate::app) fn save_agent_panel(&self) {
        let Some(path) = self.agent_panel_path() else {
            return;
        };
        let c = &self.conversation;
        if c.workspace.as_deref() != self.editor.root() || self.restoring_tabs() {
            return;
        }
        c.archive();
        c.controls.persist_prefs();
        let state = self.agent_panel_state();
        if let Err(e) = winc_config::files::write_private(&path, state.compact()) {
            eprintln!("Winc Agent panel: {e}");
        }
    }

    pub(in crate::app) fn agent_panel_state(&self) -> Json {
        let c = &self.conversation;
        let right = self.sidebar_view_on_right(SidebarView::Agent);
        let side = &self.panels.sidebar;
        let mut map = BTreeMap::new();
        let mode = match side.agent {
            Location::Editor(id) => {
                let panes = &self.editor.panes;
                let pane = panes
                    .others
                    .iter()
                    .find(|p| p.tabs.contains(&id))
                    .map_or(panes.focused, |p| p.id);
                let order = panes.tree.panes();
                let index = order.iter().position(|p| *p == pane).unwrap_or(0);
                map.insert("pane".into(), Json::Number(index as f64));
                map.insert("count".into(), Json::Number(order.len() as f64));
                map.insert("active".into(), Json::Bool(self.agent_in_editor()));
                let mut path = parent_path(&panes.tree, pane);
                let after = path.pop().unwrap_or(false);
                map.insert("after".into(), Json::Bool(after));
                let mut parent = &panes.tree;
                for right in path {
                    if let Node::Split { first, second, .. } = parent {
                        parent = if right { second } else { first };
                    }
                }
                if let Node::Split { axis, share, .. } = parent {
                    map.insert("vertical".into(), Json::Bool(*axis == Axis::Column));
                    map.insert("share".into(), Json::Number(*share as f64));
                }
                "editor"
            }
            Location::Docked(_) if self.sidebar_view_shown(SidebarView::Agent) => "sidebar",
            Location::CollapsedTab(_) => "collapsed",
            _ => "hidden",
        };
        map.insert("mode".into(), Json::String(mode.into()));
        map.insert(
            "activityDetail".into(),
            Json::String(self.agent_sidebar.detail.key().into()),
        );
        map.insert("right".into(), Json::Bool(right));
        map.insert(
            "width".into(),
            Json::Number(if right { side.right_width } else { side.width } as f64),
        );
        map.insert("list".into(), Json::Bool(self.agent_sidebar.open));
        map.insert("archived".into(), Json::Bool(self.agent_sidebar.archived));
        map.insert("draft".into(), Json::String(c.input.text().into()));
        map.insert("follow".into(), Json::Bool(c.controls.follow));
        if let Some(width) = self.agent_sidebar.width {
            map.insert("listWidth".into(), Json::Number(width as f64));
        }
        if let Some(y) = c.transcript.scroll {
            map.insert("scroll".into(), Json::Number(y as f64));
        }
        if let Some(profile) = &c.controls.profile {
            map.insert("profile".into(), Json::String(profile.clone()));
        }
        if let Some(id) = c.session.as_ref().or(c.resume.as_ref())
            && !c.messages.is_empty()
        {
            map.insert("sessionId".into(), Json::String(id.clone()));
        }
        Json::Object(map)
    }

    pub(in crate::app) fn restore_agent_panel(&mut self) {
        let Some(path) = self.agent_panel_path() else {
            return;
        };
        let Some(state) = std::fs::read_to_string(path)
            .ok()
            .and_then(|s| Json::parse(&s))
        else {
            return;
        };
        self.apply_agent_panel(&state);
    }

    pub(in crate::app) fn apply_agent_panel(&mut self, state: &Json) {
        let Some(root) = self.editor.root().map(ToOwned::to_owned) else {
            return;
        };
        let string = |k: &str| state.get(k).and_then(Json::as_str);
        let flag = |k: &str| state.get(k).and_then(Json::as_bool).unwrap_or(false);
        let Some(mode) = string("mode") else { return };
        if self.conversation.workspace.as_ref() == Some(&root) && self.conversation.started {
            return;
        }
        self.agent_sessions.clear();
        self.agent_sidebar = Default::default();
        self.agent_sidebar.detail = Detail::parse(string("activityDetail"));
        let mut c = Conversation::default();
        c.cwd = root.clone();
        c.workspace = Some(root);
        c.input = TextField::multiline();
        c.controls.profile = string("profile").map(String::from);
        if let Some(id) = string("sessionId") {
            c.resume = Some(id.into());
            if let Some(record) = c.records().into_iter().find(|v| c.matches_record(v)) {
                c.browse(&record);
                c.started = false;
            } else {
                c.resume = None;
            }
        }
        c.controls.follow = flag("follow");
        c.input.set_text(string("draft").unwrap_or_default());
        c.input.set_caret(c.input.text().len(), false);
        c.transcript.scroll = number(state, "scroll").map(|v| v.max(0.));
        self.conversation = c;
        self.agent_sidebar.width = number(state, "listWidth");
        let right = flag("right");
        self.config.ui_agent_on_right = Some(right);
        if let Some(width) = number(state, "width") {
            let width = width.clamp(crate::theme::MIN_PANEL_WIDTH, 8192.);
            if right {
                self.panels.sidebar.right_width = width;
            } else {
                self.panels.sidebar.width = width;
            }
        }
        match mode {
            "sidebar" => self.show_agent(),
            "editor" => {
                let before = self.editor.panes.focused;
                let active = self.editor.active().map(|d| d.id);
                let index = number(state, "pane").unwrap_or(0.) as usize;
                let panes = self.editor.panes.tree.panes();
                let missing = number(state, "count").unwrap_or(1.) as usize > panes.len();
                let target = if missing && flag("after") {
                    index.saturating_sub(1)
                } else {
                    index
                };
                if let Some(&pane) = panes.get(target.min(panes.len() - 1)) {
                    self.focus_pane(pane);
                }
                self.agent_to_editor();
                if missing {
                    self.move_to_split(if flag("vertical") {
                        Axis::Column
                    } else {
                        Axis::Row
                    });
                }
                let panes = &mut self.editor.panes;
                let mut path = parent_path(&panes.tree, panes.focused);
                let after = path.pop();
                let mut parent = &mut panes.tree;
                for right in path {
                    if let Node::Split { first, second, .. } = parent {
                        parent = if right { second } else { first };
                    }
                }
                if let Some(share) = number(state, "share")
                    && let Node::Split {
                        first,
                        second,
                        share: ratio,
                        ..
                    } = parent
                {
                    if missing && after != Some(flag("after")) {
                        std::mem::swap(first, second);
                    }
                    *ratio = share.clamp(0.05, 0.95);
                }
                if !flag("active") {
                    self.focus_pane(before);
                    if let Some(i) = active.and_then(|id| self.editor.index_of(id)) {
                        self.activate_tab(i);
                    }
                }
            }
            "collapsed" => {
                self.panels.sidebar.agent = Location::CollapsedTab(Box::new(
                    winc_editor::Document::output(self.editor.allocate_id(), "Agent", ""),
                ))
            }
            _ => {}
        }
        if flag("list") {
            self.show_sessions(flag("archived"));
        }
        self.relayout();
    }
}
