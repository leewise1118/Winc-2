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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentHit {
    Blank,
    Profile,
    Sessions,
    SessionDivider,
    Scrollbar,
    SessionRow(usize),
    SessionMore,
    SessionArchive,
    SessionHistory,
    CloseDrawer,
    GitPreview,
    PatchPreview,
    New,
    Phone,
    Dock,
    Split,
    Selector(usize),
    Input,
    Send,
    Follow,
    Status,
    Suggestion(usize),
    Dismiss,
    Chip(usize),
    Extra(usize),
    Tray(usize),
    Bar(usize),
    Button(usize),
    Copy(usize),
    Link,
    Text,
}

impl App {
    pub(crate) fn agent_scrollbar(&self, log: Rect) -> Option<(Rect, Rect)> {
        let c = &self.conversation;
        if c.expanded
            || c.approval.is_some()
            || !c.controls.menu.is_empty()
            || log.h < 32.
            || log.w < 30.
        {
            return None;
        }
        let track = Rect::new(log.right() - 5., log.y, 11., log.h);
        let t = &c.transcript;
        let thumb = winc_layout::scrollbar_thumb(track, t.top, log.h + t.max)?;
        Some((track, thumb))
    }

    pub(in crate::app) fn drag_agent_scroll(&mut self, editor: bool, y: f32, grab: f32) {
        let log = self.agent_parts(editor).0;
        if let Some((track, thumb)) = self.agent_scrollbar(log) {
            let t = &mut self.conversation.transcript;
            t.top = winc_layout::scroll_for_thumb(track.y, track.h, thumb.h, y, grab, t.max);
            t.scroll = (t.top < t.max).then_some(t.top);
            self.request_redraw();
        }
    }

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

    pub(in crate::app) fn agent_area(&self, editor: bool) -> Rect {
        if !editor {
            return self.sidebar_view_rect(SidebarView::Agent);
        }
        // 对话列两侧各留 8 个逻辑像素，与输入框和消息区的边距一致。
        let width = self.config.ui_agent_editor_width
            .unwrap_or(winc_config::Config::AGENT_EDITOR_WIDTH) as f32 + 2. * 8.;
        let mut area = self.layout.editor;
        if area.w > width {
            area.x += ((area.w - width) * 0.5).round();
            area.w = width;
        }
        area
    }

