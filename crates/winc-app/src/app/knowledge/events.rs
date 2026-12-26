//! The journal and its forms own input while visible. The host editor, Agent,
//! Settings, or Terminal keeps its previous focus and selection underneath.
use super::{Action, App, Hub, Page};
use crate::app::{Drag, Hover};
use cpui_render::Rect;
use winc_keymap::Action as Command;
use winit::event::{MouseButton, MouseScrollDelta};
use winit::keyboard::{Key, NamedKey};
use winit::window::CursorIcon;

#[derive(Default, Debug)]
pub(super) struct InputState {
    pressed: Option<Action>,
    thumb: Option<(usize, f32, f32)>,
    reader_delta: f32,
    /// Mouse and pane positions at press, in logical pixels.
    resize_start: (f32, f32),
}

impl Hub {
    fn divider_at(&self, x: f32, y: f32) -> Option<usize> {
        if self.form.is_some()
            || self.choices.is_some()
            || self.assist.is_some()
            || matches!(self.page, None | Some(Page::Reader))
        {
            return None;
        }
        self.pane_dividers
            .iter()
            .position(|r| r.w > 0. && r.contains(x, y))
    }
}

fn hit(k: &Hub, x: f32, y: f32) -> Option<Action> {
    k.hits
        .iter()
        .rev()
        .find(|(r, _)| r.contains(x, y))
        .map(|(_, a)| a.clone())
}

fn area(k: &Hub, x: f32, y: f32) -> usize {
    k.areas.iter().position(|r| r.contains(x, y)).unwrap_or(1)
}

fn scroll(k: &mut Hub, col: usize, dy: f32) {
    k.scroll[col] = (k.scroll[col] + dy).clamp(0., k.max_scroll[col]);
}

fn tab(i: usize, n: usize, backwards: bool) -> usize {
    if n == 0 {
        return 0;
    }
    (i + if backwards { n - 1 } else { 1 }) % n
}

impl App {
    pub(in crate::app) fn cancel_knowledge_drag(&mut self) {
        let k = &mut self.knowledge;
        k.pane_drag = None;
        k.runtime.input.thumb = None;
        k.runtime.input.pressed = None;
    }

    pub(in crate::app) fn knowledge_resize_cursor(&self) -> bool {
        let (x, y) = self.pointer.mouse;
        let k = &self.knowledge;
        self.overlays.alert.is_none()
            && (k.pane_drag.is_some()
                || (k.runtime.input.thumb.is_none()
                    && self.pointer.drag == Drag::None
                    && k.divider_at(x, y).is_some()
                    && thumb_at(k, x, y).is_none()))
    }

    fn knowledge_input_action(&mut self, action: Action) {
        self.ime.clear_preedit();
        self.ime.last_area = None;
        self.pointer.drag = Drag::None;
        self.cancel_knowledge_drag();
        self.knowledge_action(action);
        self.reset_blink();
        self.request_redraw();
    }

    pub(in crate::app) fn knowledge_shortcut(&mut self, command: Command) {
        let action = match command {
            Command::QuickNote => Action::Quick,
            Command::WorkJournal => Action::Page(Page::Log),
            Command::KnowledgeBase => Action::Page(Page::Library),
            Command::KnowledgeSettings => Action::Page(Page::Settings),
            _ => return,
        };
        self.knowledge_input_action(action);
    }

