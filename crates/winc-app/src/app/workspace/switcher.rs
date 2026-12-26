//! Workspace list shared by all editor surfaces. Only path preferences go to disk.
use super::*;
use crate::winc::{Request, WindowKey, WorkspaceEntry};
use std::rc::Rc;
use winc_config::Json;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SessionAction {
    Rename,
    Delete,
    Archive,
    Restore,
    Stop,
    Summarize,
    ContinueSummary,
    SelectForMerge,
}
impl SessionAction {
    pub(crate) fn label(self) -> &'static str {
        use SessionAction::*;
        use winc_i18n::t;
        match self {
            Rename => t!("ws-rename"),
            Delete => t!("ws-delete"),
            Archive => t!("ws-archive"),
            Restore => t!("ws-restore"),
            Stop => t!("ws-stop"),
            Summarize => t!("ws-summarize"),
            ContinueSummary => t!("ws-continue-summary"),
            SelectForMerge => t!("ws-select-merge"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkspaceButton {
    Open,
    Search,
    Archive,
    Fold,
    New,
    Close,
}

pub(crate) const HEIGHT: f32 = 40.0;
pub(crate) const CLOSE_WIDTH: f32 = 28.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Status {
    Idle,
    Unread,
    Running,
    Compacting,
    Failed,
    Waiting,
}

impl Status {
    pub(crate) fn running(self) -> bool {
        matches!(self, Self::Running | Self::Compacting)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SessionRow {
    pub id: u64,
    pub activity_time: u64,
    pub title: String,
    pub status: Status,
    pub unread: bool,
    pub archived: bool,
    pub current: bool,
}

#[derive(Debug, Default)]
pub(crate) struct Preferences {
    order: Vec<PathBuf>,
    folded: Vec<PathBuf>,
    untitled: Vec<WindowKey>,
}

impl Preferences {
    fn load(file: &Path) -> Option<Self> {
        let json = Json::parse(&std::fs::read_to_string(file).ok()?)?;
        let paths = |name| {
            json.get(name)
                .and_then(Json::as_array)
                .unwrap_or_default()
                .iter()
                .filter_map(Json::as_str)
                .map(PathBuf::from)
                .collect()
        };
        Some(Self {
            order: paths("order"),
            folded: paths("folded"),
            ..Default::default()
        })
    }

    fn save(&self, file: &Path) -> std::io::Result<()> {
        let paths = |v: &[PathBuf]| {
            Json::Array(
                v.iter()
                    .filter_map(|p| p.to_str())
                    .map(|s| Json::String(s.to_owned()))
                    .collect(),
            )
        };
        let json = Json::Object(
            [
                ("order".into(), paths(&self.order)),
                ("folded".into(), paths(&self.folded)),
            ]
            .into(),
        );
        winc_config::files::write_private(file, json.compact())
    }

    pub(crate) fn collapsed(&self, entry: &WorkspaceEntry) -> bool {
        match &entry.path {
            Some(path) => self.folded.contains(path),
            None => entry.key.is_some_and(|k| self.untitled.contains(&k)),
        }
    }
}

#[derive(Clone)]
pub(crate) struct Row {
    pub entry: Rc<WorkspaceEntry>,
    pub session: Option<usize>,
}

#[derive(Default)]
pub(crate) struct Panel {
    pub archived: bool,
    pub filter: Option<TextField>,
    pub checkpoint_due: Option<std::time::Instant>,
    pub checkpoint: Option<u64>,
    pub offset: usize,
    pub max: usize,
    pub press: Option<(Row, f32, f32)>,
    pub dragging: bool,
    pub delta: f32,
}

impl App {
    pub(crate) fn workspace_running(&self) -> bool {
        self.link
            .shared
            .live_workspaces
            .borrow()
            .iter()
            .any(|entry| entry.sessions.iter().any(|s| s.status.running()))
    }

    fn preferences_file(&self) -> Option<PathBuf> {
        if self.config.record_recent_folders == Some(false) {
            return None;
        }
        Some(
            self.store
                .state_path
                .as_ref()?
                .parent()?
                .join("workspace-sidebar.json"),
        )
    }

    pub(crate) fn read_workspace_preferences(&self) -> Preferences {
        self.preferences_file()
            .and_then(|p| Preferences::load(&p))
            .unwrap_or_default()
    }

    fn save_workspace_preferences(&mut self) {
        if let Some(file) = self.preferences_file() {
            let result = self.link.shared.workspace_prefs.borrow().save(&file);
            if let Err(error) = result {
                self.flash(error.to_string());
            }
        }
        self.request_redraw();
    }

    pub(super) fn update_workspace_preferences(&mut self, change: &RecentChange) {
        {
            let mut prefs = self.link.shared.workspace_prefs.borrow_mut();
            match change {
                RecentChange::Clear => {
                    prefs.order.clear();
                    prefs.folded.clear();
                }
                RecentChange::Folder(path) => {
                    prefs.order.retain(|p| p != path);
                    prefs.folded.retain(|p| p != path);
                }
                RecentChange::Pin(path, pinned) if !prefs.order.is_empty() => {
                    prefs.order.retain(|p| p != path);
                    if *pinned {
                        prefs.order.insert(0, path.clone());
                    }
                }
                _ => return,
            }
        }
        self.save_workspace_preferences();
    }

    pub(crate) fn workspace_entries(&self) -> Vec<WorkspaceEntry> {
        let mut entries = self.link.shared.live_workspaces.borrow().clone();
        let prefs = self.link.shared.workspace_prefs.borrow();
        entries.sort_by_key(|entry| {
            let rank = entry
                .path
                .as_ref()
                .and_then(|p| prefs.order.iter().position(|v| v == p));
            (
                rank.unwrap_or(usize::MAX),
                !entry
                    .path
                    .as_ref()
                    .is_some_and(|p| self.state.recent_pinned(p)),
            )
        });
        entries
    }

    pub(in crate::app) fn toggle_workspaces(&mut self) {
        let view = winc_layout::SidebarView::Workspaces;
        if self.sidebar_view_shown(view) {
            self.set_sidebar_side(self.sidebar_view_on_right(view), false);
        } else {
            self.show_workspaces();
        }
    }

    pub(in crate::app) fn cycle_workspace(&mut self, forward: bool) {
        let keys: Vec<_> = self
            .workspace_entries()
            .iter()
            .filter_map(|e| e.key)
            .collect();
        if keys.len() < 2 {
            return;
        }
        let Some(i) = keys.iter().position(|k| Some(*k) == self.link.key) else {
            return;
        };
        let step = if forward { 1 } else { keys.len() - 1 };
        self.link
            .shared
            .request(Request::Focus(keys[(i + step) % keys.len()], None));
    }

    pub(in crate::app) fn new_workspace_session(&mut self, key: WindowKey) {
        let entry = self
            .workspace_entries()
            .into_iter()
            .find(|e| e.key == Some(key));
        if let Some(entry) = entry
            && self.link.shared.workspace_prefs.borrow().collapsed(&entry)
        {
            self.fold_workspace(&entry);
        }
        self.panels.sidebar.switcher.archived = false;
        self.close_workspace_filter();
        self.link
            .shared
            .request(Request::WorkspaceSession(key, None));
    }

    pub(in crate::app) fn toggle_workspace_archive(&mut self) {
        let panel = &mut self.panels.sidebar.switcher;
        panel.archived = !panel.archived;
        panel.offset = 0;
        self.request_redraw();
    }

    pub(crate) fn workspace_button_at(
        &self,
        x: f32,
        y: f32,
    ) -> Option<(WorkspaceButton, usize, cpui_render::Rect)> {
        use WorkspaceButton::*;
        use cpui_render::Rect;
        let area = self.layout.workspaces;
        if !area.contains(x, y) {
            return None;
        }
        if y < area.y + HEIGHT {
            for (n, button) in [Open, Archive, Search].into_iter().enumerate() {
                let r = Rect::new(
                    area.right() - (n + 1) as f32 * HEIGHT,
                    area.y,
                    HEIGHT,
                    HEIGHT,
                );
                if r.contains(x, y) {
                    return Some((button, 0, r));
                }
            }
            return None;
        }
        let (i, (r, row)) = self
            .hits
            .workspace_rows
            .iter()
            .enumerate()
            .find(|(_, (r, _))| r.contains(x, y))?;
        if row.session.is_some() || row.entry.key.is_none() {
            return None;
        }
        let (button, left, w) = if x >= r.right() - HEIGHT {
            (New, r.right() - HEIGHT, HEIGHT)
        } else if x >= r.right() - HEIGHT - CLOSE_WIDTH {
            (Close, r.right() - HEIGHT - CLOSE_WIDTH, CLOSE_WIDTH)
        } else if x < r.x + 24. && !row.entry.sessions.is_empty() {
            (Fold, r.x, 24.)
        } else {
            return None;
        };
        Some((button, i, Rect::new(left, r.y, w, r.h)))
    }

    pub(crate) fn show_workspaces(&mut self) {
        let view = winc_layout::SidebarView::Workspaces;
        self.set_sidebar_view(view);
        let right = self.sidebar_view_on_right(view);
        if !self.sidebar_open_side(right) {
            self.set_sidebar_side(right, true);
        }
        if self.focus_in_sidebar() {
            self.set_focus(Focus::Editor);
        }
        self.relayout();
        self.request_redraw();
    }

    pub(crate) fn workspace_query(&self) -> &str {
        self.panels
            .sidebar
            .switcher
            .filter
            .as_ref()
            .map_or("", |f| f.text())
    }

    pub(crate) fn workspace_filter_rect(&self) -> Option<cpui_render::Rect> {
        self.panels.sidebar.switcher.filter.as_ref()?;
        let area = self.layout.workspaces;
        if area.h < HEIGHT + winc_layout::PANEL_FIELD + 8. || area.w < 48. {
            return None;
        }
        Some(cpui_render::Rect::new(
            area.x + 8.,
            area.y + HEIGHT + 4.,
            area.w - 16.,
            winc_layout::PANEL_FIELD,
        ))
    }

    pub(in crate::app) fn open_workspace_filter(&mut self) {
        self.panels
            .sidebar
            .switcher
            .filter
            .get_or_insert_with(TextField::default)
            .select_all();
        self.set_focus(Focus::WorkspaceFilter);
        self.request_redraw();
    }

    pub(in crate::app) fn close_workspace_filter(&mut self) {
        if self.panels.sidebar.switcher.filter.take().is_some() {
            self.panels.sidebar.switcher.offset = 0;
            if self.focus == Focus::WorkspaceFilter {
                self.set_focus(Focus::Editor);
            }
            self.request_redraw();
        }
    }

    pub(in crate::app) fn escape_workspace_filter(&mut self) {
        if self.workspace_query().is_empty() {
            self.close_workspace_filter();
        } else {
            self.edit_field(|f| {
                f.set_text("");
                true
            });
        }
    }

    pub(in crate::app) fn open_first_workspace_match(&mut self) {
        if self.workspace_query().trim().is_empty() {
            return;
        }
        if let Some((key, id)) = self
            .workspace_list()
            .into_iter()
            .find_map(|r| Some((r.entry.key?, r.entry.sessions[r.session?].id)))
        {
            self.link
                .shared
                .request(Request::WorkspaceSession(key, Some(id)));
        }
    }

    pub(crate) fn workspace_list(&self) -> Vec<Row> {
        let mut rows = Vec::new();
        let prefs = self.link.shared.workspace_prefs.borrow();
        let query = self.workspace_query().trim().to_lowercase();
        for item in self.workspace_entries() {
            let entry = Rc::new(item);
            let panel = &self.panels.sidebar.switcher;
            let matches = |s: &SessionRow| {
                s.archived == panel.archived
                    && (query.is_empty() || s.title.to_lowercase().contains(&query))
            };
            if !query.is_empty() && !entry.sessions.iter().any(matches) {
                continue;
            }
            rows.push(Row {
                entry: entry.clone(),
                session: None,
            });
            if !query.is_empty() || !prefs.collapsed(&entry) {
                // Sort display slots only. Mouse and menu targets retain their session IDs.
                let mut slots: Vec<_> = (0..entry.sessions.len())
                    .filter(|&i| matches(&entry.sessions[i]))
                    .collect();
                slots.sort_by_key(|&i| {
                    let s = &entry.sessions[i];
                    (std::cmp::Reverse(s.activity_time), s.id)
                });
                for i in slots {
                    rows.push(Row {
                        entry: entry.clone(),
                        session: Some(i),
                    });
                }
            }
        }
        rows
    }

    pub(crate) fn close_workspace(&mut self) {
        if !self.window.has_siblings && self.editor.workspace.is_some() {
            self.close_folder();
        } else {
            self.request_close_window();
        }
    }

    pub(in crate::app) fn workspace_at(&self, x: f32, y: f32) -> Option<Row> {
        self.hits
            .workspace_rows
            .iter()
            .find(|(r, _)| r.contains(x, y))
            .map(|(_, row)| row.clone())
    }

    fn fold_workspace(&mut self, entry: &WorkspaceEntry) {
        fn toggle<T: PartialEq>(items: &mut Vec<T>, item: T) {
            if let Some(i) = items.iter().position(|v| v == &item) {
                items.remove(i);
            } else {
                items.push(item);
            }
        }
        {
            let mut prefs = self.link.shared.workspace_prefs.borrow_mut();
            if let Some(path) = &entry.path {
                toggle(&mut prefs.folded, path.clone());
            } else if let Some(key) = entry.key {
                toggle(&mut prefs.untitled, key);
            }
        }
        self.save_workspace_preferences();
    }

    pub(in crate::app) fn press_workspace(&mut self, x: f32, y: f32) {
        let area = self.layout.workspaces;
        if y < area.y + HEIGHT {
            match self.workspace_button_at(x, y).map(|hit| hit.0) {
                Some(WorkspaceButton::Open) => self.pick_workspace(),
                Some(WorkspaceButton::Archive) => self.toggle_workspace_archive(),
                Some(WorkspaceButton::Search) if self.panels.sidebar.switcher.filter.is_some() => {
                    self.close_workspace_filter()
                }
                Some(WorkspaceButton::Search) => self.open_workspace_filter(),
                _ => self.panels.sidebar.switcher.offset = 0,
            }
            return;
        }
        if self
            .workspace_filter_rect()
            .is_some_and(|r| r.contains(x, y))
        {
            self.set_focus(Focus::WorkspaceFilter);
            self.click_field(x, y);
            return;
        }
        let Some(row) = self.workspace_at(x, y) else {
            return;
        };
        let entry = &row.entry;
        if let Some(key) = entry.key {
            if let Some(index) = row.session {
                self.link.shared.request(Request::WorkspaceSession(
                    key,
                    Some(entry.sessions[index].id),
                ));
                return;
            }
            if x < area.x + 24.0 && !entry.sessions.is_empty() {
                self.fold_workspace(entry);
                return;
            }
            if x >= area.right() - HEIGHT {
                self.new_workspace_session(key);
                return;
            }
        }
        self.panels.sidebar.switcher.press = Some((row, x, y));
    }

    /// 失焦或丢失松开事件时放弃这次操作，避免后续鼠标移动仍被当成工作区排序。
    pub(in crate::app) fn cancel_workspace_drag(&mut self) {
        let panel = &mut self.panels.sidebar.switcher;
        panel.press = None;
        panel.dragging = false;
    }

    pub(in crate::app) fn release_workspace(&mut self) -> bool {
        let panel = &mut self.panels.sidebar.switcher;
        let Some((row, start_x, _)) = panel.press.take() else {
            return false;
        };
        let dragged = std::mem::take(&mut panel.dragging);
        self.request_redraw();
        let (x, y) = self.mouse();
        let Some(target) = self.workspace_at(x, y) else {
            return true;
        };
        let right = self.layout.workspaces.right() - HEIGHT;
        let close = (right - CLOSE_WIDTH)..right;
        if close.contains(&start_x) {
            if !dragged
                && close.contains(&x)
                && target.session.is_none()
                && row.entry.key == target.entry.key
                && row.entry.path == target.entry.path
                && let Some(key) = row.entry.key
            {
                self.link.shared.request(Request::CloseWorkspace(key));
            }
            return true;
        }
        if dragged {
            if let (Some(from), Some(to)) = (&row.entry.path, &target.entry.path)
                && from != to
            {
                let mut paths: Vec<_> = self
                    .workspace_entries()
                    .into_iter()
                    .filter_map(|e| e.path)
                    .collect();
                if let (Some(a), Some(b)) = (
                    paths.iter().position(|v| v == from),
                    paths.iter().position(|v| v == to),
                ) {
                    let item = paths.remove(a);
                    paths.insert(b, item);
                    self.link.shared.workspace_prefs.borrow_mut().order = paths;
                    self.save_workspace_preferences();
                }
            }
        } else if row.entry.key == target.entry.key && row.entry.path == target.entry.path {
            if let Some(key) = row.entry.key {
                if self.link.key != Some(key) {
                    self.link.shared.request(Request::Focus(key, None));
                }
            } else if let Some(path) = &row.entry.path {
                self.switch_workspace(path);
            }
        }
        true
    }
}