    pub(crate) fn agent_header(&self, editor: bool) -> (Rect, Rect, Rect) {
        let area = self.agent_area(editor);
        let y = if editor {
            area.y
        } else {
            winc_theme::TOP_BAR_END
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

    pub(crate) fn agent_phone(row: Rect) -> Rect {
        if Self::dsh_available() {
            Rect::new(row.right() - 152., row.y + 5., 30., 30.).intersect(row)
        } else {
            Rect::new(row.x, row.y, 0., 0.)
        }
    }
    fn dsh_available() -> bool {
        cfg!(all(windows, debug_assertions))
            && std::env::var("WINC_MOBILE_LOCAL").as_deref() == Ok("1")
    }
    pub(crate) fn agent_header_actions(&self,row: Rect) -> (Rect, Rect) {
        let start=if self.link.key.is_some(){4.}else{36.};
        (
            Rect::new(row.x + start, row.y + 5., (row.w - start - if Self::dsh_available() { 186. } else { 154. }).clamp(0., 204.), 30.).intersect(row),
            Rect::new(row.right() - 120., row.y + 5., 55., 30.).intersect(row),
        )
    }

    pub(crate) fn agent_navigation(row: Rect) -> (Rect, Rect) {
        (
            Rect::new(row.x + 4., row.y + 5., 30., 30.).intersect(row),
            Rect::new(
                row.right() - if Self::dsh_available() { 184. } else { 152. },
                row.y + 5.,
                30.,
                30.,
            )
            .intersect(row),
        )
    }

    pub(crate) fn session_controls(side: Rect) -> (Rect, Rect, Rect, Rect) {
        let top = Rect::new(side.x, side.y, side.w, 38.).intersect(side);
        let more = Rect::new(top.right() - 36., top.y + 3., 32., 32.).intersect(top);
        let list = Rect::new(side.x, side.y + 38., side.w, (side.h - 76.).max(0.));
        let bottom = Rect::new(side.x, list.y + list.h, side.w, 38.).intersect(side);
        let history = Rect::new(bottom.x, bottom.y, bottom.w * 0.4, bottom.h);
        let archive = Rect::new(history.right(), bottom.y, bottom.w - history.w, bottom.h);
        (more, list, history, archive)
    }

    pub(crate) fn agent_status_rect(input: Rect, send: Rect) -> Rect {
        Rect::new(
            input.x + 67.,
            send.y,
            (send.x - input.x - 72.).max(0.),
            send.h,
        )
    }

    pub(crate) fn agent_options_enabled(&self) -> bool {
        let c = &self.conversation;
        c.controls.pending.is_none() && !c.controls.readonly && !c.failed
    }

    pub(crate) fn agent_send_enabled(&self) -> bool {
        let c = &self.conversation;
        c.failed
            || c.approval.is_some()
            || c.busy
            || (c.session.is_some() && c.has_prompt() && self.agent_options_enabled())
    }

    pub(in crate::app) fn agent_hit(&self, editor: bool, x: f32, y: f32) -> AgentHit {
        use AgentHit::*;
        let (row, dock, split) = self.agent_header(editor);
        if row.contains(x, y) {
            let (profile, new) = self.agent_header_actions(row);
            let (sessions, git) = Self::agent_navigation(row);
            let sessions = if self.link.key.is_some() { Rect::new(0.,0.,0.,0.) } else {sessions};
            return [
                (dock, Dock),
                (split, Split),
                (sessions, Sessions),
                (new, New),
                (Self::agent_phone(row), Phone),
                (profile, Profile),
                (git, GitPreview),
            ]
            .into_iter()
            .find(|(r, _)| r.contains(x, y))
            .map_or(Blank, |(_, h)| h);
        }
        if let Some((side, overlay)) = self.session_panel(editor) {
            if !overlay && (x - side.right()).abs() <= 4. && y >= side.y && y < side.y + side.h {
                return SessionDivider;
            }
            if side.contains(x, y) {
                let (more, list, history, archive) = Self::session_controls(side);
                if more.contains(x, y) {
                    return SessionMore;
                }
                if history.contains(x, y) {
                    return SessionHistory;
                }
                if archive.contains(x, y) && !self.agent_sidebar.archived {
                    return SessionArchive;
                }
                if list.contains(x, y) {
                    let i = ((y - list.y + self.agent_sidebar.scroll) / 38.) as usize;
                    if let Some(&slot) = self.session_order().get(i) {
                        return SessionRow(slot);
                    }
                }
                return Blank;
            }
            if overlay {
                return CloseDrawer;
            }
        }
        let (log, input, send) = self.agent_parts(editor);
        let c = &self.conversation;
        if input.contains(x, y) {
            return Input;
        }
        if send.contains(x, y) {
            return if self.agent_send_enabled() {
                Send
            } else {
                Blank
            };
        }
        if self.agent_follow_rect(input, send).contains(x, y) {
            return Follow;
        }
        if c.failed && Self::agent_status_rect(input, send).contains(x, y) {
            return Status;
        }
        if let Some(i) = c
            .selectors
            .iter()
            .position(|r| r.is_some_and(|r| r.contains(x, y)))
        {
            return if self.agent_options_enabled() && c.controls.primary(i).is_some() {
                Selector(i)
            } else {
                Blank
            };
        }
        if let Some(i) = c.tray.hits.iter().position(|(r, _)| r.contains(x, y)) {
            return Tray(i);
        }
        let dy = y - (log.y + log.h);
        if dy >= 0. && y < input.y && x >= log.x && x < log.right() {
            let i = (dy / 24.) as usize;
            if i < c.chips.len() + c.extra.len() {
                return if dy % 24. >= 23. {
                    Blank
                } else if i < c.chips.len() {
                    Chip(i)
                } else {
                    let index = i - c.chips.len();
                    if c.extra[index] == "@git" && x < log.right() - 28. {
                        PatchPreview
                    } else {
                        Extra(index)
                    }
                };
            }
            let bar = i - c.chips.len() - c.extra.len();
            if bar as f32 * 24. < c.bar_height(self.agent_bottom_bar()) {
                return Bar(bar);
            }
        }
        if self
            .agent_scrollbar(log)
            .is_some_and(|(track, _)| track.contains(x, y))
        {
            return Scrollbar;
        }
        if !log.contains(x, y) {
            return Blank;
        }
        if !c.controls.menu.is_empty() && log.h >= 50. && log.w >= 40. {
            let inner = self.agent_popup(log).inset(5., 5.);
            let i = c.controls.page + ((y - inner.y) / 32.) as usize;
            return if inner.contains(x, y) && i < c.controls.menu.len() {
                Suggestion(i)
            } else {
                Dismiss
            };
        }
        if let Some(i) = c.buttons.iter().position(|(r, ..)| r.contains(x, y)) {
            return Button(i);
        }
        let t = &c.transcript;
        if let Some(i) = t.copies.iter().position(|(r, _)| r.contains(x, y)) {
            return Copy(i);
        }
        if t.links.iter().any(|(r, _)| r.contains(x, y)) {
            return Link;
        }
        if let Some((_, start, _)) = t.hits.iter().find(|(r, ..)| r.contains(x, y)) {
            return if t.path_at(*start, &c.cwd).is_some() {
                Link
            } else {
                Text
            };
        }
        if !c.expanded
            && c.approval.is_none()
            && t.hits.iter().any(|(r, ..)| y >= r.y && y < r.bottom())
        {
            return Text;
        }
        Blank
    }

    pub(in crate::app) fn click_agent(&mut self, editor: bool, x: f32, y: f32) {
        use AgentHit::*;
        let hit = self.agent_hit(editor, x, y);
        if !matches!(hit, Dock | Split | New) {
            self.set_focus(if editor { Focus::Editor } else { Focus::Agent });
        }
        match hit {
            Dock if editor => self.show_agent(),
            Dock => self.agent_to_editor(),
            Split => self.split_agent(),
            New => self.new_parallel(),
            Phone => self.open_dsh(),
            Sessions if self.agent_sidebar.open => self.agent_sidebar.open = false,
            Sessions => self.agent_choice(crate::app::conversation::Choice::Sessions),
            CloseDrawer => self.agent_sidebar.open = false,
            SessionHistory => self.show_sessions(!self.agent_sidebar.archived),
            SessionArchive => self.agent_choice(crate::app::conversation::Choice::Archive),
            SessionMore => {
                if let Some((side, _)) = self.session_panel(editor) {
                    self.session_menu();
                    self.show_agent_menu(Self::session_controls(side).0);
                }
            }
            Scrollbar => {
                if let Some((_, thumb)) = self.agent_scrollbar(self.agent_parts(editor).0) {
                    let on_thumb = (thumb.y..=thumb.bottom()).contains(&y);
                    let grab = if on_thumb { y - thumb.y } else { thumb.h / 2. };
                    self.pointer.drag = Drag::AgentScroll {
                        editor,
                        grab,
                        bottom_bar: self.agent_bottom_bar(),
                    };
                    if !on_thumb {
                        self.drag_agent_scroll(editor, y, grab);
                    }
                }
            }
            SessionDivider => {
                if self.click_count(x, y) == 2 {
                    self.resize_sessions(editor, None);
                } else if let Some((side, false)) = self.session_panel(editor) {
                    self.pointer.drag = Drag::AgentSessions {
                        start_x: x,
                        start_width: side.w,
                        editor,
                    };
                }
            }
            SessionRow(i) => {
                if let Some((_, overlay)) = self.session_panel(editor) {
                    self.select_session_row(i, overlay);
                }
            }
            GitPreview => {
                self.open_combined(None);
                if self.combined_tab().is_some() {
                    self.set_focus(Focus::Editor);
                }
            }
            PatchPreview => self.preview_agent_patch(),
            Profile => {
                self.conversation.controls.profile_menu();
                self.show_agent_menu(self.agent_header_actions(self.agent_header(editor).0).0);
            }
            Selector(i) => {
                let c = &mut self.conversation;
                if let (Some(key), Some(rect)) =
                    (c.controls.primary(i).map(|s| s.key.clone()), c.selectors[i])
                {
                    c.controls.open_options(&key);
                    self.show_agent_menu(rect);
                }
            }
            Input => {
                self.conversation.controls.menu.clear();
                self.conversation.transcript.selection = None;
                let c = &mut self.conversation;
                if let Some(pos) = c.draft_preview.at(x, y, c.input.text()) {
                    c.input.set_caret(pos, self.pointer.modifiers.shift_key());
                    self.reset_blink();
                } else {
                    self.click_field(x, y);
                }
            }
            Dismiss => self.conversation.controls.menu.clear(),
            Suggestion(i) => self.agent_choice(self.conversation.controls.menu[i].1.clone()),
            Chip(i) => {
                self.conversation.chips.remove(i);
            }
            Extra(i) => {
                self.conversation.extra.remove(i);
            }
            Tray(i) => self.click_tray(i),
            Bar(i) => {
                if let Some((_, choice)) = self.agent_bars().get(i).cloned() {
                    let log = self.agent_parts(editor).0;
                    self.agent_choice(choice);
                    self.show_agent_menu(Rect::new(log.x, log.y + log.h, log.w, 24.));
                }
            }
            Follow => self.agent_choice(crate::app::conversation::Choice::Follow),
            Status => self.conversation.expanded = !self.conversation.expanded,
            Button(i) => {
                let (_, id, index) = self.conversation.buttons[i].clone();
                self.agent_link(&id, index);
            }
            Copy(i) => self.set_clipboard(self.conversation.transcript.copies[i].1.clone(), false),
            Link | Text => {
                let t = &mut self.conversation.transcript;
                // A reply may consist entirely of an image with no text hits.
                if let Some(at) = t.at(x, y).or_else(|| {
                    t.links.iter().any(|(r, _)| r.contains(x, y)).then_some(0)
                }) {
                    let url = t
                        .links
                        .iter()
                        .find(|(r, _)| r.contains(x, y))
                        .map(|(_, url)| url.clone())
                        .or_else(|| {
                            let (_, start, _) = t.hits.iter().find(|(r, ..)| r.contains(x, y))?;
                            t.path_at(*start, &self.conversation.cwd).map(Into::into)
                        });
                    t.pressed = Some((x, y, url));
                    t.selection = Some((at, at));
                    self.pointer.drag = Drag::AgentText;
                }
            }
            Send if self.conversation.approval.is_some() => self.start_agent(true),
            Send if self.conversation.failed => self.restart_agent(false),
            Send => self.agent_submit(),
            Blank => self.conversation.transcript.selection = None,
        }
        self.request_redraw();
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