    /// False delegates ordinary text movement/editing to the native field handler.
    pub(in crate::app) fn knowledge_key(&mut self, key: &Key, base: &str, repeat: bool) -> bool {
        if let Some(c) = &mut self.knowledge.choices {
            let end = c.options.len().saturating_sub(1);
            let action = match key {
                Key::Named(NamedKey::Enter | NamedKey::Space) if !repeat => {
                    Some(Action::Choose(c.cursor))
                }
                Key::Named(NamedKey::Escape) if !repeat => Some(Action::DismissChoice),
                _ => {
                    c.cursor = match key {
                        Key::Named(NamedKey::ArrowDown | NamedKey::Tab) => (c.cursor + 1).min(end),
                        Key::Named(NamedKey::ArrowUp) => c.cursor.saturating_sub(1),
                        Key::Named(NamedKey::Home) => 0,
                        Key::Named(NamedKey::End) => end,
                        _ => c.cursor,
                    };
                    None
                }
            };
            if let Some(a) = action {
                self.knowledge_input_action(a);
            }
            self.request_redraw();
            return true;
        }
        let cmd = self.command_held();
        let shift = self.pointer.modifiers.shift_key();
        let k = &self.knowledge;
        if let Some(f) = &k.form {
            // The IME owns Enter, Escape and arrow keys during composition.
            if !self.ime.field_preedit.is_empty() {
                return true;
            }
            match key {
                Key::Named(NamedKey::Escape) if !repeat => {
                    self.knowledge_input_action(Action::Cancel)
                }
                Key::Named(NamedKey::Tab) if !repeat => {
                    let next = tab(f.focus, f.fields.len(), shift);
                    self.knowledge_input_action(Action::Focus(next));
                }
                Key::Named(NamedKey::Enter) => {
                    if !cmd && f.multiline == Some(f.focus) {
                        self.edit_field(|field| field.insert("\n"));
                    } else if !repeat {
                        self.knowledge_input_action(Action::Submit);
                    }
                }
                _ if cmd && base == "s" && !repeat => self.knowledge_input_action(Action::Submit),
                _ => return false,
            }
            return true;
        }
        self.knowledge_page_key(key, base, cmd, repeat);
        true
    }

    fn knowledge_page_key(&mut self, key: &Key, base: &str, cmd: bool, repeat: bool) {
        let k = &self.knowledge;
        let Some(page) = k.page else {
            return;
        };
        if page == Page::Reader {
            let action = match key {
                Key::Named(NamedKey::Escape) => Action::Page(if k.reader_journal {
                    Page::Log
                } else {
                    Page::Article
                }),
                Key::Named(NamedKey::ArrowLeft | NamedKey::ArrowUp | NamedKey::PageUp) => {
                    Action::ReaderPage(-1)
                }
                Key::Named(
                    NamedKey::ArrowRight
                    | NamedKey::ArrowDown
                    | NamedKey::PageDown
                    | NamedKey::Space,
                ) => Action::ReaderPage(1),
                Key::Named(NamedKey::Home) => Action::ReaderPage(-(k.reader_page as i32)),
                Key::Named(NamedKey::End) => {
                    Action::ReaderPage(k.reader_count.saturating_sub(k.reader_page + 1) as i32)
                }
                _ if cmd && matches!(base, "+" | "=") => Action::ReaderSize(1),
                _ if cmd && base == "-" => Action::ReaderSize(-1),
                _ => return,
            };
            self.knowledge_input_action(action);
            return;
        }
        if cmd && !repeat {
            match base {
                "z" => return self.knowledge_input_action(Action::Undo),
                "f" if page == Page::Library => return self.knowledge_input_action(Action::Search),
                "f" if matches!(page, Page::Log | Page::Review | Page::Draft) => {
                    return self.knowledge_input_action(Action::Locate);
                }
                "c" if page == Page::Draft => {
                    return self.knowledge_input_action(Action::CopyDraft);
                }
                _ => {}
            }
        }
        let Key::Named(name) = key else { return };
        let mut col = area(k, self.pointer.mouse.0, self.pointer.mouse.1);
        if k.areas[col].h <= 0. {
            col = 1;
        }
        let action = match name {
            NamedKey::Escape if !repeat => Action::Close,
            NamedKey::ArrowLeft if matches!(page, Page::Log | Page::Review | Page::Draft) => {
                Action::Step(-1)
            }
            NamedKey::ArrowRight if matches!(page, Page::Log | Page::Review | Page::Draft) => {
                Action::Step(1)
            }
            NamedKey::ArrowUp | NamedKey::ArrowDown | NamedKey::Space | NamedKey::Enter
                if page == Page::Log =>
            {
                let ids: Vec<_> = k
                    .activities()
                    .into_iter()
                    .filter(|a| k.matches_filter(a))
                    .map(|a| a.id)
                    .collect();
                if ids.is_empty() {
                    return;
                }
                let current = ids.iter().position(|&id| id == k.activity).unwrap_or(0);
                let index = match name {
                    NamedKey::ArrowDown => (current + 1).min(ids.len() - 1),
                    NamedKey::ArrowUp => current.saturating_sub(1),
                    _ => current,
                };
                let id = ids[index];
                let top = index as f32 * 74. + 4.;
                self.knowledge.scroll[1] =
                    winc_layout::scroll_to_show(k.scroll[1], top, top + 74., k.areas[1].h);
                match name {
                    NamedKey::Space if !repeat => Action::Select(id),
                    NamedKey::Enter if !repeat => Action::Edit(id),
                    _ => Action::Activity(id),
                }
            }
            _ => {
                let distance = match name {
                    NamedKey::Home => -k.max_scroll[col],
                    NamedKey::End => k.max_scroll[col],
                    NamedKey::ArrowUp => -40.,
                    NamedKey::ArrowDown => 40.,
                    NamedKey::PageUp => -k.areas[col].h * 0.9,
                    NamedKey::PageDown | NamedKey::Space => k.areas[col].h * 0.9,
                    _ => return,
                };
                scroll(&mut self.knowledge, col, distance);
                self.request_redraw();
                return;
            }
        };
        self.knowledge_input_action(action);
    }

