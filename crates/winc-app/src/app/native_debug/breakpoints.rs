//! 编辑区断点槽。行号只在调试协议的边界处换算。
use crate::app::App;
use winc_theme::GUTTER_PADDING;
use winc_core::Lines;

impl App {
    /// Shared keys follow the running adapter. Without a session the built-in
    /// debugger is opt-in, and opening the native panel selects its controls.
    pub(in crate::app) fn native_debug_keys(&self) -> bool {
        !self.debugging() && !self.debug_building()
            && (!self.debug_enabled() || self.native_debug.visible
                || self.native_debug.phase != super::Phase::Idle)
    }

    pub(crate) fn toggle_debug_breakpoint(&mut self, line: usize) {
        let Some(doc) = self.editor.active_mut() else {
            return;
        };
        let Some(path) = doc.path.clone() else { return };
        if !doc.shows_text() || line >= doc.text().line_count() {
            return;
        }
        doc.breakpoints_mut().toggle(line);
        self.native_sync_debug_breakpoints(&path);
        self.request_redraw();
    }

    /// 追溯栏右侧的第一格。与折叠箭头相同，软换行时首段滚出视口后固定在顶部。
    pub(in crate::app) fn breakpoint_at(&self, x: f32, y: f32) -> Option<usize> {
        let gutter = self.layout.gutter;
        let top = self.layout.text.y;
        if !self.line_numbers_shown() || !gutter.contains(x, y) || y < top {
            return None;
        }
        let left = gutter.x + self.blame_width();
        if !(left..left + GUTTER_PADDING).contains(&x) {
            return None;
        }
        let doc = self.editor.active()?;
        doc.path.as_ref()?;
        let offset = (y - top) / self.fonts.line_height;
        let row = (f64::from(offset) + doc.scroll_line).floor() as usize;
        if row >= doc.row_count() {
            return None;
        }
        let (line, part) = doc.line_and_part(row);
        (part == 0 || (offset < 1.0 && (doc.row_of(line) as f64) < doc.scroll_line)).then_some(line)
    }
}
