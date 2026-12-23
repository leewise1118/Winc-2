//! Shared drawing and hit testing for all debugger docks.
mod memory;
mod modules;
mod toolbar;
use super::{App, Frame, Rect, fields, ui_text};
use crate::app::Focus;
use crate::app::native_debug::{Action, Input, id, inspect, layout::*, string};

use super::{center, controls, draw_button, draw_card, truncate_end, ui_text_small};
use crate::{
    field::TextField,
    icons,
};
use winc_theme::{BUTTON_SMALL, RADIUS_POPUP};

use DebugView::*;
use cpui_render::{Color, Font};
use winc_i18n::t;
const ROW: f32 = 24.;
const HEADER: f32 = 32.;

fn hover(app: &App, r: Rect) -> bool {
    r.contains(app.mouse().0, app.mouse().1)
}

fn button(
    app: &mut App,
    frame: &mut Frame<'_>,
    rect: Rect,
    label: &str,
    active: bool,
    action: Action,
) {
    if rect.w <= 0. || rect.h <= 0. {
        return;
    }
    let p = &app.palette;
    draw_button(frame, p, rect, rect, hover(app, rect), active);
    let shown = truncate_end(frame, label, app.fonts.ui, (rect.w - 14.).max(0.));
    ui_text(
        frame,
        app,
        rect.x + 7.,
        rect,
        &shown,
        if active { p.accent } else { p.text },
        rect,
    );
    app.hits.native_debug.push((rect, action));
}

