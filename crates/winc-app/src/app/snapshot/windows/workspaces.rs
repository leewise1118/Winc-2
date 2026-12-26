use super::*;
use crate::app::workspace::switcher::Status;
use crate::winc::{Template, WindowKey};
use std::time::{Duration, Instant};

fn pair(name: &str) -> (Winc, WindowKey, WindowKey, PathBuf, PathBuf) {
    let first = sample_folder(&format!("{name}-first"));
    let second = sample_folder(&format!("{name}-second"));
    let mut winc = Winc::new(
        None,
        Some(Template {
            config_path: None,
            state_path: None,
            backup_root: None,
            themes: Arc::new(Themes::built_in()),
        }),
    );
    let a = winc.add_detached(app_with(&first, false));
    winc.open_workspace(a, &second);
    let b = winc.keys()[1];
    (winc, a, b, first, second)
}

fn row(app: &App, key: WindowKey, session: Option<usize>) -> Rect {
    app.hits
        .workspace_rows
        .iter()
        .find(|(_, r)| r.entry.key == Some(key) && r.session == session)
        .unwrap()
        .0
}

#[test]
fn workspace_sidebar_edges_resize_beside_a_diff() {
    use winc_editor::diff_view::{DiffSide, DiffView};
    use winit::window::CursorIcon;

    let dir = sample_folder("workspace-sidebar-diff");
    let mut app = app_with(&dir, false);
    let lang = winc_syntax::detect("main.rs");
    let view = DiffView::new(
        DiffSide::new("old", "before", None, lang),
        DiffSide::new("new", "after", None, lang),
    );
    app.show_compare("main.rs", view);
    app.show_workspaces();
    for right in [false, true] {
        if right {
            app.toggle_sidebar_view_side(SidebarView::Workspaces);
        }
        paint(&mut app);
        let area = app.layout.workspaces;
        assert!(area.w > 0.);
        let edge = if right { area.x } else { area.right() };
        let direction = if right { -1. } else { 1. };
        let y = area.y + area.h / 2.;
        // 分别从编辑器、卡片边线和工作区卡片内侧靠近，悬停和按下的命中结果须一致。
        for offset in [winc_theme::ISLAND_GAP + 1., 0., -1.] {
            app.on_mouse_move(edge + direction * offset, y);
            assert_eq!(app.pointer.hover, Hover::Splitter);
            assert_eq!(app.pointer.cursor_icon, CursorIcon::ColResize);
        }
        app.on_mouse_down(MouseButton::Left);
        assert!(matches!(app.pointer.drag, Drag::Splitter { right: side, .. } if side == right));
        app.on_mouse_move(edge + direction * 31., y);
        assert_eq!(app.pointer.cursor_icon, CursorIcon::ColResize);
        app.on_mouse_up(MouseButton::Left);
        assert_eq!(app.pointer.drag, Drag::None);
        assert_eq!(app.pointer.hover, Hover::Splitter);
        assert_eq!(app.pointer.cursor_icon, CursorIcon::ColResize);
        assert_eq!(app.layout.workspaces.w, area.w + 32.);
    }
    drop(app);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn workspace_drag_does_not_capture_splitters_after_lost_release() {
    let (mut winc, _, b, first, second) = pair("workspace-lost-release");
    winc.settle_for_test();
    let app = winc.app(b);
    app.show_workspaces();
    for blurred in [true, false] {
        paint(app);
        let r = row(app, b, None);
        app.on_mouse_move(r.x + 80., r.y + 10.);
        app.on_mouse_down(MouseButton::Left);
        app.on_mouse_move(r.x + 80., r.y + 20.);
        assert!(app.panels.sidebar.switcher.dragging);
        if blurred {
            app.focus_changed(false);
            app.focus_changed(true);
            assert!(app.panels.sidebar.switcher.press.is_none());
            assert!(!app.panels.sidebar.switcher.dragging);
        }
        let area = app.layout.workspaces;
        let x = area.right() + winc_theme::ISLAND_GAP / 2.;
        let y = area.y + 100.;
        app.on_mouse_move(x, y);
        app.on_mouse_down(MouseButton::Left);
        assert!(matches!(app.pointer.drag, Drag::Splitter { right: false, .. }));
        assert_eq!(app.pointer.cursor_icon, winit::window::CursorIcon::ColResize);
        app.on_mouse_move(x + 28., y);
        app.on_mouse_up(MouseButton::Left);
        assert_eq!(app.layout.workspaces.w, area.w + 28.);
        assert!(app.panels.sidebar.switcher.press.is_none());
        assert!(!app.panels.sidebar.switcher.dragging);
    }
    drop(winc);
    let _ = std::fs::remove_dir_all(first);
    let _ = std::fs::remove_dir_all(second);
}

#[test]
fn workspace_actions_and_button_hovers() {
    use crate::app::workspace::switcher::WorkspaceButton::*;
    use winc_keymap::Action;
    let (mut winc, a, b, first, second) = pair("workspace-buttons");
    winc.app(b).conversation.input.insert("draft");
    winc.settle_for_test();
    let app = winc.app(b);
    assert!(app.run_action(Action::ToggleWorkspaces));
    paint(app);
    let area = app.layout.workspaces;
    let r = row(app, b, None);
    for (x, y, button) in [
        (area.right() - 20., area.y + 20., Open),
        (area.right() - 60., area.y + 20., Archive),
        (area.right() - 100., area.y + 20., Search),
        (r.x + 12., r.y + 20., Fold),
        (r.right() - 54., r.y + 20., Close),
        (r.right() - 20., r.y + 20., New),
    ] {
        app.on_mouse_move(x, y);
        assert!(matches!(app.pointer.hover, Hover::Workspace(hit, _) if hit == button));
        assert!(app.pointer.hover.has_tooltip());
    }
    assert!(app.run_action(Action::ToggleWorkspaceArchive));
    assert!(app.panels.sidebar.switcher.archived);
    assert!(app.run_action(Action::NextWorkspace));
    let requests = winc.settle_for_test().0;
    assert!(requests.iter().any(|r| matches!(r, Request::Focus(k, _) if *k == a)));
    drop(winc);
    let _ = std::fs::remove_dir_all(first);
    let _ = std::fs::remove_dir_all(second);
}

#[test]
fn workspace_close_removes_the_row_without_forgetting_recent_folders() {
    let (mut winc, a, b, first, second) = pair("workspace-close-row");
    winc.app(a).state.recent.push(second.clone());
    winc.app(a).conversation.input.insert("keep this draft");
    winc.settle_for_test();
    let app = winc.app(b);
    app.show_workspaces();
    paint(app);
    let r = row(app, b, None);
    click(app, (r.right() - 54., r.y + 20.));
    let (requests, exit) = winc.settle_for_test();
    assert!(!exit);
    assert!(
        requests
            .iter()
            .any(|r| matches!(r, Request::CloseWorkspace(k) if *k == b))
    );
    winc.app(b).close_workspace();
    assert!(!winc.settle_for_test().1);
    assert_eq!(winc.keys(), [a]);
    let app = winc.app(a);
    assert!(app.state.recent.contains(&second));
    assert_eq!(app.conversation.input.text(), "keep this draft");
    app.show_workspaces();
    paint(app);
    assert!(
        !app.hits
            .workspace_rows
            .iter()
            .any(|(_, r)| r.entry.path.as_ref() == Some(&second))
    );
    app.close_workspace();
    assert!(!winc.settle_for_test().1);
    assert!(winc.app(a).session_path().is_none());
    drop(winc);
    let _ = std::fs::remove_dir_all(first);
    let _ = std::fs::remove_dir_all(second);
}

#[test]
fn workspace_running_and_order_follow_execution_in_background() {
    let (mut winc, a, b, first, second) = pair("workspace-activity-order");
    let app = winc.app(a);
    app.conversation.input.insert("older");
    app.conversation.activity_time = 100;
    let mut newer = crate::app::conversation::Conversation::default();
    newer.input.insert("newer");
    newer.activity_time = 200;
    newer.busy = true;
    app.agent_sessions.push(newer);
    winc.settle_for_test();
    let titles = |app: &App| {
        app.workspace_list()
            .into_iter()
            .filter(|r| r.entry.key == Some(a))
            .filter_map(|r| r.session.map(|i| r.entry.sessions[i].title.clone()))
            .collect::<Vec<_>>()
    };
    let app = winc.app(b);
    assert!(app.workspace_running());
    app.show_workspaces();
    paint(app);
    assert_eq!(titles(app), ["newer", "older"]);
    assert!(row(app, a, Some(1)).y < row(app, a, Some(0)).y);
    let app = winc.app(a);
    std::mem::swap(&mut app.conversation, &mut app.agent_sessions[0]);
    winc.settle_for_test();
    assert_eq!(titles(winc.app(b)), ["newer", "older"]);
    winc.app(a).agent_sessions[0].activity_time = 300;
    winc.settle_for_test();
    assert_eq!(titles(winc.app(b)), ["older", "newer"]);
    winc.app(a).conversation.busy = false;
    winc.settle_for_test();
    assert!(!winc.app(b).workspace_running());
    drop(winc);
    let _ = std::fs::remove_dir_all(first);
    let _ = std::fs::remove_dir_all(second);
}

#[test]
fn workspace_threads_replace_the_agent_drawer_and_filter_across_projects() {
    use crate::app::workspace::switcher::SessionAction;
    let (mut winc, a, b, first, second) = pair("workspace-thread-filter");
    winc.app(a).conversation.input.insert("alpha project");
    winc.app(b).conversation.input.insert("beta project");
    winc.settle_for_test();
    let app = winc.app(b);
    app.show_sessions(false);
    assert!(app.sidebar_view_shown(winc_layout::SidebarView::Workspaces));
    assert!(app.session_panel(false).is_none());
    paint(app);
    let area = app.layout.workspaces;
    click(app, (area.right() - 100., area.y + 20.));
    assert!(app.overlays.form_dialog.is_none());
    assert_eq!(app.focus, Focus::WorkspaceFilter);
    app.edit_field(|f| f.insert("ALPHA"));
    paint(app);
    assert!(row(app, a, None).y >= app.workspace_filter_rect().unwrap().bottom());
    let rows = app.workspace_list();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[1].entry.key, Some(a));
    app.escape_workspace_filter();
    assert!(app.workspace_query().is_empty());
    assert!(app.workspace_filter_rect().is_some());
    app.escape_workspace_filter();
    assert!(app.workspace_filter_rect().is_none());
    assert!(app.run_action(winc_keymap::Action::SearchWorkspaceSessions));
    assert_eq!(app.focus, Focus::WorkspaceFilter);
    app.close_workspace_filter();
    let id = app.workspace_sessions()[0].id;
    app.apply_thread_action(id, SessionAction::Rename, "Renamed");
    assert_eq!(app.workspace_sessions()[0].title, "Renamed");
    app.apply_thread_action(id, SessionAction::Delete, "");
    assert_eq!(app.conversation.input.text(), "beta project");
    assert_eq!(winc.app(a).conversation.input.text(), "alpha project");
    drop(winc);
    let _ = std::fs::remove_dir_all(first);
    let _ = std::fs::remove_dir_all(second);
}

