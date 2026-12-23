//! The module list uses the live query while the filter is being edited.
use crate::app::native_debug::{Action, Input, inspect::Action as Inspect};
use crate::app::{App, Focus};
use crate::icons;
use winc_theme::{BUTTON_SMALL, RADIUS_ROW};
use crate::view::{ellipsize, ui_text_small};
use cpui_render::{Color, Font, Frame, Rect};
use winc_i18n::t;

fn cell(app: &App, frame: &mut Frame<'_>, rect: Rect, clip: Rect, value: &str, color: Color) {
    let clip = rect.intersect(clip);
    if clip.w <= 0. || clip.h <= 0. {
        return;
    }
    // Keep both ends of long filenames visible. Hovering still lets the
    // user inspect every character in a path or symbol diagnostic.
    let (x, y) = app.mouse();
    let room = (rect.w - 12.).max(0.);
    if clip.contains(x, y) {
        let width = frame.measure(Font::ui(app.fonts.ui_small), value);
        let fraction = ((x - rect.x - 6.) / room.max(1.)).clamp(0., 1.);
        let offset = (width - room).max(0.) * fraction;
        ui_text_small(frame, app, rect.x + 6. - offset, rect, value, color, clip);
    } else {
        let text = ellipsize(frame, value, app.fonts.ui_small, room);
        ui_text_small(frame, app, rect.x + 6., rect, &text, color, clip);
    }
}
pub(super) fn draw(app: &mut App, frame: &mut Frame<'_>, rect: Rect) {
    if rect.h < 24. || rect.w < 52. {
        return;
    }
    let h = (app.fonts.ui + 11.).max(24.).min(rect.h);
    let bar = rect.inset(6., 0.);
    let refresh = Rect::new(
        bar.right() - BUTTON_SMALL,
        bar.y + (h - BUTTON_SMALL) / 2.,
        BUTTON_SMALL,
        BUTTON_SMALL,
    );
    let field = Rect::new(bar.x, bar.y, refresh.x - bar.x - 4., h);
    let filter = app.native_debug.inspect.filter.clone();
    let value = if filter.is_empty() {
        t!("debug-modules-filter")
    } else {
        &filter
    };
    super::input(app, frame, field, Inspect::Filter, value);
    super::icon_button(
        app,
        frame,
        refresh,
        Action::Inspect(Inspect::RefreshModules),
        icons::refresh,
    );
    let body = Rect::new(bar.x, bar.y + h + 4., bar.w, bar.h - h - 4.);
    if body.h <= 0. {
        return;
    }
    let line = app.fonts.ui_small + 6.;
    let wide = body.w > app.fonts.ui_small * 56.;
    let height = line * if wide { 2. } else { 3. } + 5.;
    let rows = (body.h / height).floor().max(1.) as usize;
    app.native_debug.inspect.module_rows = rows;
    let editing =
        app.focus == Focus::DebugInput && app.native_debug.input == Some(Input::Inspect(Inspect::Filter));
    let pending = app.native_debug.field.text().trim();
    let live = editing && pending != filter;
    let state = &app.native_debug.inspect;
    let query = if live { pending } else { filter.as_str() }.to_lowercase();
    let matches = || state.modules.iter().filter(|m| m.matches(&query));
    let count = matches().count();
    let palette = &app.palette;
    let top = Rect::new(body.x, body.y, body.w, line);
    if count == 0 {
        let msg = if state.module_error.is_empty() {
            t!("debug-modules-empty")
        } else {
            &state.module_error
        };
        cell(app, frame, top, body, msg, palette.text_muted);
        return;
    }
    let skip = if live {
        0
    } else {
        state.module_offset.min(count.saturating_sub(rows))
    };
    for (index, module) in matches().skip(skip).take(rows + 1).enumerate() {
        let y = body.y + height * index as f32;
        if y >= body.y + body.h {
            break;
        }
        let area = Rect::new(body.x, y, body.w, height);
        let (mx, my) = app.mouse();
        if area.intersect(body).contains(mx, my) {
            frame.rect_clipped(area.inset(0., 1.), RADIUS_ROW, palette.hover, body);
        }
        let name_width = if module.symbols.is_empty() {
            body.w
        } else {
            body.w * 0.60
        };
        let name = Rect::new(body.x, y + 2., name_width, line);
        let symbols = Rect::new(body.x + name_width, name.y, body.w - name_width, line);
        let range_width = if wide { body.w * 0.42 } else { body.w };
        let range = Rect::new(body.x, name.y + line, range_width, line);
        let path = if wide {
            Rect::new(body.x + range_width, range.y, body.w - range_width, line)
        } else {
            Rect::new(body.x, range.y + line, body.w, line)
        };
        cell(app, frame, name, body, &module.name, palette.text);
        cell(app, frame, symbols, body, &module.symbols, palette.accent);
        cell(app, frame, range, body, &module.range, palette.text_muted);
        cell(app, frame, path, body, &module.path, palette.text_dim);
    }
    super::scrollbar(
        app,
        frame,
        Rect::new(rect.x, body.y, rect.w, body.h),
        skip,
        rows,
        count,
    );
}