    pub(in crate::app) fn knowledge_press(&mut self, button: MouseButton) -> bool {
        let (x, y) = self.pointer.mouse;
        let k = &self.knowledge;
        if self.overlays.alert.is_some()
            || (!k.active()
                && (self.modal_open()
                    || self.overlays.has_dialog()
                    || self.settings.open
                    || self.overlays.picker.open))
        {
            return false;
        }
        let action = hit(k, x, y);
        if !k.active() && (action.is_none() || button != MouseButton::Left) {
            return false;
        }
        if button != MouseButton::Left {
            return true;
        }
        self.pointer.deferred_press = None;
        self.pointer.drag = Drag::None;
        self.pointer.control_pressed = None;
        self.cancel_knowledge_drag();
        let k = &self.knowledge;
        if k.page.is_some()
            && k.assist.is_none()
            && k.page != Some(Page::Reader)
            && k.form.is_none()
            && let Some(control) = self.window_control_at(x, y)
        {
            self.pointer.control_pressed = Some(control);
        } else if k.active()
            && let Some((i, h, grab)) = thumb_at(k, x, y)
        {
            self.knowledge.runtime.input.thumb = Some((i, h, grab));
        } else if let Some(side) = k.divider_at(x, y) {
            let k = &mut self.knowledge;
            k.pane_drag = Some(side);
            k.runtime.input.resize_start = (x, k.pane_sizes[side]);
            for (width, actual) in k.pane_widths.iter_mut().zip(k.pane_sizes) {
                if actual > 0. {
                    *width = actual;
                }
            }
            self.update_cursor_icon();
        } else if let Some(Action::Focus(i)) = action {
            self.knowledge_input_action(Action::Focus(i));
            self.click_field(x, y);
        } else {
            self.knowledge.runtime.input.pressed = action;
        }
        self.request_redraw();
        true
    }

