//! The panel owns a single virtual document, parked here while docked.
use super::*;
use winc_editor::{Document, panes::Axis};

#[derive(Default)]
pub(in crate::app) enum Location {
    #[default]
    Hidden,
    Docked(Box<Document>),
    CollapsedTab(Box<Document>),
    Editor(DocumentId),
}

impl App {
    pub(in crate::app) fn agent_docked(&self) -> bool {
        matches!(self.panels.sidebar.agent, Location::Docked(_))
    }

    pub(crate) fn agent_in_editor(&self) -> bool {
        matches!(self.panels.sidebar.agent, Location::Editor(id)
            if self.editor.active().is_some_and(|doc| doc.id == id))
    }

    fn focus_agent_tab(&mut self) -> bool {
        let Location::Editor(id) = self.panels.sidebar.agent else {
            return false;
        };
        if let Some(pane) = self
            .editor
            .panes
            .others
            .iter()
            .find(|p| p.tabs.contains(&id))
        {
            self.focus_pane(pane.id);
        }
        let Some(index) = self.editor.index_of(id) else {
            return false;
        };
        self.activate_tab(index);
        true
    }

    pub(in crate::app) fn toggle_agent(&mut self) {
        let right = self.sidebar_view_on_right(SidebarView::Agent);
        if self.agent_in_editor() && self.focus == Focus::Editor {
            self.park_agent();
            if let Location::Docked(doc) = std::mem::take(&mut self.panels.sidebar.agent) {
                self.panels.sidebar.agent = Location::CollapsedTab(doc);
            }
            self.set_focus(Focus::Editor);
            self.relayout();
            self.request_redraw();
        } else if matches!(self.panels.sidebar.agent, Location::CollapsedTab(_)) {
            self.agent_to_editor();
        } else if self.focus == Focus::Agent && self.sidebar_open_side(right) {
            self.set_sidebar_side(right, false);
            self.set_focus(Focus::Editor);
        } else if !self.focus_agent_tab() {
            self.show_agent();
        }
    }

    pub(in crate::app) fn show_agent(&mut self) {
        self.park_agent();
        self.set_sidebar_view(SidebarView::Agent);
        self.set_sidebar_side(self.sidebar_view_on_right(SidebarView::Agent), true);
        self.set_focus(Focus::Agent);
        self.relayout();
        self.request_redraw();
    }

    fn park_agent(&mut self) {
        if self.agent_docked() {
            return;
        }
        // Transfer ownership directly, bypassing tab close requests and their lifecycle hooks.
        let doc = match std::mem::take(&mut self.panels.sidebar.agent) {
            Location::CollapsedTab(doc) => Some(*doc),
            Location::Editor(id) => self.editor.close_everywhere(id),
            _ => None,
        }
        .unwrap_or_else(|| Document::output(self.editor.allocate_id(), "Agent", ""));
        self.panels.sidebar.agent = Location::Docked(Box::new(doc));
        self.drop_empty_pane();
        self.forget_closed_panes();
    }

    pub(crate) fn agent_header(&self, editor: bool) -> (Rect, Rect, Rect) {
        let area = if editor {
            self.layout.editor
        } else {
            self.sidebar_view_rect(SidebarView::Agent)
        };
        let y = if editor {
            area.y
        } else {
            crate::theme::TOP_BAR_END
        };
        let row = Rect::new(area.x, y, area.w, 32.0).intersect(area);
        let button = |offset| Rect::new(row.right() - offset, y, 32.0, 32.0).intersect(row);
        let (move_button, split) = if editor {
            (button(32.0), button(64.0))
        } else {
            (button(64.0), button(32.0))
        };
        (row, move_button, split)
    }

    pub(in crate::app) fn click_agent(&mut self, editor: bool, x: f32, y: f32) {
        let (_, move_button, split) = self.agent_header(editor);
        if move_button.contains(x, y) {
            if editor {
                self.show_agent();
            } else {
                self.agent_to_editor();
            }
        } else if split.contains(x, y) {
            self.split_agent();
        } else {
            self.set_focus(if editor { Focus::Editor } else { Focus::Agent });
        }
    }

    pub(in crate::app) fn agent_to_editor(&mut self) {
        if self.focus_agent_tab() {
            return;
        }
        self.park_agent();
        let Location::Docked(doc) = std::mem::take(&mut self.panels.sidebar.agent) else {
            unreachable!()
        };
        self.panels.sidebar.agent = Location::Editor(doc.id);
        if self.panels.sidebar.view == SidebarView::Agent {
            self.panels.sidebar.view = SidebarView::Files;
        }
        self.panels.sidebar.view_slide = None;
        let index = self.editor.insert_document(*doc);
        self.activate_tab(index);
        self.relayout();
        self.request_redraw();
    }

    pub(in crate::app) fn split_agent(&mut self) {
        self.agent_to_editor();
        self.move_to_split(Axis::Row);
    }
}
