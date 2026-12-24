//! Agent panel chrome, composer and session option menus.
use super::*;
mod tray;

pub(super) fn draw_agent(app: &mut App, frame: &mut Frame<'_>, editor: bool) {
    app.start_agent(false);
    if app.agent_focused() {
        app.agent_suggestions()
    }
    let width = app.agent_parts(editor).1.w - 22.;
    let mut preview = std::mem::take(&mut app.conversation.draft_preview);
    preview.prepare(app, frame, width);
    let focused = app.agent_focused() && !app.showing_background_pane();
    let mut field = std::mem::take(&mut app.conversation.input);
    let size = crate::app::preview::markdown::laid::body_size(app);
    let mut wrap = fields::wrap_area_with_font(
        app,
        frame,
        width.max(1.),
        &mut field,
        focused,
        Some(Font::new(winc_theme::PROSE_FONT, size)),
        (size * 1.5).round(),
    );
    preview.inline(&mut wrap, &field, focused);
    preview.source_extra = (wrap.lines().min(6) as f32 * wrap.line_height - 42.).max(0.);
    app.conversation.input = field;
    app.conversation.draft_preview = preview;
    let (log, input, send) = app.agent_parts(editor);
    let (row, dock, split) = app.agent_header(editor);
    header(app, frame, row, dock, split, editor);
    let now = std::time::Instant::now();
    let background_pulse = app.session_panel(editor).is_some()
        && !app.agent_sidebar.archived
        && app.agent_sessions.iter().any(|c| c.show_pulse());
    let pulse = (app.conversation.show_pulse() || background_pulse) && app.animations_on();
    // Only a painted panel schedules another tick. Do not force full-rate redraws.
    app.conversation.transcript.pulse_due =
        pulse.then(|| now + std::time::Duration::from_millis(100));
    composer(app, frame, input, send, wrap, focused);
    let c = &app.conversation;
    let mut y = log.y + log.h;
    for (name, patch) in c
        .chips
        .iter()
        .map(|chip| (chip.label(), false))
        .chain(c.extra.iter().map(|s| {
            if s == "@git" {
                ("@git · Git Diff".into(), true)
            } else {
                (format!("{s} ×"), false)
            }
        }))
    {
        let r = Rect::new(log.x, y, log.w, 23.);
        frame.rect_clipped(r.inset(0., 1.), 6., app.palette.tab_fill, r);
        ui_text(frame, app, r.x + 8., r, &name, app.palette.accent, r);
        if patch {
            icons::close(
                frame,
                (r.right() - 14., center(r).1),
                10.,
                app.palette.text_muted,
                r,
            );
        }
        y += 24.;
    }
    for (title, _) in app.agent_bars() {
        let r = Rect::new(log.x, y, log.w, 24.);
        ui_text(frame, app, r.x + 6., r, &title, app.palette.accent, r);
        y += 24.;
    }
    if c.messages.is_empty() && !c.expanded && c.approval.is_none() && log.h > 140. {
        let p = &app.palette;
        let mid = log.y + log.h * 0.42;
        let badge = Rect::new(log.x + log.w / 2. - 18., mid - 46., 36., 36.);
        frame.rect_clipped(badge, 12., p.tab_fill, log);
        icons::sparkle(frame, center(badge), p.accent, log);
        for (offset, text, color) in [
            (0., t!("workspace-agent-welcome"), p.text),
            (24., t!("workspace-agent-hint"), p.text_muted),
        ] {
            let r = Rect::new(log.x, mid + offset, log.w, 22.);
            let width = frame.measure(Font::ui(app.fonts.ui), text);
            ui_text(
                frame,
                app,
                r.x + ((r.w - width) / 2.).max(0.),
                r,
                text,
                color,
                log,
            );
        }
    }
    app.with_agent_pictures(|app| transcript::draw(app, frame, log));
    tray::draw(app, frame, log, input);
    if let Some((track, thumb)) = app.agent_scrollbar(log) {
        let (x, y) = app.mouse();
        let color = if track.contains(x, y) {
            app.palette.scrollbar_active
        } else {
            app.palette.scrollbar
        };
        frame.rounded(thumb, 3., color);
    }
    suggestions(app, frame, log);
    if let Some((side, overlay)) = app.session_panel(editor) {
        if overlay {
            let rail = Rect::new(side.right(), side.y, row.right() - side.right(), side.h);
            let (x, y) = app.mouse();
            let p = &app.palette;
            frame.rect_clipped(rail, 0., p.sidebar_bg, rail);
            draw_button(frame, p, rail, rail, rail.contains(x, y), false);
            icons::chevron(
                frame,
                center(rail),
                10.,
                icons::Direction::Left,
                p.text_muted,
                rail,
            );
        }
        app.agent_sidebar.scroll = app.agent_sidebar.scroll.min(app.session_scroll_max(side));
        sessions(app, frame, side);
    }
}