    pub(in crate::app) fn knowledge_release(&mut self, button: MouseButton) -> bool {
        let k = &mut self.knowledge;
        if self.overlays.alert.is_some() || (!k.active() && k.runtime.input.pressed.is_none()) {
            return false;
        }
        if button != MouseButton::Left {
            return true;
        }
        let (x, y) = self.pointer.mouse;
        self.pointer.drag = Drag::None;
        if k.pane_drag.take().is_some() {
            self.update_cursor_icon();
            self.request_redraw();
            return true;
        }
        k.runtime.input.thumb = None;
        if let Some(action) = k.runtime.input.pressed.take() {
            if hit(k, x, y) == Some(action.clone()) {
                self.knowledge_input_action(action);
            }
        } else if let Some(control) = self.pointer.control_pressed.take()
            && self.window_control_at(x, y) == Some(control)
        {
            self.press_window_control(control);
        }
        self.request_redraw();
        true
    }

    pub(in crate::app) fn knowledge_motion(&mut self, x: f32, y: f32) -> Option<CursorIcon> {
        let k = &self.knowledge;
        if self.overlays.alert.is_some()
            || (!k.active()
                && (self.modal_open()
                    || self.settings.open
                    || self.overlays.has_dialog()
                    || self.overlays.picker.open
                    || self.pointer.drag != Drag::None))
        {
            return None;
        }
        let action = hit(k, x, y);
        if !k.active() && k.runtime.input.pressed.is_none() && action.is_none() {
            if hit(k, self.pointer.mouse.0, self.pointer.mouse.1).is_some() {
                self.request_redraw();
            }
            return None;
        }
        self.pointer.mouse = (x, y);
        if let Some(side) = k.pane_drag {
            let (start, width) = k.runtime.input.resize_start;
            let (min, max) = k.pane_limits[side];
            if k.pane_dividers[side].w > 0. && max >= min {
                let delta = if side == 0 { x - start } else { start - x };
                self.knowledge.pane_widths[side] = (width + delta).clamp(min, max);
            } else {
                self.cancel_knowledge_drag();
            }
            self.set_hover(Hover::None);
            self.request_redraw();
            return Some(CursorIcon::ColResize);
        }
        if self.knowledge_resize_cursor() {
            self.set_hover(Hover::None);
            self.request_redraw();
            return Some(CursorIcon::ColResize);
        }
        let mut icon = match action {
            Some(Action::Focus(_)) => CursorIcon::Text,
            Some(_) => CursorIcon::Pointer,
            None => CursorIcon::Default,
        };
        let hover = if k.page.is_some() && k.page != Some(Page::Reader) && k.form.is_none() {
            self.window_control_at(x, y)
                .map_or(Hover::None, Hover::WindowControl)
        } else {
            Hover::None
        };
        if let Some((i, h, grab)) = k.runtime.input.thumb {
            let r = k.areas[i];
            self.knowledge.scroll[i] =
                winc_layout::scroll_for_thumb(r.y, r.h, h, y, grab, k.max_scroll[i]);
        } else if self.pointer.drag == Drag::Field
            && let Some(field) = self.focused_field()
        {
            let pos = field.view.position_at_point(x, y);
            field.set_caret(pos, true);
            icon = CursorIcon::Text;
        }
        self.set_hover(hover);
        self.request_redraw();
        Some(icon)
    }

