//! Hex and ASCII share the same address, hit target and changed-byte marker.
use crate::app::native_debug::{Action, Input, Phase, inspect::Action as Inspect};
use crate::app::{App, Focus};
use crate::icons;
use winc_theme::{BUTTON_SMALL, RADIUS_ROW};
use crate::view::{controls, ui_baseline, ui_text_small};
use cpui_render::{Font, Frame, Rect};
use winc_i18n::t;

struct Grid {
    columns: usize,
    stacked: bool,
    data_width: f32,
    byte_pitch: f32,
    gap: f32,
    group: usize,
}
impl Grid {
    fn new(width: f32, addr_width: f32, cell: f32, requested: usize, group: usize) -> Self {
        let pitch = cell * 2.55;
        let gap = cell * 0.65;
        let data = |n: usize| (pitch + cell) * n as f32 + gap * ((n - 1) / group) as f32 + cell;
        let stacked = addr_width + data(8) > width;
        let free = if stacked { width } else { width - addr_width };
        let mut columns = requested;
        while columns > 1 && data(columns) > free {
            columns /= 2;
        }
        Self {
            columns,
            stacked,
            data_width: data(columns),
            byte_pitch: pitch,
            gap,
            group,
        }
    }
    fn offset(&self, col: usize) -> f32 {
        self.byte_pitch * col as f32 + self.gap * (col / self.group) as f32
    }
}
fn toolbar(app: &mut App, frame: &mut Frame<'_>, rect: Rect) -> Rect {
    let h = (app.fonts.ui + 11.).max(BUTTON_SMALL).min(rect.h);
    let bar = rect.inset(6., 0.);
    let width = app.native_debug.inspect.width();
    let group = app.native_debug.inspect.group();
    let slot = (frame.measure(Font::ui(app.fonts.ui_small), "32 B") + 12.).max(36.);
    let track_w = (slot * 2.).min(bar.w);
    let stacked = bar.w < track_w + BUTTON_SMALL + 90. && bar.h >= h + BUTTON_SMALL + 4.;
    let track_y = if stacked {
        bar.y + h + 4.
    } else {
        bar.y + (h - BUTTON_SMALL) / 2.
    };
    let track = if stacked {
        Rect::new(bar.right() - track_w, track_y, track_w, BUTTON_SMALL)
    } else {
        // Avoid truncated hit targets in very shallow, narrow splits.
        let w = if bar.w >= track_w + BUTTON_SMALL + 24. {
            track_w
        } else {
            0.
        };
        Rect::new(bar.right() - w, track_y, w, BUTTON_SMALL)
    };
    let refresh_right = if stacked || track.w == 0. {
        bar.right()
    } else {
        track.x - 4.
    };
    let refresh = Rect::new(
        refresh_right - BUTTON_SMALL,
        bar.y + (h - BUTTON_SMALL) / 2.,
        BUTTON_SMALL,
        BUTTON_SMALL,
    );
    let field = Rect::new(bar.x, bar.y, refresh.x - bar.x - 4., h);
    let address = app.native_debug.inspect.address.clone();
    let value = if address.is_empty() {
        t!("debug-memory-address")
    } else {
        &address
    };
    super::input(app, frame, field, Inspect::Address, value);
    super::icon_button(
        app,
        frame,
        refresh,
        Action::Inspect(Inspect::RefreshMemory),
        icons::refresh,
    );
    if track.w > 0. {
        controls::segment_track(
            frame,
            &app.palette,
            track,
            app.palette.sidebar_bg,
            None,
            rect,
        );
        let (mx, my) = app.mouse();
        for (i, (label, action)) in [
            (format!("{width} B"), Inspect::Width),
            (format!("x{group}"), Inspect::Group),
        ]
        .into_iter()
        .enumerate()
        {
            let cell = Rect::new(
                track.x + track.w * i as f32 / 2.,
                track.y,
                track.w / 2.,
                track.h,
            );
            let hot = cell.contains(mx, my);
            crate::view::draw_button(frame, &app.palette, cell.inset(1., 1.), track, hot, false);
            let ink = if hot {
                app.palette.text
            } else {
                app.palette.text_muted
            };
            let label_w = frame.measure(Font::ui(app.fonts.ui_small), &label);
            ui_text_small(
                frame,
                app,
                cell.x + ((cell.w - label_w) / 2.).max(0.),
                cell,
                &label,
                ink,
                cell,
            );
            app.hits.native_debug.push((cell, Action::Inspect(action)));
        }
    }
    let top = field.bottom().max(track.bottom()) + 4.;
    Rect::new(bar.x, top, bar.w, bar.bottom() - top)
}