fn header(app: &App, frame: &mut Frame<'_>, row: Rect, dock: Rect, split: Rect, editor: bool) {
    let p = &app.palette;
    let mouse = app.mouse();
    let (profile, new) = app.agent_header_actions(row);
    let (sessions, git) = App::agent_navigation(row);
    if app.link.key.is_none() {
        draw_button(
            frame,
            p,
            sessions,
            row,
            sessions.contains(mouse.0, mouse.1),
            app.agent_sidebar.open,
        );
        icons::sidebar(
            frame,
            center(sessions),
            app.agent_sidebar.open,
            p.text_muted,
            sessions,
        );
        let bg_badge = if app
            .agent_sessions
            .iter()
            .any(|c| c.waiting_permission())
        {
            Some(p.warning)
        } else if app.agent_sessions.iter().any(|c| c.show_pulse()) {
            Some(p.accent)
        } else {
            None
        };
        if let Some(color) = bg_badge {
            frame.rect_clipped(
                Rect::new(sessions.right() - 8., sessions.y + 4., 6., 6.),
                3.,
                color,
                sessions,
            );
        }
    }
    draw_button(frame, p, git, row, git.contains(mouse.0, mouse.1), false);
    icons::compare(frame, center(git), p.text_muted, git);
    let phone = App::agent_phone(row);
    if phone.w >= 24. {
        let online = app.conversation.dsh_online();
        let color = if online {
            p.git_added
        } else if app.conversation.dsh_enabled() {
            p.accent
        } else {
            p.text_muted
        };
        draw_button(
            frame,
            p,
            phone,
            row,
            phone.contains(mouse.0, mouse.1),
            false,
        );
        if online {
            frame.rect_clipped(phone.inset(1., 1.), 7., color.alpha(0.16), row);
        }
        let (x, y) = center(phone);
        frame.stroke_rounded(
            Rect::new(x - 5.5, y - 9., 11., 18.),
            2.5,
            cpui_render::StrokeStyle::new(1.6),
            color,
            phone,
        );
        frame.rect_clipped(Rect::new(x - 2., y + 5.5, 4., 1.5), 0.75, color, phone);
        if online {
            frame.rect_clipped(Rect::new(x + 3., y - 12., 10., 10.), 5., p.popup_bg, phone);
            frame.rect_clipped(Rect::new(x + 4., y - 11., 8., 8.), 4., color, phone);
        }
    }
    for r in [dock, split] {
        draw_button(frame, p, r, row, r.contains(mouse.0, mouse.1), false);
    }
    icons::sparkle(
        frame,
        (profile.x + 14., center(profile).1),
        p.accent,
        profile,
    );
    let title = app
        .conversation
        .controls
        .profile
        .as_deref()
        .unwrap_or("Agent");
    let width = (frame.measure(Font::ui(app.fonts.ui), title) + 34.).min((profile.w - 19.).max(0.));
    let name = Rect::new(profile.x + 19., profile.y, width, profile.h);
    controls::popup_value(
        app,
        frame,
        name,
        title,
        false,
        profile.contains(mouse.0, mouse.1),
        profile,
    );
    draw_action_button(
        app,
        frame,
        new.inset(2., 2.),
        t!("workspace-agent-new"),
        ButtonRole::Normal,
        true,
        new.contains(mouse.0, mouse.1),
    );
    let right = app.sidebar_view_on_right(winc_layout::SidebarView::Agent);
    if editor {
        icons::pin(frame, center(dock), p.text_muted, row)
    } else {
        icons::to_editor(frame, center(dock), right, p.text_muted, row)
    }
    icons::split(frame, center(split), p.text_muted, row);
    frame.rect_clipped(
        Rect::new(row.x + 10., row.y + row.h - 1., (row.w - 20.).max(0.), 1.),
        0.,
        p.border,
        row,
    );
}