#[test]
fn workspace_sidebar_recovers_parallel_drafts_without_replaying_tasks() {
    let path = sample_folder("workspace-restore-drafts");
    let mut app = app_with(&path, false);
    app.conversation.input.insert("primary");
    let mut other = crate::app::conversation::Conversation::default();
    other.input.insert("not sent");
    other.unread = true;
    other.busy = true;
    app.agent_sessions.push(other);
    let checkpoint = path.join("checkpoint.json");
    app.checkpoint_to(&checkpoint);
    app.conversation.input.insert(" updated");
    app.checkpoint_to(&checkpoint);
    drop(app);
    let saved = std::fs::read_to_string(checkpoint).unwrap();
    let mut next = app_with(&path, false);
    next.apply_agent_panel(&winc_config::Json::parse(&saved).unwrap());
    assert_eq!(next.conversation.input.text(), "primary updated");
    assert_eq!(next.agent_sessions.len(), 1);
    assert_eq!(next.agent_sessions[0].input.text(), "not sent");
    assert!(!next.agent_sessions[0].busy);
    assert!(next.agent_sessions[0].unread);
    drop(next);
    let _ = std::fs::remove_dir_all(path);
}

#[test]
fn workspace_sidebar_groups_folds_reorders_and_opens_a_stable_session() {
    let (mut winc, a, b, first, second) = pair("workspace-controls");
    winc.app(a).conversation.input.insert("draft");
    winc.app(a).conversation.busy = true;
    let mut c = crate::app::conversation::Conversation::default();
    c.input.insert("background");
    c.unread = true;
    winc.app(a).agent_sessions.push(c);
    winc.settle_for_test();
    let app = winc.app(b);
    app.store.state_path = Some(second.join("state.json"));
    app.show_workspaces();
    paint(app);
    let one = row(app, a, None);
    let sessions = &app.workspace_entries()[0].sessions;
    assert_eq!(sessions[0].status, Status::Running);
    assert_eq!(sessions[1].status, Status::Unread);
    let id = sessions[1].id;
    let s = row(app, a, Some(1));
    click(app, (s.x + 40., s.y + 8.));
    assert!(
        winc.settle_for_test()
            .0
            .iter()
            .any(|r| matches!(r, Request::WorkspaceSession(k,Some(i)) if *k==a && *i==id))
    );
    let app = winc.app(b);
    click(app, (one.x + 10., one.y + 8.));
    paint(app);
    assert!(
        app.hits
            .workspace_rows
            .iter()
            .all(|(_, r)| r.session.is_none())
    );
    let one = row(app, a, None);
    let two = row(app, b, None);
    app.on_mouse_move(two.x + 42., two.y + 8.);
    app.on_mouse_down(MouseButton::Left);
    app.on_mouse_move(one.x + 42., one.y + 8.);
    app.on_mouse_up(MouseButton::Left);
    let saved = app.read_workspace_preferences();
    app.link.shared.workspace_prefs.replace(saved);
    assert_eq!(app.workspace_entries()[0].key, Some(b));
    assert_eq!(app.workspace_list().len(), 2);
    paint(app);
    let two = row(app, b, None);
    right_click(app, (two.x + 44., two.y + 8.));
    assert!(app.overlays.context_menu.is_some());
    app.clear_recent();
    assert_eq!(app.workspace_list().len(), 4);
    assert_eq!(app.workspace_entries()[0].key, Some(a));
    winc.set_active(a);
    winc.app(a).visit_workspace_session(Some(id));
    assert_eq!(winc.app(a).conversation.input.text(), "background");
    assert!(!winc.app(a).conversation.unread);
    assert!(winc.app(a).agent_sessions[0].busy);
    drop(winc);
    let _ = std::fs::remove_dir_all(first);
    let _ = std::fs::remove_dir_all(second);
}

