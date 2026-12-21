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
    pub(in crate::app) fn agent_tab_closed(&mut self, id: DocumentId) {
        if matches!(self.panels.sidebar.agent, Location::Editor(open) if open == id) {
            self.conversation.stop();
            self.panels.sidebar.agent = Location::Hidden;
        }
    }
    pub(in crate::app) fn agent_docked(&self) -> bool {
        matches!(self.panels.sidebar.agent, Location::Docked(_))
    }

    pub(crate) fn agent_in_editor(&self) -> bool {
        matches!(self.panels.sidebar.agent, Location::Editor(id)
            if self.editor.active().is_some_and(|doc| doc.id == id))
    }

    pub(in crate::app) fn focus_agent_context_tab(&mut self) -> bool {
        self.focus_agent_tab()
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
            self.conversation.stop();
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
        self.start_agent(false);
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
        let row = Rect::new(area.x, y, area.w, 40.0).intersect(area);
        let button = |offset| Rect::new(row.right() - offset, y + 4., 32.0, 32.0).intersect(row);
        let (move_button, split) = if editor {
            (button(32.0), button(64.0))
        } else {
            (button(64.0), button(32.0))
        };
        (row, move_button, split)
    }

    pub(in crate::app) fn click_agent(&mut self, editor: bool, x: f32, y: f32) {
        let (row, move_button, split) = self.agent_header(editor);
        if row.contains(x, y) && x < row.right() - 64. {
            if x >= row.right() - 120. {
                self.restart_agent(true);
            } else {
                self.set_focus(if editor { Focus::Editor } else { Focus::Agent });
                self.conversation.controls.profile_menu();
                self.show_agent_menu(Rect::new(row.x + 8., row.y, (row.w - 130.).max(0.), row.h));
                self.request_redraw();
            }
            return;
        }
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
            let (log, input, send) = self.agent_parts(editor);
            if let Some((slot, rect)) = self
                .agent_selectors(input)
                .into_iter()
                .enumerate()
                .find(|(_, r)| r.contains(x, y))
            {
                let controls = &mut self.conversation.controls;
                if let Some(key) = controls.primary(slot).map(|s| s.key.clone())
                    && controls.pending.is_none()
                    && !controls.readonly
                    && !self.conversation.failed
                {
                    controls.open_options(&key);
                    self.show_agent_menu(rect);
                }
                return;
            }
            if input.contains(x, y) {
                self.conversation.controls.menu.clear();
                self.conversation.transcript.selection = None;
                self.click_field(x, y);
                self.request_redraw();
                return;
            }
            if log.contains(x, y) && !self.conversation.controls.menu.is_empty() {
                let popup = self.agent_popup(log).inset(5., 5.);
                if !popup.contains(x, y) {
                    self.conversation.controls.menu.clear();
                    self.request_redraw();
                    return;
                }
                let n = self.conversation.controls.page + ((y - popup.y) / 32.) as usize;
                if let Some((_, choice)) = self.conversation.controls.menu.get(n).cloned() {
                    self.agent_choice(choice)
                } else {
                    self.conversation.controls.menu.clear()
                }
                self.request_redraw();
                return;
            }
            if y >= log.y + log.h && y < input.y {
                let index = ((y - log.y - log.h) / 24.) as usize;
                if index < self.conversation.chips.len() {
                    self.conversation.chips.remove(index);
                    self.request_redraw();
                    return;
                }
                let index = index - self.conversation.chips.len();
                if index < self.conversation.extra.len() {
                    self.conversation.extra.remove(index);
                    self.request_redraw();
                    return;
                }
                if let Some((_, choice)) = self
                    .agent_bars()
                    .get(index - self.conversation.extra.len())
                    .cloned()
                {
                    self.agent_choice(choice);
                    self.show_agent_menu(Rect::new(log.x, log.y + log.h, log.w, 24.));
                    return;
                }
            }
            if self.conversation.failed && y >= send.y && x < send.x {
                self.conversation.expanded = !self.conversation.expanded;
                self.request_redraw();
                return;
            }
            if let Some((_, id, index)) = self
                .conversation
                .buttons
                .iter()
                .find(|(r, _, _)| r.contains(x, y))
                .cloned()
            {
                self.agent_link(&id, index);
                self.request_redraw();
                return;
            }
            let t = &mut self.conversation.transcript;
            t.selection = None;
            if log.contains(x, y) {
                if let Some((_, text)) = t.copies.iter().find(|(r, _)| r.contains(x, y)) {
                    let text = text.clone();
                    self.set_clipboard(text, false);
                } else if let Some(at) = t.at(x, y) {
                    if self.agent_text_link(at) {
                        return;
                    }
                    let t = &mut self.conversation.transcript;
                    t.selection = Some((at, at));
                    t.drag = true;
                }
            } else if send.contains(x, y) {
                if self.conversation.approval.is_some() {
                    self.start_agent(true)
                } else if self.conversation.failed {
                    self.restart_agent(false)
                } else {
                    self.agent_submit()
                }
            }
            self.request_redraw();
        }
    }

    pub(in crate::app) fn agent_to_editor(&mut self) {
        self.start_agent(false);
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