fn composer(
    app: &mut App,
    frame: &mut Frame<'_>,
    input: Rect,
    send: Rect,
    wrap: fields::AreaWrap,
    focused: bool,
) {
    field_box(app, frame, input, app.palette.sidebar_bg, focused, false);
    let mut field = std::mem::take(&mut app.conversation.input);
    let area = input.inset(11., 9.);
    let caret = draw_area_field(
        app,
        frame,
        area,
        &mut field,
        wrap,
        t!("workspace-agent-placeholder"),
        focused,
    );
    app.conversation
        .draft_preview
        .draw(frame, area, field.view.top);
    if focused {
        app.ime.cursor = caret;
    }
    app.conversation.input = field;
    let c = &app.conversation;
    let p = &app.palette;
    let mouse = app.mouse();
    let controls = &c.controls;
    let mut widths = [0_f32; 3];
    for (i, w) in widths.iter_mut().enumerate() {
        if let Some(label) = controls.primary_label(i) {
            *w = frame.measure(Font::ui(app.fonts.ui), label) + 36. + if i == 0 { 0. } else { 16. };
        }
    }
    // Reserve room for short choices before clipping a long model name.
    let mut remaining = input.w;
    let mut slots = widths.iter().filter(|w| **w > 0.).count();
    let mut order = [0, 1, 2];
    order.sort_by(|&a, &b| widths[a].total_cmp(&widths[b]));
    for i in order {
        if widths[i] > 0. {
            widths[i] = widths[i].min(remaining / slots as f32);
            remaining -= widths[i];
            slots -= 1;
        }
    }
    let mut x = input.x;
    let mut selectors = [None; 3];
    for (i, width) in widths.into_iter().enumerate() {
        let Some(label) = controls.primary_label(i) else {
            continue;
        };
        let r = Rect::new(x, input.y + input.h + 3., width, 26.);
        selectors[i] = Some(r);
        x += width;
        let enabled = app.agent_options_enabled();
        let mut value = r;
        if i != 0 && width >= 60. {
            let icon = if i == 1 { icons::sliders } else { icons::lock };
            icon(frame, (x - width + 13., r.y + 13.), p.text_muted, r);
            value.x += 16.;
            value.w -= 16.;
        }
        controls::popup_value(
            app,
            frame,
            value,
            label,
            !enabled,
            enabled && r.contains(mouse.0, mouse.1),
            r,
        );
    }
    app.conversation.selectors = selectors;
    let c = &app.conversation;
    let controls = &c.controls;
    let follow = app.agent_follow_rect(input, send);
    draw_button(
        frame,
        p,
        follow,
        follow,
        follow.contains(mouse.0, mouse.1),
        controls.follow,
    );
    let title = if controls.follow {
        t!("workspace-agent-tracked")
    } else {
        t!("workspace-agent-track")
    };
    ui_text(
        frame,
        app,
        follow.x + 5.,
        follow,
        title,
        if controls.follow {
            p.accent
        } else {
            p.text_muted
        },
        follow,
    );
    let mut status = App::agent_status_rect(input, send);
    let mut elapsed = String::new();
    let compact = c.compaction_clock();
    if c.show_pulse() {
        let seconds = compact.or(c.turn_clock).map_or(0., |at| at.elapsed().as_secs_f32());
        let animated = app.animations_on();
        icons::agent_pulse(
            frame,
            (status.x + 9., center(status).1),
            if animated { seconds } else { 0. },
            p.accent,
            status,
        );
        status.x += 21.;
        status.w = (status.w - 21.).max(0.);
        if animated {
            elapsed = format!("  {}s", seconds as u64);
        }
    }
    let ready = app.agent_send_enabled();
    let title = if c.approval.is_some() {
        t!("workspace-agent-approve")
    } else if c.failed {
        t!("workspace-agent-retry")
    } else if c.busy && c.has_prompt() {
        t!("workspace-agent-enqueue")
    } else if c.busy {
        t!("workspace-agent-stop")
    } else {
        t!("workspace-agent-send")
    };
    draw_action_button(
        app,
        frame,
        send,
        title,
        if c.busy && !c.has_prompt() {
            ButtonRole::Destructive
        } else {
            ButtonRole::Primary
        },
        ready,
        ready && send.contains(mouse.0, mouse.1),
    );
    let progress = if compact.is_some() {
        let text = if status.w < 148. { t!("workspace-agent-compacting-short") } else { c.progress_text() };
        format!("{text}{elapsed}")
    } else {
        format!("{}{}{}", c.usage_label(), c.progress_text(), elapsed)
    };
    label(
        frame,
        app,
        app.fonts.ui - 1.,
        (status.x, status),
        &progress,
        if c.failed { p.error } else if compact.is_some() { p.accent } else { p.text_muted },
        status,
    );
}

fn suggestions(app: &App, frame: &mut Frame<'_>, log: Rect) {
    let menu = &app.conversation.controls;
    if menu.menu.is_empty() || log.h < 50. || log.w < 40. {
        return;
    }
    let p = &app.palette;
    let mouse = app.mouse();
    let rect = app.agent_popup(log);
    draw_card(frame, p, rect, 10., p.popup_bg);
    let inner = rect.inset(5., 5.);
    for (i, (title, _)) in menu.menu.iter().skip(menu.page).enumerate() {
        let r = Rect::new(inner.x, inner.y + 32. * i as f32, inner.w, 32.);
        if r.y + 32. > inner.y + inner.h + 0.1 {
            break;
        }
        let selected = menu.selected_command == Some(menu.page + i);
        draw_button(frame, p, r, inner, selected || r.contains(mouse.0, mouse.1), false);
        let text = ellipsize(frame, title, app.fonts.ui, (r.w - 20.).max(0.));
        ui_text(frame, app, r.x + 10., r, &text, p.text, inner);
    }
}