pub(super) fn draw(app: &mut App, frame: &mut Frame<'_>, rect: Rect) {
    if rect.h < 24.0 || rect.w < 52.0 {
        return;
    }
    let body = toolbar(app, frame, rect);
    if body.h <= 0.0 {
        return;
    }
    let state = &app.native_debug.inspect;
    let msg = if app.native_debug.phase != Phase::Paused {
        t!("debug-memory-paused")
    } else if !state.error.is_empty() {
        &state.error
    } else if state.address.is_empty() {
        t!("debug-memory-address")
    } else {
        ""
    };
    if !msg.is_empty() {
        ui_text_small(
            frame,
            app,
            body.x,
            Rect::new(body.x, body.y, body.w, BUTTON_SMALL.min(body.h)),
            msg,
            app.palette.text_muted,
            body,
        );
        return;
    }
    let Some(page) = state.page.as_ref() else {
        return;
    };
    let Ok(start) = usize::try_from(state.offset - page.start) else {
        return;
    };
    if start >= page.bytes.len() {
        return;
    }
    let size = app.fonts.ui_small;
    let font = Font::mono(size);
    let cell = frame.measure(font, "0").max(1.);
    let address_len = format!(
        "{:#x}",
        page.address.saturating_add(page.bytes.len() as u64)
    )
    .len();
    let addr_width = (address_len + 1) as f32 * cell;
    let grid = Grid::new(body.w, addr_width, cell, state.width(), state.group());
    let row_height = (size + 7.).max(18.);
    let step = if grid.stacked {
        row_height * 2.
    } else {
        row_height
    };
    let rows = (body.h / step).ceil() as usize;
    app.native_debug.inspect.columns = grid.columns;
    app.native_debug.inspect.rows = rows;
    let state = &app.native_debug.inspect;
    let Some(page) = state.page.as_ref() else {
        return;
    };
    let editable = app.native_debug.can_edit_memory();
    let mut editor = None;
    let x = body.x + if grid.stacked { 0. } else { addr_width };
    let ascii = x + grid.data_width - grid.columns as f32 * cell;
    let palette = &app.palette;
    let mouse = app.mouse();
    for (n, chunk) in page.bytes[start..]
        .chunks(grid.columns)
        .take(rows)
        .enumerate()
    {
        let first = start + n * grid.columns;
        let row = Rect::new(body.x, body.y + n as f32 * step, body.w, row_height);
        let band = Rect::new(row.x, row.y, row.w, step);
        if band.intersect(body).contains(mouse.0, mouse.1) {
            frame.rect_clipped(band, RADIUS_ROW, palette.hover, body);
        }
        let addr = format!("{:#x}", page.address + first as u64);
        frame.text(
            font,
            (body.x, ui_baseline(app, row, size)),
            &addr,
            palette.text_dim,
            body,
        );
        let y = if grid.stacked {
            row.y + row_height
        } else {
            row.y
        };
        let baseline = ui_baseline(app, Rect::new(body.x, y, body.w, row_height), size);
        for (col, &byte) in chunk.iter().enumerate() {
            let i = first + col;
            let hex =
                Rect::new(x + grid.offset(col), y, grid.byte_pitch, row_height).intersect(body);
            let glyph = Rect::new(ascii + col as f32 * cell, y, cell, row_height).intersect(body);
            let hovered = hex.contains(mouse.0, mouse.1) || glyph.contains(mouse.0, mouse.1);
            if hovered || page.changed[i] {
                let fill = if hovered {
                    palette.selected
                } else {
                    palette.accent_fill
                };
                frame.rect_clipped(hex, 2., fill, body);
                frame.rect_clipped(glyph, 0., fill, body);
            }
            let color = if page.changed[i] {
                palette.warning
            } else {
                palette.text
            };
            let c = if byte.is_ascii_graphic() || byte == b' ' {
                char::from(byte)
            } else {
                '.'
            };
            let ascii_color = if page.changed[i] || hovered {
                color
            } else {
                palette.text_muted
            };
            frame.text(font, (glyph.x, baseline), &c.to_string(), ascii_color, body);
            if editable {
                let action = Inspect::Byte(state.token(i));
                if app.focus == Focus::DebugInput
                    && app.native_debug.input == Some(Input::Inspect(action.clone()))
                {
                    editor = Some((hex, action, byte));
                    continue;
                }
                app.hits.native_debug.push((hex, Action::Inspect(action.clone())));
                app.hits.native_debug.push((glyph, Action::Inspect(action)));
            }
            frame.text(font, (hex.x, baseline), &format!("{byte:02X}"), color, body);
        }
    }
    // The adapter exposes a finite page, not the extent of target memory.
    let total = page.bytes.len().div_ceil(grid.columns);
    super::scrollbar(
        app,
        frame,
        Rect::new(rect.x, body.y, rect.w, body.h),
        start / grid.columns,
        rows,
        total,
    );
    if let Some((mut rect, action, byte)) = editor {
        rect.w = rect.w.max(5. * cell).min(body.w);
        rect.x = rect.x.min(body.x + body.w - rect.w);
        super::input(app, frame, rect, action, &format!("{byte:02X}"));
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hex_columns_fit_sidebar_and_bottom_at_each_group_size() {
        for group in [1, 2, 4, 8] {
            for requested in [8, 16, 32] {
                for width in [92., 180., 300., 640., 1280.] {
                    let g = Grid::new(width, 140., 7., requested, group);
                    assert!(g.data_width + if g.stacked { 0. } else { 140. } <= width);
                    assert!(g.columns <= requested);
                    assert!(
                        g.offset(g.columns - 1) + g.byte_pitch
                            <= g.data_width - g.columns as f32 * 7.
                    );
                    if width >= 1280. {
                        assert_eq!(g.columns, requested);
                    }
                }
            }
        }
    }
}