fn icon_button(
    app: &mut App,
    frame: &mut Frame<'_>,
    rect: Rect,
    action: Action,
    draw: fn(&mut Frame<'_>, (f32, f32), Color, Rect),
) {
    if rect.w < 1. || rect.h < 1. {
        return;
    }
    let p = &app.palette;
    let hot = hover(app, rect);
    draw_button(frame, p, rect, rect, hot, false);
    draw(
        frame,
        center(rect),
        if hot { p.text } else { p.text_muted },
        rect,
    );
    app.hits.native_debug.push((rect, action));
}

fn scrollbar(
    app: &App,
    frame: &mut Frame<'_>,
    rect: Rect,
    offset: usize,
    visible: usize,
    total: usize,
) {
    if total <= visible || visible == 0 || rect.w < 10. {
        return;
    }
    let unit = rect.h / visible as f32;
    if let Some(thumb) =
        winc_layout::scrollbar_thumb(rect, offset as f32 * unit, total as f32 * unit)
    {
        frame.rect_clipped(
            thumb,
            thumb.w / 2.,
            if hover(app, thumb) {
                app.palette.scrollbar_active
            } else {
                app.palette.scrollbar
            },
            rect,
        );
    }
}

fn input(app: &mut App, frame: &mut Frame<'_>, rect: Rect, action: inspect::Action, value: &str) {
    field(app, frame, rect, Input::Inspect(action), value);
}

fn field(app: &mut App, frame: &mut Frame<'_>, rect: Rect, kind: Input, hint: &str) {
    if rect.w < 4. || rect.h < 4. {
        return;
    }
    let focused = app.native_debug.input.as_ref() == Some(&kind) && app.focus == Focus::DebugInput;
    let inner = rect.inset(1., 1.);
    super::field_box(app, frame, inner, app.palette.sidebar_bg, focused, false);
    let text = inner.inset((inner.w * 0.15).min(7.), 0.);
    if focused {
        let mut field = std::mem::take(&mut app.native_debug.field);
        app.ime.cursor = fields::draw_bar_field(app, frame, text, &mut field, hint, true);
        app.native_debug.field = field;
        app.hits.native_debug.push((rect, Action::None));
    } else {
        fields::draw_bar_field(app, frame, text, &mut TextField::default(), hint, false);
        let action = match kind {
            Input::Inspect(a) => Action::Inspect(a),
            _ => Action::Input(kind),
        };
        app.hits.native_debug.push((rect, action));
    }
}

fn tabs(app: &mut App, frame: &mut Frame<'_>, rect: Rect, g: &DebugPaneGroup) {
    let bar = Rect::new(
        rect.x + 6.,
        rect.y + 3.,
        (rect.w - 12.).max(0.),
        HEADER - 6.,
    );
    let tools = if g.current() == Breakpoints && bar.w >= 150. {
        3. * BUTTON_SMALL + 4.
    } else {
        0.
    };
    let room = (bar.w - tools).max(0.);
    let n = g.tabs.len() as f32;
    let width = g
        .tabs
        .iter()
        .map(|t| frame.measure(Font::ui(app.fonts.ui_small), t.title()) + 22.)
        .fold(0f32, f32::max)
        .min(room / n);
    if g.tabs.len() > 1 && width > 5. {
        let track = Rect::new(bar.x, bar.y, width * n, bar.h);
        let active = Rect::new(bar.x + g.active as f32 * width, bar.y, width, bar.h);
        controls::segment_track(
            frame,
            &app.palette,
            track,
            app.palette.sidebar_bg,
            Some(active.inset(2., 2.)),
            rect,
        );
    }
    for (j, &tab) in g.tabs.iter().enumerate() {
        let r = Rect::new(bar.x + j as f32 * width, bar.y, width, bar.h);
        let on = j == g.active;
        if !on && hover(app, r) && width > 5. {
            draw_button(frame, &app.palette, r.inset(2., 2.), rect, true, false);
        }
        let label = truncate_end(
            frame,
            tab.title(),
            app.fonts.ui_small,
            (width - 10.).max(0.),
        );
        let x = if g.tabs.len() == 1 {
            r.x + 4.
        } else {
            r.x + (width - frame.measure(Font::ui(app.fonts.ui_small), &label)) / 2.
        };
        ui_text_small(
            frame,
            app,
            x,
            r,
            &label,
            if on {
                app.palette.text
            } else {
                app.palette.text_muted
            },
            r,
        );
        app.hits.native_debug.push((r, Action::Tab(tab)));
    }
    if tools > 0. {
        breakpoint_tools(app, frame, bar);
    }
}

fn breakpoint_tools(app: &mut App, frame: &mut Frame<'_>, bar: Rect) {
    let w = BUTTON_SMALL.min(bar.w / 3.);
    let slot = |n: f32| Rect::new(bar.right() - n * w, bar.y, w, bar.h);
    let all = slot(3.);
    let (mut enabled, mut total) = (0usize, 0usize);
    for set in app.editor.all_breakpoints().values() {
        for p in set.iter() {
            total += 1;
            enabled += usize::from(p.enabled);
        }
    }
    let state = (enabled > 0).then_some(enabled == total);
    let p = &app.palette;
    draw_button(frame, p, all, bar, hover(app, all), false);
    icons::checkbox(
        frame,
        center(all),
        state,
        p.accent,
        p.text_dim,
        p.text_on_accent,
        all,
    );
    app.hits.native_debug.push((all, Action::All(false)));
    icon_button(
        app,
        frame,
        slot(2.),
        Action::Cmd("toggle"),
        |f, c, ink, clip| icons::plus(f, c, 10., ink, clip),
    );
    icon_button(app, frame, slot(1.), Action::All(true), icons::trash);
}

pub(super) fn bottom(app: &mut App, frame: &mut Frame<'_>, area: Rect) {
    let h = area.h.min(32.);
    toolbar::draw(app, frame, Rect::new(area.x, area.y, area.w, h));
    dock(
        app,
        frame,
        Rect::new(area.x, area.y + h, area.w, area.h - h),
        DebugDock::BottomPanel,
    );
}
pub(crate) fn dock(app: &mut App, frame: &mut Frame<'_>, area: Rect, d: DebugDock) {
    let horizontal = d == DebugDock::BottomPanel;
    let groups = app.native_debug.layout.groups(d).to_vec();
    let unit = if horizontal { area.w } else { area.h }
        / groups
            .iter()
            .map(|g| g.ratio)
            .sum::<f32>()
            .max(f32::EPSILON);
    let mut start = if horizontal { area.x } else { area.y };
    for (i, g) in groups.iter().enumerate() {
        let span = g.ratio * unit;
        let rect = if horizontal {
            Rect::new(start, area.y, span, area.h)
        } else {
            Rect::new(area.x, start, area.w, span)
        };
        let v = g.current();
        if rect.w > 12. && rect.h >= HEADER {
            app.hits.native_debug.push((rect, Action::Area(v)));
            tabs(app, frame, rect, g);
            let body = Rect::new(rect.x + 2., rect.y + HEADER, rect.w - 4., rect.h - HEADER);
            if body.h >= ROW {
                match v {
                    Memory => memory::draw(app, frame, body),
                    Modules => modules::draw(app, frame, body),
                    Terminal => {
                        app.hits.native_debug.push((body, Action::Terminal));
                        super::terminal::draw_debug_terminal(app, frame, body);
                    }
                    _ => list(app, frame, body, v),
                }
            }
        }
        if let Some(next) = groups.get(i + 1) {
            let line = if horizontal {
                Rect::new(rect.right() - 1., rect.y, 1., rect.h)
            } else {
                Rect::new(rect.x, rect.bottom() - 1., rect.w, 1.)
            };
            frame.surface(line, app.palette.border);
            let grab = if horizontal {
                line.inset(-3., 0.)
            } else {
                line.inset(0., -3.)
            };
            app.hits.native_debug.push((
                grab,
                Action::Splitter(d, i, start, span + next.ratio * unit),
            ));
        }
        start += span;
    }
}
struct Row {
    name: String,
    value: String,
    detail: String,
    action: Action,
    depth: usize,
    branch: Option<bool>,
    checked: Option<bool>,
    active: bool,
}
impl Row {
    fn new(name: impl Into<String>, action: Action) -> Self {
        Self {
            name: name.into(),
            value: String::new(),
            detail: String::new(),
            action,
            depth: 0,
            branch: None,
            checked: None,
            active: false,
        }
    }
}

fn variables(app: &App, rows: &mut Vec<Row>, r: i64, depth: usize) {
    if depth > 24 {
        return;
    }
    if let Some(items) = app.native_debug.variables.get(&r) {
        for item in items {
            if rows.len() >= 10000 {
                break;
            }
            let child = id(item, "variablesReference").unwrap_or(0);
            let name = string(item, "name");
            let value = string(item, "value");
            let mut row = Row::new(
                name,
                Action::Variable(
                    r,
                    name.into(),
                    value.into(),
                    child,
                    string(item, "memoryReference").into(),
                ),
            );
            row.depth = depth;
            row.value = value.into();
            row.detail = string(item, "type").into();
            if child > 0 {
                row.branch = Some(app.native_debug.variables.contains_key(&child));
            }
            rows.push(row);
            if child > 0 {
                variables(app, rows, child, depth + 1);
            }
        }
    }
}

fn draw_row(app: &mut App, frame: &mut Frame<'_>, rect: Rect, row: Row, focused: bool) {
    let rect = rect.inset(5., 0.);
    if rect.w < 12. {
        return;
    }
    let p = &app.palette;
    let hot = hover(app, rect);
    let selected = focused || (row.active && matches!(row.action, Action::Frame(_)));
    draw_button(frame, p, rect, rect, hot, selected);
    let cy = center(rect).1;
    let mut x = rect.x + 5.;
    let mut right = rect.right() - 6.;
    let indent = 12f32.min((rect.w * 0.35) / (row.depth.max(1) as f32));
    for _ in 0..row.depth {
        frame.rect_clipped(
            Rect::new(x + 7., rect.y, 1., rect.h),
            0.,
            p.indent_guide,
            rect,
        );
        x += indent;
    }
    if let Some(checked) = row.checked {
        icons::checkbox(
            frame,
            (x + 7., cy),
            checked.then_some(true),
            p.accent,
            p.text_dim,
            p.text_on_accent,
            rect,
        );
        x += 19.;
        if matches!(row.action, Action::Point(..)) {
            let color = if row.active {
                p.debug_breakpoint
            } else {
                p.debug_breakpoint_disabled
            };
            frame.rect_clipped(Rect::new(x, cy - 3.5, 7., 7.), 3.5, color, rect);
            x += 12.;
        }
    } else if let Action::Frame(i) = row.action {
        let num = format!("#{i}");
        let end = ui_text_small(
            frame,
            app,
            x,
            rect,
            &num,
            if selected { p.accent } else { p.text_dim },
            rect,
        );
        x = (x + 25.).max(end + 5.);
    } else {
        if let Some(open) = row.branch {
            let dir = if open {
                icons::Direction::Down
            } else {
                icons::Direction::Right
            };
            icons::chevron(frame, (x + 7., cy), 7., dir, p.text_muted, rect);
        }
        x += 17.;
    }
    if matches!(row.action, Action::Watch(_)) {
        right -= 19.;
    }
    let room = (right - x).max(0.);
    let detail_room = if row.detail.is_empty() {
        0.
    } else {
        (room * 0.41).min(frame.measure(Font::ui(app.fonts.ui_small), &row.detail) + 8.)
    };
    let primary = (room - detail_room).max(0.);
    let limit = if row.value.is_empty() {
        primary
    } else {
        primary * 0.62
    };
    let label = truncate_end(frame, &row.name, app.fonts.ui, limit);
    let ink = if selected {
        p.accent
    } else if row.checked == Some(false) {
        p.text_dim
    } else {
        p.text
    };
    let end = ui_text(frame, app, x, rect, &label, ink, rect) + 6.;
    if !row.value.is_empty() && end < right - detail_room {
        let value = truncate_end(frame, &row.value, app.fonts.ui, right - detail_room - end);
        ui_text(frame, app, end, rect, &value, p.syntax_number, rect);
    }
    if detail_room > 10. {
        let detail = super::ellipsize(frame, &row.detail, app.fonts.ui_small, detail_room - 6.);
        let dx = right - frame.measure(Font::ui(app.fonts.ui_small), &detail);
        ui_text_small(frame, app, dx, rect, &detail, p.text_dim, rect);
    }
    app.hits.native_debug.push((rect, row.action.clone()));
    match row.action {
        Action::Watch(i) => {
            let r = Rect::new(rect.right() - ROW, rect.y, ROW, ROW).intersect(rect);
            icon_button(
                app,
                frame,
                r,
                Action::RemoveWatch(i),
                |f, c, color, clip| icons::close(f, c, 7., color, clip),
            );
        }
        Action::Point(path, line, _) => app.hits.native_debug.push((
            Rect::new(rect.x, rect.y, 23f32.min(rect.w), ROW),
            Action::Point(path, line, true),
        )),
        _ => {}
    }
}

fn list(app: &mut App, frame: &mut Frame<'_>, mut area: Rect, v: DebugView) {
    if area.w < 16. {
        return;
    }
    let mut rows = Vec::new();
    let d = &app.native_debug;
    let mut selector = None;
    let mut prompt = None;
    match v {
        Frames => {
            let label = t!(
                "debug-thread",
                id = d.thread.map_or_else(|| "—".into(), |i| i.to_string())
            );
            selector = Some((label.to_string(), Action::Threads));
            for (i, f) in d.frames.iter().enumerate() {
                let mut row = Row::new(string(f, "name"), Action::Frame(i));
                row.active = d.frame == id(f, "id");
                let file = f.get("source").map_or("", |s| string(s, "name"));
                if !file.is_empty() {
                    row.detail = format!("{file}:{}", id(f, "line").unwrap_or(0));
                }
                rows.push(row);
            }
        }
        Breakpoints => {
            let mut points: Vec<_> = app.editor.all_breakpoints().into_iter().collect();
            points.sort_by(|a, b| a.0.cmp(&b.0));
            for (path, set) in points {
                for bp in set.iter() {
                    let name = path.file_name().unwrap_or_default().to_string_lossy();
                    let mut row = Row::new(
                        format!("{name}:{}", bp.line + 1),
                        Action::Point(path.clone(), bp.line, false),
                    );
                    row.checked = Some(bp.enabled);
                    row.active = bp.verified;
                    row.detail = bp
                        .condition
                        .as_ref()
                        .or(bp.hit_condition.as_ref())
                        .or(bp.log_message.as_ref())
                        .cloned()
                        .unwrap_or_default();
                    rows.push(row);
                }
            }
            for (i, (_, label, on)) in d.filters.iter().enumerate() {
                let mut row = Row::new(label.as_str(), Action::Filter(i));
                row.checked = Some(*on);
                rows.push(row);
            }
            if area.w < 158. {
                breakpoint_tools(app, frame, Rect::new(area.x, area.y, area.w, ROW));
                area.y += ROW;
                area.h -= ROW;
            }
        }
        Variables => {
            for (i, (name, result)) in d.watches.iter().enumerate() {
                let mut row = Row::new(name.as_str(), Action::Watch(i));
                row.value = result.as_ref().map_or("…", |r| string(r, "result")).into();
                let child = result
                    .as_ref()
                    .and_then(|r| id(r, "variablesReference"))
                    .unwrap_or(0);
                if child > 0 {
                    row.branch = Some(d.variables.contains_key(&child));
                }
                rows.push(row);
                if child > 0 {
                    variables(app, &mut rows, child, 1);
                }
            }
            for scope in &d.scopes {
                let r = id(scope, "variablesReference").unwrap_or(0);
                let mut row = Row::new(string(scope, "name"), Action::Expand(r));
                row.branch = Some(d.variables.contains_key(&r));
                rows.push(row);
                variables(app, &mut rows, r, 1);
            }
            prompt = Some(match (&d.input, app.focus) {
                (Some(k @ Input::Set(..)), Focus::DebugInput) => (k.clone(), t!("debug-set-value")),
                (Some(k @ Input::EditWatch(_)), Focus::DebugInput) => {
                    (k.clone(), t!("debug-watch-expression"))
                }
                _ => (Input::Watch, t!("debug-watch-add")),
            });
        }
        Console => {
            selector = Some((
                if d.expression_mode {
                    t!("debug-evaluate")
                } else {
                    t!("debug-repl")
                }
                .to_string(),
                Action::ChangeContext,
            ));
            prompt = Some((Input::Repl, t!("debug-eval")));
        }
        _ => return,
    }
    if let Some((label, action)) = selector {
        let clear = v == Console && area.w >= 72.;
        let room = area.w - 12. - if clear { BUTTON_SMALL } else { 0. };
        let w = room.min(frame.measure(Font::ui(app.fonts.ui), &label) + 38.);
        let r = Rect::new(area.x + 6., area.y, w, ROW);
        controls::popup_value(app, frame, r, &label, false, hover(app, r), area);
        app.hits.native_debug.push((r, action));
        if clear {
            icon_button(
                app,
                frame,
                Rect::new(area.right() - 6. - BUTTON_SMALL, area.y, BUTTON_SMALL, ROW),
                Action::ClearConsole,
                icons::trash,
            );
        }
        area.y += ROW;
        area.h -= ROW;
    }
    if let Some((kind, hint)) = prompt
        && area.h >= ROW
    {
        let h = area.h.min(ROW + 6.);
        area.h -= h;
        field(
            app,
            frame,
            Rect::new(area.x + 6., area.bottom(), area.w - 12., ROW),
            kind,
            hint,
        );
    }
    let count = (area.h / ROW) as usize;
    let total = if v == Console {
        app.native_debug.console.len()
    } else {
        rows.len()
    };
    let offset = app.native_debug.offsets.entry(v).or_default();
    *offset = (*offset).min(total.saturating_sub(count));
    let start = *offset;
    if v == Console {
        let first = total.saturating_sub(start + count);
        for (i, (category, line)) in app.native_debug.console.iter().skip(first).take(count).enumerate() {
            let rect = Rect::new(area.x, area.y + i as f32 * ROW, area.w, ROW);
            let color = match category.as_str() {
                "stderr" => app.palette.error,
                "result" => app.palette.accent,
                "stdout" => app.palette.text,
                _ => app.palette.text_muted,
            };
            let clip = Rect::new(rect.x + 6., rect.y, (rect.w - 16.).max(0.), rect.h);
            super::mono_label(
                frame,
                app,
                app.fonts.ui_small,
                (rect.x + 8., rect),
                line,
                color,
                clip,
            );
        }
        scrollbar(app, frame, area, first, count, total);
        return;
    }
    let focused = app.focus == Focus::DebugPanel && app.native_debug.panel == Some(v);
    if focused {
        app.native_debug.cursor = app.native_debug.cursor.min(total.saturating_sub(1));
        app.native_debug.current = rows.get(app.native_debug.cursor).map(|row| row.action.clone());
        app.native_debug.row_count = total;
        app.native_debug.visible_rows = count;
    }
    for (i, row) in rows.into_iter().skip(start).take(count).enumerate() {
        let rect = Rect::new(area.x, area.y + i as f32 * ROW, area.w, ROW);
        draw_row(
            app,
            frame,
            rect,
            row,
            focused && start + i == app.native_debug.cursor,
        );
    }
    scrollbar(app, frame, area, start, count, total);
}
pub(super) fn popup(app: &mut App, frame: &mut Frame<'_>) {
    if app.focus == Focus::DebugInput
        && let Some(k @ Input::Point(_, _, kind)) = app.native_debug.input.clone()
    {
        let (x, y) = app.native_debug.point_anchor;
        let win = app.layout.window;
        let w = win.w.min(340.);
        let r = Rect::new(x.min(win.right() - w), y.min(win.bottom() - 30.), w, 30.);
        draw_card(frame, &app.palette, r, RADIUS_POPUP, app.palette.popup_bg);
        field(app, frame, r.inset(4., 3.), k, Input::point_labels()[kind]);
    }
    let Some(mut menu) = app.native_debug.menu.take() else {
        return;
    };
    let win = app.layout.window;
    let (x, y) = menu.position;
    let w = win.w.min(
        if menu
            .items
            .iter()
            .any(|(_, a)| matches!(a, Action::Config(_)))
        {
            380.
        } else {
            228.
        },
    );
    menu.rows = (((win.h - 8.) / ROW).floor() as usize)
        .min(menu.items.len())
        .max(1);
    menu.offset = menu.offset.min(menu.items.len().saturating_sub(menu.rows));
    menu.first_hit = app.hits.native_debug.len();
    let h = ROW * menu.rows as f32 + 8.;
    let x = x.min(win.right() - w).max(win.x);
    let y = y.min(win.bottom() - h).max(win.y);
    let card = Rect::new(x, y, w, h);
    draw_card(frame, &app.palette, card, RADIUS_POPUP, app.palette.popup_bg);
    for (i, (name, a)) in menu
        .items
        .iter()
        .skip(menu.offset)
        .take(menu.rows)
        .enumerate()
    {
        button(
            app,
            frame,
            Rect::new(x + 4., y + 4. + i as f32 * ROW, w - 8., ROW),
            name,
            menu.selected == Some(menu.offset + i),
            a.clone(),
        );
    }
    scrollbar(
        app,
        frame,
        card.inset(1., 4.),
        menu.offset,
        menu.rows,
        menu.items.len(),
    );
    app.native_debug.menu = Some(menu);
}