    pub(in crate::app) fn knowledge_wheel(&mut self, delta: MouseScrollDelta) -> bool {
        let k = &mut self.knowledge;
        if k.pane_drag.is_some() {
            return true;
        }
        if !k.active() {
            return false;
        }
        let (x, y) = self.pointer.mouse;
        let dy = match delta {
            MouseScrollDelta::LineDelta(_, lines) => -lines * 48.,
            MouseScrollDelta::PixelDelta(d) => {
                -d.y as f32 / self.frame.renderer.as_ref().map_or(1., |r| r.scale())
            }
        };
        if dy == 0. {
            return true;
        }
        if let Some(c) = &mut k.choices {
            c.cursor = c
                .cursor
                .saturating_add_signed(dy.signum() as isize)
                .min(c.options.len().saturating_sub(1));
            self.request_redraw();
            return true;
        }
        if k.form.is_none() && k.page == Some(Page::Reader) {
            k.runtime.input.reader_delta += dy;
            if k.runtime.input.reader_delta.abs() >= 42. {
                let by = k.runtime.input.reader_delta.signum() as i32;
                k.runtime.input.reader_delta = 0.;
                self.knowledge_input_action(Action::ReaderPage(by));
            }
            return true;
        }
        let col = area(k, x, y);
        if let Some(Action::Focus(index)) = hit(k, x, y)
            && let Some(form) = k.form.as_mut()
            && let Some(field) = form.fields.get_mut(index)
            && field.is_multiline()
        {
            let view = &field.view;
            let rows = view.rows.last().copied().unwrap_or(0) + 1;
            let max = (rows as f32 * view.line_height - view.area.h).max(0.);
            let next = (view.scroll + dy).clamp(0., max);
            if (next - view.scroll).abs() > 0.1 {
                field.view.scroll = next;
                self.request_redraw();
                return true;
            }
        }
        scroll(k, col, dy);
        self.request_redraw();
        true
    }
}