fn sessions(app: &App, frame: &mut Frame<'_>, side: Rect) {
    let p = &app.palette;
    let (x, y) = app.mouse();
    let archived = app.agent_sidebar.archived;
    let (more, list, history, archive) = App::session_controls(side);
    frame.rect_clipped(side, 0., p.sidebar_bg, side);
    let (width, color) = if app.session_divider_active() {
        (2., p.accent)
    } else {
        (1., p.border)
    };
    frame.rect_clipped(
        Rect::new(side.right() - width, side.y, width, side.h),
        0.,
        color,
        side,
    );
    let sessions = t!("workspace-agent-sessions");
    let saved = t!("workspace-agent-archived");
    ui_text(
        frame,
        app,
        side.x + 12.,
        more,
        if archived { saved } else { sessions },
        p.text,
        side,
    );
    draw_button(frame, p, more, side, more.contains(x, y), false);
    icons::more(frame, center(more), p.text_muted, more);
    for (r, title) in [
        (history, if archived { sessions } else { saved }),
        (archive, t!("workspace-agent-archive")),
    ] {
        if archived && r.x == archive.x {
            continue;
        }
        draw_button(frame, p, r.inset(3., 4.), side, r.contains(x, y), false);
        let title = ellipsize(frame, title, app.fonts.ui, (r.w - 18.).max(0.));
        ui_text(frame, app, r.x + 9., r, &title, p.text_muted, r);
    }
    let scroll = app.agent_sidebar.scroll;
    let count = app.session_count();
    if count == 0 {
        ui_text(
            frame,
            app,
            list.x + 12.,
            Rect::new(list.x, list.y, list.w, 38.),
            t!("workspace-agent-empty"),
            p.text_muted,
            list,
        );
    }
    for (i, slot) in app
        .session_order()
        .into_iter()
        .enumerate()
        .skip((scroll / 38.) as usize)
    {
        let row = Rect::new(
            list.x + 5.,
            list.y + i as f32 * 38. - scroll,
            list.w - 10.,
            38.,
        );
        if row.y >= list.y + list.h {
            break;
        }
        let selected = !archived && slot == 0;
        let hot = list.contains(x, y) && row.contains(x, y);
        draw_button(frame, p, row.inset(0., 1.), list, hot, selected);
        let live = (!archived).then(|| app.live_session(slot)).flatten();
        let waiting = live.is_some_and(|c| c.waiting_permission());
        let running = live.is_some_and(|c| c.show_pulse());
        if let Some(color) = if waiting {
            Some(p.warning)
        } else if running {
            Some(p.accent)
        } else {
            None
        } {
            frame.rect_clipped(Rect::new(row.x + 1., row.y + 8., 4., 22.), 2., color, list);
        }
        let (profile, title) = app.session_label(slot);
        let name = title.trim();
        let name = if name.is_empty() {
            t!("workspace-agent-new-session")
        } else {
            name
        };
        let right_pad = if running { 30. } else { 18. };
        let name = ellipsize(frame, name, app.fonts.ui, (row.w - right_pad).max(0.));
        let clip = row.intersect(list);
        ui_text(
            frame,
            app,
            row.x + 9.,
            Rect::new(row.x, row.y + 1., row.w, 20.),
            &name,
            if selected { p.accent } else { p.text },
            clip,
        );
        label(
            frame,
            app,
            app.fonts.ui - 2.,
            (row.x + 9., Rect::new(row.x, row.y + 19., row.w, 17.)),
            &profile,
            p.text_muted,
            clip,
        );
        if running {
            let seconds = live
                .and_then(|c| c.turn_clock)
                .map_or(0., |at| at.elapsed().as_secs_f32());
            icons::agent_pulse(
                frame,
                (row.right() - 13., center(row).1),
                if app.animations_on() { seconds } else { 0. },
                p.accent,
                clip,
            );
        }
    }
    let max = app.session_scroll_max(side);
    if max > 0. {
        let h = (list.h * list.h / (max + list.h)).max(16.);
        frame.rect_clipped(
            Rect::new(
                list.right() - 4.,
                list.y + (list.h - h) * scroll / max,
                3.,
                h,
            ),
            1.5,
            p.text_muted,
            list,
        );
    }
}
