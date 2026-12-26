//! Compare pending text without creating editor documents or enabling Git actions.
use super::*;
use winc_core::diff::{line_hunks, lines};

impl Ui<'_, '_> {
    pub(super) fn compare(&mut self, x: f32, mut y: f32, width: f32, old: &str, new: &str) -> f32 {
        let cols = [lines(old), lines(new)];
        let changed = line_hunks(old, new);
        let mut cursor = [0, 0];
        let split = width >= 460.;
        let w = if split { (width - 4.) / 2. } else { width };
        let p = self.p;
        if split {
            self.text(x + 8., y + 16., w - 12., "当前版本", p.text_muted);
            self.text(x + w + 12., y + 16., w - 12., "待审核版本", p.accent);
        } else {
            self.text(
                x + 8.,
                y + 16.,
                w - 12.,
                "−  当前版本      +  待审核版本",
                p.text_muted,
            );
        }
        self.rule(x, y + 32., width);
        y += 36.;
        let top = y;
        let font = Font::ui(self.a.fonts.ui);
        let mut paint = |before: Option<usize>, after: Option<usize>, edited: bool| {
            let mut end = y;
            for (side, line) in [before, after].into_iter().enumerate() {
                let Some(index) = line else { continue };
                if side == 1 && !split && !edited {
                    continue;
                }
                let left = x + if split { (w + 4.) * side as f32 } else { 0. };
                let text = cols[side][index].trim_end_matches(['\r', '\n']);
                let parts =
                    winc_layout::wrap_text(text, (w - 52.).max(16.), |s| self.f.measure(font, s));
                let h = parts.len() as f32 * 23. + 5.;
                let shade = if side == 0 {
                    &p.diff_deleted
                } else {
                    &p.diff_added
                };
                if edited {
                    self.fill(Rect::new(left, y, w, h), 0., shade.line);
                    self.fill(Rect::new(left, y, 2., h), 0., shade.mark);
                }
                let sign = if !edited {
                    ""
                } else if side == 0 {
                    "−"
                } else {
                    "+"
                };
                self.small(
                    left + 6.,
                    y + 14.,
                    34.,
                    &format!("{sign}{}", index + 1),
                    p.text_muted,
                );
                for (n, line) in parts.into_iter().enumerate() {
                    self.text(left + 42., y + 14. + n as f32 * 23., w - 48., line, p.text);
                }
                end = end.max(y + h);
                if !split {
                    y = end;
                }
            }
            y = end;
        };
        for hunk in changed {
            while cursor[0] < hunk.old.start {
                paint(Some(cursor[0]), Some(cursor[1]), false);
                cursor = [cursor[0] + 1, cursor[1] + 1];
            }
            for n in 0..hunk.old.len().max(hunk.new.len()) {
                paint(
                    (n < hunk.old.len()).then_some(hunk.old.start + n),
                    (n < hunk.new.len()).then_some(hunk.new.start + n),
                    true,
                );
            }
            cursor = [hunk.old.end, hunk.new.end];
        }
        while cursor[0] < cols[0].len() && cursor[1] < cols[1].len() {
            paint(Some(cursor[0]), Some(cursor[1]), false);
            cursor = [cursor[0] + 1, cursor[1] + 1];
        }
        if split {
            self.fill(Rect::new(x + w + 1., top, 1., y - top), 0., p.border);
        }
        self.rule(x, y + 4., width);
        y + 16.
    }
}
