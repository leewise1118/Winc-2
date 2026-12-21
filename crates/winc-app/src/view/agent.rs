//! Agent panel chrome, composer and session option menus.
use super::*;

pub(super) fn draw_agent(app: &mut App, frame: &mut Frame<'_>, editor: bool) {
    app.start_agent(false);
    if app.agent_focused() {
        app.agent_suggestions()
    }
    let (log, input, send) = app.agent_parts(editor);
    let (row, dock, split) = app.agent_header(editor);
    header(app, frame, row, dock, split, editor);
    composer(app, frame, input, send);
    let c = &app.conversation;
    let mut y = log.y + log.h;
    for name in c
        .chips
        .iter()
        .map(|chip| chip.label())
        .chain(c.extra.iter().map(|s| format!("{s} ×")))
    {
        let r = Rect::new(log.x, y, log.w, 23.);
        frame.rect_clipped(r.inset(0., 1.), 6., app.palette.tab_fill, r);
        ui_text(frame, app, r.x + 8., r, &name, app.palette.accent, r);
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
    transcript::draw(app, frame, log);
    suggestions(app, frame, log);
}

fn header(app: &App, frame: &mut Frame<'_>, row: Rect, dock: Rect, split: Rect, editor: bool) {
    let p = &app.palette;
    let mouse = app.mouse();
    let profile = Rect::new(row.x + 7., row.y + 5., (row.w - 130.).clamp(0., 204.), 30.);
    let new = Rect::new(row.right() - 120., row.y + 5., 55., 30.);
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
    let right = app.sidebar_view_on_right(crate::layout::SidebarView::Agent);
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

fn composer(app: &mut App, frame: &mut Frame<'_>, input: Rect, send: Rect) {
    let focused = app.agent_focused() && !app.showing_background_pane();
    field_box(app, frame, input, app.palette.sidebar_bg, focused, false);
    let mut field = std::mem::take(&mut app.conversation.input);
    let area = input.inset(11., 9.);
    let wrap = wrap_area_field(app, frame, area.w, &mut field, focused);
    draw_area_field(
        app,
        frame,
        area,
        &mut field,
        wrap,
        t!("workspace-agent-placeholder"),
        focused,
    );
    app.conversation.input = field;
    let c = &app.conversation;
    let p = &app.palette;
    let mouse = app.mouse();
    let names = [
        t!("workspace-agent-model"),
        t!("workspace-agent-effort"),
        t!("workspace-agent-access"),
    ];
    let controls = &c.controls;
    for (i, r) in app.agent_selectors(input).into_iter().enumerate() {
        let setting = controls.primary(i);
        let enabled =
            setting.is_some() && controls.pending.is_none() && !controls.readonly && !c.failed;
        let name = Rect::new(r.x, r.y + 3., r.w, 18.);
        let size = (app.fonts.ui - 1.).max(10.);
        let width = frame.measure(Font::ui(size), names[i]);
        label(
            frame,
            app,
            size,
            (name.x + ((name.w - width) / 2.).max(0.), name),
            names[i],
            p.text_muted,
            name,
        );
        let value = Rect::new(r.x, r.y + 21., r.w, 25.);
        if let Some(setting) = setting {
            let width = (frame.measure(Font::ui(app.fonts.ui), setting.label()) + 34.).min(value.w);
            let value = value.inset((value.w - width) / 2., 0.);
            controls::popup_value(
                app,
                frame,
                value,
                setting.label(),
                !enabled,
                enabled && r.contains(mouse.0, mouse.1),
                r,
            );
        } else {
            let text = if c.session.is_none() {
                "—"
            } else {
                t!("workspace-agent-unsupported")
            };
            let width = frame.measure(Font::ui(app.fonts.ui), text);
            ui_text(
                frame,
                app,
                value.x + ((value.w - width) / 2.).max(0.),
                value,
                text,
                p.text_dim,
                value,
            );
        }
    }
    let status = Rect::new(
        input.x + 11.,
        send.y,
        (send.x - input.x - 16.).max(0.),
        send.h,
    );
    let ready = c.failed
        || c.approval.is_some()
        || c.busy
        || (c.session.is_some()
            && !c.input.text().trim().is_empty()
            && controls.pending.is_none()
            && !controls.readonly);
    let title = if c.approval.is_some() {
        t!("workspace-agent-approve")
    } else if c.failed {
        t!("workspace-agent-retry")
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
        if c.busy {
            ButtonRole::Destructive
        } else {
            ButtonRole::Primary
        },
        ready,
        send.contains(mouse.0, mouse.1),
    );
    label(
        frame,
        app,
        app.fonts.ui - 1.,
        (status.x, status),
        &c.status,
        if c.failed { p.error } else { p.text_muted },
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
        draw_button(frame, p, r, inner, r.contains(mouse.0, mouse.1), false);
        let text = ellipsize(frame, title, app.fonts.ui, (r.w - 20.).max(0.));
        ui_text(frame, app, r.x + 10., r, &text, p.text, inner);
    }
}
