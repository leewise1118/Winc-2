//! 嵌入底部面板的调试控制条。宽度不足时先收起次要按钮，命中区始终留在面板内。
use crate::app::native_debug::{Action, Phase};
use crate::icons;
use winc_theme::{BUTTON_SMALL, SETTINGS_GLYPH_PAD};
use crate::view::{App, Frame, Rect, center, controls, draw_button};
use cpui_render::Font;
use winc_i18n::t;

pub(super) fn draw(app: &mut App, frame: &mut Frame<'_>, r: Rect) {
    if r.w < 16.0 || r.h < 17.0 {
        return;
    }
    let phase = app.native_debug.phase;
    let paused = phase == Phase::Paused;
    let running = phase == Phase::Running;
    let idle = phase == Phase::Idle;
    let (mx, my) = app.mouse();
    let p = &*app.palette;
    frame.rect_clipped(
        Rect::new(r.x, r.bottom() - 1.0, r.w, 1.0),
        0.0,
        p.separator,
        r,
    );

    // 每个数字是该控件出现所需的最少槽数。选择器至少占一槽；有多余空间时展示名称。
    let compact = r.w < 11.0 * (BUTTON_SMALL + 2.0) + 24.0;
    let pad = if compact { 2.0 } else { 8.0 };
    let gap = if compact { 0.0 } else { 2.0 };
    let size = (if compact { 20.0 } else { BUTTON_SMALL })
        .min(r.h - 1.0)
        .min(r.w - 2.0 * pad);
    let y = r.y + (r.h - 1.0 - size) / 2.0;
    let stride = size + gap;
    let slots = ((r.w - 2.0 * pad + gap) / stride).floor() as usize;
    let controls = [
        (
            if running { "pause" } else { "start" },
            idle || running || paused,
            2,
        ),
        ("next", paused, 6),
        ("stepIn", paused, 7),
        ("stepOut", paused, 8),
        ("restart", !idle, 9),
        ("stop", !idle, 3),
    ];

    let mut x = r.x + pad;
    for (cmd, enabled, required) in controls {
        if slots < required {
            continue;
        }
        if cmd == "restart" && !compact {
            frame.rect_clipped(
                Rect::new(x + 2.0, y + 4.0, 1.0, size - 8.0),
                0.0,
                p.separator,
                r,
            );
            x += 7.0;
        }
        let b = Rect::new(x, y, size, size);
        let hovered = enabled && b.contains(mx, my);
        if enabled {
            draw_button(frame, p, b, r, hovered, false);
            app.hits.native_debug.push((b, Action::Cmd(cmd)));
        }
        let color = if !enabled {
            p.text_dim
        } else if cmd == "stop" {
            p.error
        } else if cmd == "start" && idle {
            p.git_added
        } else if hovered {
            p.text
        } else {
            p.accent
        };
        icons::debug_control(frame, center(b), cmd, color, b);
        x += stride;
    }

    let mut right = r.right() - pad;
    for (action, required) in [
        (Action::Close, 1),
        (Action::LayoutMenu, 5),
        (Action::Cmd("config"), 10),
        (
            if idle {
                Action::Cmd("start")
            } else {
                Action::Configs
            },
            11,
        ),
    ] {
        if slots < required {
            continue;
        }
        let b = Rect::new(right - size, y, size, size);
        let hovered = b.contains(mx, my);
        draw_button(frame, p, b, r, hovered, false);
        let color = if hovered { p.text } else { p.text_muted };
        match action {
            Action::Close => icons::close(frame, center(b), 8.0, color, b),
            Action::LayoutMenu => icons::more(frame, center(b), color, b),
            Action::Cmd("config") => icons::open_file(frame, center(b), color, b),
            _ => icons::plus(frame, center(b), 10.0, color, b),
        }
        app.hits.native_debug.push((b, action));
        right -= stride;
    }
    if slots < 4 {
        return;
    }

    let name = if running || paused {
        app.native_debug.config.as_ref()
    } else {
        app.native_debug.configs.get(app.native_debug.selected)
    }
    .map_or(t!("cmd-group-debug"), |c| c.name.as_str());
    let (status, dot) = match phase {
        Phase::Idle => (t!("debug-phase-idle"), p.text_dim),
        Phase::Launching => (t!("debug-phase-launching"), p.accent),
        Phase::Running => (t!("debug-phase-running"), p.git_added),
        Phase::Paused => (t!("debug-phase-paused"), p.warning),
        Phase::Stopping => (t!("debug-phase-stopping"), p.accent),
    };
    let label = format!("{name} · {status}");
    let marker = 12.0;
    let label_w = frame.measure(Font::ui(app.fonts.ui), &label);
    let width = (label_w + marker + 26.0 + SETTINGS_GLYPH_PAD).min(right - x);
    let selector = Rect::new(right - width, y, width, size);
    let hovered = selector.contains(mx, my);
    let cy = center(selector).1;
    draw_button(frame, p, selector, r, hovered, false);
    if width >= marker + 26.0 + SETTINGS_GLYPH_PAD {
        let value = Rect::new(selector.x + marker, y, width - marker, size);
        controls::popup_value(app, frame, value, &label, false, false, selector);
        frame.rect_clipped(
            Rect::new(selector.x + 6.0, cy - 3.0, 6.0, 6.0),
            3.0,
            dot,
            selector,
        );
    } else {
        icons::up_down(frame, center(selector), dot, selector);
    }
    app.hits.native_debug.push((selector, Action::Configs));
}