fn thumb_at(k: &Hub, x: f32, y: f32) -> Option<(usize, f32, f32)> {
    for (i, r) in k.areas.iter().enumerate() {
        let track = Rect::new(r.right() - 5., r.y, 4., r.h);
        if let Some(t) = winc_layout::scrollbar_thumb(track, k.scroll[i], r.h + k.max_scroll[i])
            && t.contains(x, y)
        {
            return Some((i, t.h, y - t.y));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Focus;
    use winc_keymap::{Custom, Os, Preset, parse_spec};
    use winit::event::Ime;

    fn app() -> App {
        let mut editor = winc_editor::Editor::default();
        editor.new_untitled();
        let mut app = App::for_test(editor, winc_config::Config::default());
        app.set_focus(Focus::Editor);
        app.run(winc_editor::Command::Insert("fn fixture() {}".into()));
        app.run(winc_editor::Command::SelectAll);
        app
    }

    fn press(app: &mut App, name: NamedKey) {
        assert!(app.knowledge_key(&Key::Named(name), "", false));
    }

    #[test]
    fn quick_note_shortcut_ime_and_enter_never_edit_the_underlying_document() {
        let mut app = app();
        let before = app.editor.active().unwrap().revision;
        let table = Custom::default().apply(Preset::default(), Os::Windows);
        let stroke = parse_spec("ctrl+alt+m").unwrap().0;
        assert!(app.knowledge_stroke(&table, stroke, false));
        assert!(app.takes_text());
        app.on_ime(Ime::Preedit("fuce".into(), Some((4, 4))));
        press(&mut app, NamedKey::Enter);
        assert_eq!(app.knowledge.form.as_ref().unwrap().text(0), "");
        assert_eq!(app.ime.field_preedit, "fuce");
        app.on_ime(Ime::Commit("复测 CAD-12".into()));
        assert_eq!(
            app.knowledge_store().unwrap().load().unwrap().drafts["@window"].text,
            "复测 CAD-12"
        );
        press(&mut app, NamedKey::Enter);
        assert!(!app.knowledge.active());
        assert_eq!(app.focus, Focus::Editor);
        let s = app.knowledge_store().unwrap().load().unwrap();
        assert_eq!(s.activities.len(), 1);
        assert_eq!(s.activities[0].text, "复测 CAD-12");
        assert!(s.drafts.is_empty());
        assert_eq!(app.editor.active().unwrap().revision, before);
        assert_eq!(
            app.editor
                .active()
                .unwrap()
                .text()
                .rope()
                .unwrap()
                .to_string(),
            "fn fixture() {}"
        );
    }

    #[test]
    fn custom_shortcut_handles_paste_undo_and_restores_suspended_input() {
        let mut app = app();
        let revision = app.editor.active().unwrap().revision;
        let mut keymap = Custom::default();
        let custom = parse_spec("ctrl+alt+q").unwrap();
        keymap.set(Command::QuickNote, vec![custom]);
        let table = keymap.apply(Preset::default(), Os::Windows);
        let original = parse_spec("ctrl+alt+m").unwrap().0;
        assert!(!app.knowledge_stroke(&table, original, false));
        app.knowledge_action(Action::Page(Page::Library));
        app.knowledge_action(Action::Search);
        app.on_ime(Ime::Commit("性能测试".into()));
        assert!(app.knowledge_stroke(&table, custom.0, false));
        app.set_clipboard("工作草稿".into(), false);
        assert!(app.run_field_action(Command::Paste));
        assert_eq!(app.knowledge.form.as_ref().unwrap().text(0), "工作草稿");
        assert!(app.run_field_action(Command::Undo));
        assert_eq!(app.knowledge.form.as_ref().unwrap().text(0), "");
        assert!(app.run_field_action(Command::Redo));
        press(&mut app, NamedKey::Tab);
        assert_eq!(app.knowledge.form.as_ref().unwrap().focus, 1);
        press(&mut app, NamedKey::Escape);
        let restored = app.knowledge.form.as_ref().unwrap();
        assert_eq!(restored.action, Action::Search);
        assert_eq!(restored.text(0), "性能测试");
        press(&mut app, NamedKey::Escape);
        assert_eq!(app.knowledge.page, Some(Page::Library));
        assert!(!app.takes_text());
        app.on_ime(Ime::Commit("不应进入编辑器".into()));
        assert!(app.run_field_action(Command::Paste));
        press(&mut app, NamedKey::Escape);
        assert!(!app.knowledge.active());
        assert!(app.knowledge_stroke(&table, custom.0, false));
        assert_eq!(app.knowledge.form.as_ref().unwrap().text(0), "工作草稿");
        assert_eq!(app.editor.active().unwrap().revision, revision);
    }

    #[test]
    fn page_click_wheel_and_reader_keys_stay_in_the_journal() {
        let mut app = app();
        let rect = Rect::new(0., 0., 220., 110.);
        app.knowledge.hits = vec![(rect, Action::Page(Page::Log))];
        app.pointer.mouse = (100., 50.);
        app.on_mouse_down(MouseButton::Left);
        app.on_mouse_up(MouseButton::Left);
        assert_eq!(app.knowledge.page, Some(Page::Log));
        app.knowledge.areas[1] = rect;
        app.knowledge.max_scroll[1] = 200.;
        app.on_wheel(MouseScrollDelta::LineDelta(0., -1.));
        assert_eq!(app.knowledge.scroll, [0., 48., 0.]);
        app.knowledge_action(Action::JournalReader);
        app.knowledge.reader_count = 7;
        press(&mut app, NamedKey::PageDown);
        assert_eq!(app.knowledge.reader_page, 1);
        press(&mut app, NamedKey::End);
        assert_eq!(app.knowledge.reader_page, 6);
        press(&mut app, NamedKey::Escape);
        assert_eq!(app.knowledge.page, Some(Page::Log));
    }
    #[test]
    fn field_navigation_wraps_and_topmost_hit_wins() {
        assert_eq!(tab(0, 3, true), 2);
        assert_eq!(tab(2, 3, false), 0);
        let mut k = Hub::default();
        let r = Rect::new(0., 0., 60., 60.);
        k.hits = vec![(r, Action::Activity(9)), (r, Action::Select(9))];
        assert_eq!(hit(&k, 5., 5.), Some(Action::Select(9)));
        assert_eq!(hit(&k, 90., 5.), None);
        k.max_scroll = [60., 80., 100.];
        scroll(&mut k, 2, 200.);
        assert_eq!(k.scroll, [0., 0., 100.]);
        scroll(&mut k, 2, -105.);
        assert_eq!(k.scroll, [0.; 3]);
    }
}