#[test]
#[ignore = "requires WINC_TEST_PYTHON and WINC_TEST_RA, isolated local processes"]
fn workspace_parallel_services() {
    let (mut winc, a, b, first, second) = pair("workspace-concurrent");
    let python = std::env::var_os("WINC_TEST_PYTHON").unwrap();
    let ra = PathBuf::from(std::env::var_os("WINC_TEST_RA").unwrap());
    let mut servers = Vec::new();
    for (key, path, name) in [(a, &first, "alpha"), (b, &second, "beta")] {
        let mut command = std::process::Command::new(&python);
        command.args(["-I", "-u", "-c", ADAPTER, name]);
        let app = winc.app(key);
        app.attach_workspace_test_agent(command);
        let server = crate::app::lsp::ServerKey {
            workspace: None,
            root: path.clone(),
            program: ra.clone(),
            args: vec![],
            options: None,
            user_options: None,
            env: vec![],
            overrides: vec![],
            plugin_env: false,
            project: None,
        };
        app.workspace_test_server(&server, true);
        servers.push(server);
    }
    let deadline = Instant::now() + Duration::from_secs(35);
    let mut sent = false;
    let mut pids = [None, None];
    loop {
        winc.poll_lsp_for_test();
        for (i, key) in [a, b].into_iter().enumerate() {
            let app = winc.app(key);
            app.poll_agent();
            assert!(
                !app.conversation.failed,
                "{} {}",
                app.conversation.status, app.conversation.diagnostics
            );
            pids[i] = app.workspace_test_server(&servers[i], false);
        }
        if !sent
            && [a, b]
                .iter()
                .all(|k| winc.app(*k).conversation.session.is_some())
        {
            for key in [a, b] {
                let app = winc.app(key);
                app.conversation.input.insert("test");
                app.agent_submit();
                assert!(app.conversation.busy);
            }
            sent = true;
        }
        if sent
            && pids.iter().all(Option::is_some)
            && [a, b].iter().all(|k| !winc.app(*k).conversation.busy)
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "timed out: {pids:?}, sent={sent}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_ne!(pids[0], pids[1]);
    eprintln!("two independent rust-analyzer processes: {pids:?}");
    for (key, name) in [(a, "alpha"), (b, "beta")] {
        let c = &winc.app(key).conversation;
        assert_eq!(c.session.as_deref(), Some(name));
        assert_eq!(c.messages.last().unwrap().1, name);
    }
    assert!(winc.app(a).conversation.unread);
    // Crash one adapter during a request. Its peer and the language servers must survive.
    winc.app(a).conversation.input.insert("disconnect");
    winc.app(a).agent_submit();
    let until = Instant::now() + Duration::from_secs(10);
    while !winc.app(a).conversation.failed {
        winc.app(a).poll_agent();
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(winc.app(a).workspace_sessions()[0].status, Status::Failed);
    assert!(!winc.app(b).conversation.failed);
    let mut command = std::process::Command::new(&python);
    command.args(["-I", "-u", "-c", ADAPTER, "alpha-recovered"]);
    winc.app(a).attach_workspace_test_agent(command);
    while winc.app(a).conversation.session.as_deref() != Some("alpha-recovered") {
        winc.app(a).poll_agent();
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!winc.app(a).conversation.failed);
    let cycles = std::env::var("WINC_TEST_SWITCHES")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(200);
    for i in 0..cycles {
        let key = if i % 2 == 0 { a } else { b };
        winc.set_active(key);
        winc.settle_for_test();
        winc.poll_lsp_for_test();
        paint(winc.app(key));
        assert_eq!(
            winc.app(key).workspace_test_server(&servers[i % 2], false),
            pids[i % 2]
        );
    }
    winc.set_active(b);
    winc.app(b).request_close_window();
    winc.settle_for_test();
    assert_eq!(
        winc.app(a).workspace_test_server(&servers[0], false),
        pids[0]
    );
    winc.app(a).stop_all_lsp();
    drop(winc);
    let _ = std::fs::remove_dir_all(first);
    let _ = std::fs::remove_dir_all(second);
}

const ADAPTER: &str = r#"
import json,sys,time
name=sys.argv[1]
for line in sys.stdin:
    req=json.loads(line)
    if "id" not in req: continue
    result={}
    if req["method"]=="initialize": result={"protocolVersion":1,"agentCapabilities":{}}
    if req["method"]=="session/new": result={"sessionId":name}
    if req["method"]=="session/prompt":
        if "disconnect" in line: sys.exit(1)
        time.sleep(.3)
        update={"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":name}}
        print(json.dumps({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":name,"update":update}}))
        result={"stopReason":"end_turn"}
    print(json.dumps({"jsonrpc":"2.0","id":req["id"],"result":result}))
"#;
