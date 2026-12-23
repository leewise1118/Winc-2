use super::*;
use crate::app::native_debug::{Action as Hit, Phase, layout::*};
use std::time::{Duration, Instant};

fn target(app: &App, check: impl Fn(&Hit) -> bool) -> (f32, f32) {
    let (r, _) = app
        .hits
        .native_debug
        .iter()
        .find(|(_, h)| check(h))
        .unwrap_or_else(|| panic!("No matching debug control: {:?}", app.hits.native_debug));
    (r.x + r.w / 2., r.y + r.h / 2.)
}

#[test]
fn debug_panel_moves_memory_between_groups_and_preserves_controls() {
    let mut app = blank_app(false);
    app.debug_command("panel");
    paint(&mut app);
    let from = target(&app, |h| matches!(h, Hit::Tab(DebugView::Memory)));
    let to = target(&app, |h| matches!(h, Hit::Tab(DebugView::Variables)));
    app.on_mouse_move(from.0, from.1);
    app.on_mouse_down(MouseButton::Left);
    app.on_mouse_move(to.0, to.1);
    app.on_mouse_up(MouseButton::Left);
    assert_eq!(app.native_debug.layout.bottom[1].current(), DebugView::Memory);
    paint(&mut app);
    let pos = target(&app, |h| matches!(h, Hit::Tab(DebugView::Memory)));
    app.on_mouse_move(pos.0, pos.1);
    app.on_mouse_down(MouseButton::Right);
    app.on_mouse_up(MouseButton::Right);
    paint(&mut app);
    let dest = target(&app, |h| {
        matches!(
            h,
            Hit::Place(DebugView::Memory, Placement::Split(DebugDock::RightSidebar))
        )
    });
    click(&mut app, dest);
    paint(&mut app);
    assert_eq!(app.native_debug.layout.right[0].current(), DebugView::Memory);
    target(&app, |h| matches!(h, Hit::Cmd("start")));
    let menu = target(&app, |h| matches!(h, Hit::LayoutMenu));
    click(&mut app, menu);
    paint(&mut app);
    let reset = target(&app, |h| matches!(h, Hit::Layout(false)));
    click(&mut app, reset);
    assert_eq!(app.native_debug.layout, DebugLayout::default());
    paint(&mut app);
    let pos = target(&app, |h| matches!(h, Hit::Close));
    click(&mut app, pos);
    paint(&mut app);
    assert!(
        !app.hits
            .native_debug
            .iter()
            .any(|(_, h)| matches!(h, Hit::Cmd("start")))
    );
}

#[track_caller]
fn wait_for(app: &mut App, ready: impl Fn(&App) -> bool) {
    let start = Instant::now();
    loop {
        app.poll_dap();
        if ready(app) {
            return;
        }
        assert!(
            start.elapsed() < Duration::from_secs(45),
            "phase {:?}, console {:?}",
            app.native_debug.phase,
            app.native_debug.console
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
#[ignore = "requires LLDB_DAP, rustc, MSVC developer shell on Windows and permission to debug a child"]
fn debug_real_application_session() {
    let dir = sample_folder("debug-real-session");
    let src = dir.join("example.rs");
    std::fs::write(
        &src,
        r#"fn main() {
    let counter = std::hint::black_box(42_i32);
    let answer = increment(counter);
    std::hint::black_box(answer);
}
#[inline(never)]
fn increment(value: i32) -> i32 {
    let next = value + 1;
    std::hint::black_box(next)
}
"#,
    )
    .unwrap();
    let name = format!("example{}", std::env::consts::EXE_SUFFIX);
    assert!(
        std::process::Command::new("rustc")
            .current_dir(&dir)
            .arg("-g")
            .arg(&src)
            .arg("-o")
            .arg(&name)
            .status()
            .unwrap()
            .success()
    );
    let config = winc_config::debug_configs_path(&dir);
    std::fs::create_dir_all(config.parent().unwrap()).unwrap();
    std::fs::write(&config,r#"{"configurations":[{"type":"lldb-dap","request":"launch","name":"Demo","env":{"WINC_TEST_KEY":"private-value"},"program":"${workspaceFolder}/PROGRAM"}]}"#.replace("PROGRAM",&name)).unwrap();
    let mut app = app_with(&src, false);
    app.config.lldb_dap_path = Some(std::env::var("LLDB_DAP").unwrap());
    fn click_approval(app: &mut App, choice: usize) {
        wait_for(app, |app| app.overlays.alert.is_some());
        paint(app);
        let alert = app.overlays.alert.as_ref().unwrap();
        assert!(alert.detail.contains("example"));
        assert!(alert.detail.contains("WINC_TEST_KEY"));
        assert!(!alert.detail.contains("private-value"));
        let r = alert.parts.buttons[choice];
        click(app, (r.x + r.w / 2., r.y + r.h / 2.));
        assert!(app.overlays.alert.is_none());
    }
    app.toggle_debug_breakpoint(2);
    app.debug_command("panel");
    paint(&mut app);
    let start = target(&app, |h| matches!(h, Hit::Cmd("start")));
    let before = app.native_debug.session_id;
    click(&mut app, start);
    click_approval(&mut app, 1);
    assert_eq!(app.native_debug.phase, Phase::Idle);
    assert_eq!(app.native_debug.session_id, before);
    paint(&mut app);
    click(&mut app, start);
    click_approval(&mut app, 0);
    wait_for(&mut app, |app| !app.native_debug.variables.is_empty());
    assert_eq!(app.native_debug.phase, Phase::Paused);
    assert_eq!(
        app.native_debug.execution.as_ref().map(|(_, line, _)| *line),
        Some(2)
    );
    paint(&mut app);
    target(
        &app,
        |h| matches!(h,Hit::Variable(_,name,value,..) if name=="counter" && value=="42"),
    );
    use crate::app::native_debug::{Input, inspect::Action as Inspect, string};
    app.native_debug.input = Some(Input::Watch);
    app.native_debug.field.set_text("counter");
    app.submit_debug_input();
    wait_for(&mut app, |app| app.native_debug.watches[0].1.is_some());
    assert_eq!(
        string(app.native_debug.watches[0].1.as_ref().unwrap(), "result"),
        "42"
    );
    // The offscreen harness bypasses WindowEvent::CursorMoved.
    app.pointer.cursor_inside = true;
    app.request_debug_hover(
        std::fs::read_to_string(&src)
            .unwrap()
            .find("counter")
            .unwrap(),
    );
    wait_for(&mut app, |app| app.debug_hover_rows().is_some());
    let (_, rows) = app.debug_hover_rows().unwrap();
    assert!(rows[0].0.contains("counter") && rows[0].0.ends_with(" = 42"));
    app.dismiss_debug_hover();
    app.native_debug.input = Some(Input::Watch);
    app.native_debug.field.set_text("counter");
    app.submit_debug_input();
    wait_for(&mut app, |app| {
        app.native_debug.watches.len() == 2
            && app
                .native_debug
                .watches
                .iter()
                .all(|(_, value)| value.as_ref().is_some_and(|v| string(v, "result") == "42"))
    });
    app.native_debug.input = Some(Input::Repl);
    app.native_debug.field.set_text("counter");
    app.native_debug.expression_mode = true;
    app.submit_debug_input();
    wait_for(&mut app, |app| {
        app.native_debug
            .console
            .iter()
            .any(|(kind, line)| kind == "result" && line == "42")
    });
    wait_for(&mut app, |app| !app.native_debug.inspect.modules.is_empty());
    app.inspect_submit(Inspect::Filter, "example".into());
    assert!(
        app.native_debug
            .inspect
            .filtered_modules()
            .any(|m| m.name.contains("example"))
    );
    app.inspect_submit(Inspect::Address, "&counter".into());
    wait_for(&mut app, |app| {
        app.native_debug.inspect.page.is_some() || !app.native_debug.inspect.error.is_empty()
    });
    if app.native_debug.supports_memory_read() {
        let page = app
            .native_debug
            .inspect
            .page
            .as_ref()
            .expect("LLDB could not read &counter");
        assert_eq!(page.bytes[0], 42);
        if app.native_debug.can_edit_memory() {
            let token = app.native_debug.inspect.token(0);
            app.inspect_submit(Inspect::Byte(token), "2b".into());
            wait_for(&mut app, |app| app.native_debug.inspect.token(0) != token);
            let page = app.native_debug.inspect.page.as_ref().unwrap();
            assert_eq!(page.bytes[0], 43);
            assert!(page.changed[0]);
        }
    } else {
        assert!(app.native_debug.inspect.page.is_none());
        assert_eq!(
            app.native_debug.inspect.error,
            winc_i18n::t!("debug-memory-unavailable")
        );
        assert!(!app.native_debug.can_edit_memory());
    }
    paint(&mut app);
    let restart = target(&app, |h| matches!(h, Hit::Cmd("restart")));
    let old = app.native_debug.session_id;
    click(&mut app, restart);
    wait_for(&mut app, |app| {
        app.native_debug.session_id != old
            && app.native_debug.phase == Phase::Paused
            && !app.native_debug.variables.is_empty()
    });
    paint(&mut app);
    let into = target(&app, |h| matches!(h, Hit::Cmd("stepIn")));
    click(&mut app, into);
    wait_for(&mut app, |app| {
        app.native_debug
            .frames
            .first()
            .is_some_and(|f| string(f, "name").contains("increment"))
            && !app.native_debug.variables.is_empty()
    });
    let inner = app.native_debug.frame;
    paint(&mut app);
    let caller = target(&app, |h| matches!(h, Hit::Frame(1)));
    click(&mut app, caller);
    wait_for(&mut app, |app| {
        app.native_debug.frame != inner
            && app
                .native_debug
                .watches
                .iter()
                .all(|(_, value)| value.as_ref().is_some_and(|v| string(v, "result") == "42"))
    });
    paint(&mut app);
    let top = target(&app, |h| matches!(h, Hit::Frame(0)));
    click(&mut app, top);
    wait_for(&mut app, |app| {
        app.native_debug.frame == inner && !app.native_debug.variables.is_empty()
    });
    let line = app.native_debug.execution.as_ref().unwrap().1;
    paint(&mut app);
    let next = target(&app, |h| matches!(h, Hit::Cmd("next")));
    click(&mut app, next);
    wait_for(&mut app, |app| {
        app.native_debug.execution.as_ref().is_some_and(|e| e.1 > line) && !app.native_debug.variables.is_empty()
    });
    paint(&mut app);
    let out = target(&app, |h| matches!(h, Hit::Cmd("stepOut")));
    click(&mut app, out);
    wait_for(&mut app, |app| {
        app.native_debug
            .frames
            .first()
            .is_some_and(|f| string(f, "name").contains("main"))
            && !app.native_debug.variables.is_empty()
    });
    paint(&mut app);
    let resume = target(&app, |h| matches!(h, Hit::Cmd("start")));
    click(&mut app, resume);
    wait_for(&mut app, |app| app.native_debug.phase == Phase::Idle);
    assert!(app.native_debug.execution.is_none() && app.native_debug.variables.is_empty());
    assert!(app.native_debug.inspect.page.is_none() && app.native_debug.inspect.modules.is_empty());
    assert!(
        app.editor
            .all_breakpoints()
            .values()
            .all(|points| points.iter().all(|bp| !bp.verified))
    );
    // Even a change to a redacted value must invalidate the previous approval.
    let changed = std::fs::read_to_string(&config)
        .unwrap()
        .replace("private-value", "private-value-2");
    std::fs::write(&config, &changed).unwrap();
    app.debug_command("start");
    click_approval(&mut app, 0);
    wait_for(&mut app, |app| {
        app.native_debug.phase == Phase::Paused && !app.native_debug.frames.is_empty()
    });
    paint(&mut app);
    // Switch to a separate long-running process through the live session menu.
    let binary = format!("example-worker{}", std::env::consts::EXE_SUFFIX);
    if cfg!(target_env = "msvc") && std::env::var_os("WINC_TEST_RUST_THREADS").is_none() {
        // LLVM 22 can crash unwinding Rust std::thread PDBs on Windows. Keep
        // the Rust case selectable for adapter regression testing.
        let worker = dir.join("worker.cpp");
        std::fs::write(
            &worker,
            r#"#include <windows.h>
#include <cstdio>
DWORD WINAPI work(void*) {
    auto ready = std::fopen("example-worker.ready", "w");
    if (!ready) return 1;
    std::fclose(ready);
    Sleep(90000);
    return 0;
}
int main() {
    HANDLE thread = CreateThread(nullptr, 0, work, nullptr, 0, nullptr);
    if (!thread) return 1;
    WaitForSingleObject(thread, INFINITE);
    CloseHandle(thread);
}
"#,
        )
        .unwrap();
        assert!(
            std::process::Command::new("cl")
                .current_dir(&dir)
                .args(["/nologo", "/Z7", "/Od", "/Feexample-worker.exe"])
                .arg(&worker)
                .args(["/link", "/debug", "/incremental:no"])
                .status()
                .expect("use the MSVC developer shell")
                .success()
        );
    } else {
        let worker = dir.join("worker.rs");
        std::fs::write(
            &worker,
            r#"fn main() {
    let thread = std::thread::spawn(|| {
        std::fs::write(std::env::current_exe().unwrap().with_extension("ready"), "ok").unwrap();
        std::thread::sleep(std::time::Duration::from_secs(90));
    });
    thread.join().unwrap();
}
"#,
        )
        .unwrap();
        assert!(
            std::process::Command::new("rustc")
                .current_dir(&dir)
                .arg("-g")
                .arg(&worker)
                .arg("-o")
                .arg(&binary)
                .status()
                .unwrap()
                .success()
        );
    }
    let commands = if cfg!(target_env = "msvc")
        && std::env::var("WINC_TEST_RUST_THREADS").as_deref() == Ok("dia")
    {
        r#"["settings set plugin.symbol-file.pdb.reader dia"]"#
    } else {
        "[]"
    };
    let configs = changed.strip_suffix("]}").unwrap().to_owned()
        + &r#",{"type":"lldb-dap","request":"launch","name":"Worker","env":{"WINC_TEST_KEY":"private-value"},"program":"${workspaceFolder}/BINARY","initCommands":COMMANDS}]}"#
            .replace("BINARY", &binary)
            .replace("COMMANDS", commands);
    std::fs::write(&config, configs).unwrap();
    let previous = app.native_debug.session_id;
    let configs = target(&app, |h| matches!(h, Hit::Configs));
    click(&mut app, configs);
    wait_for(&mut app, |app| app.native_debug.menu.is_some());
    paint(&mut app);
    let worker_config = target(&app, |h| matches!(h, Hit::Config(1)));
    click(&mut app, worker_config);
    click_approval(&mut app, 0);
    wait_for(&mut app, |app| {
        app.native_debug.session_id != previous
            && app.native_debug.phase == Phase::Running
            && dir.join("example-worker.ready").exists()
            && app.native_debug.thread.is_some()
    });
    paint(&mut app);
    assert!(app.native_debug.watches.is_empty());
    let pause = target(&app, |h| matches!(h, Hit::Cmd("pause")));
    click(&mut app, pause);
    wait_for(&mut app, |app| {
        app.native_debug.phase == Phase::Paused
            && !app.native_debug.frames.is_empty()
            && app.native_debug.threads.len() >= 2
    });
    let other = app
        .native_debug
        .threads
        .iter()
        .filter_map(|thread| crate::app::native_debug::id(thread, "id"))
        .find(|id| Some(*id) != app.native_debug.thread)
        .unwrap();
    paint(&mut app);
    let threads = target(&app, |h| matches!(h, Hit::Threads));
    click(&mut app, threads);
    paint(&mut app);
    let switch = target(&app, |h| matches!(h, Hit::Thread(t) if *t == other));
    click(&mut app, switch);
    wait_for(&mut app, |app| {
        app.native_debug.thread == Some(other) && !app.native_debug.frames.is_empty()
    });
    paint(&mut app);
    let stop = target(&app, |h| matches!(h, Hit::Cmd("stop")));
    click(&mut app, stop);
    wait_for(&mut app, |app| app.native_debug.phase == Phase::Idle);
    assert!(app.native_debug.execution.is_none());
    paint(&mut app);
    let configs = target(&app, |h| matches!(h, Hit::Configs));
    click(&mut app, configs);
    wait_for(&mut app, |app| app.native_debug.menu.is_some());
    paint(&mut app);
    let original = target(&app, |h| matches!(h, Hit::Config(0)));
    click(&mut app, original);
    assert_eq!(app.native_debug.watches.len(), 2);
    assert!(
        app.native_debug
            .watches
            .iter()
            .all(|(expr, value)| expr == "counter" && value.is_none())
    );
    drop(app);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn debug_sidebars_select_independent_docks() {
    use crate::app::native_debug::layout::{DebugDock, DebugView, Placement};

    let dir = sample_folder("debug-sidebars");
    let mut app = app_with(&dir.join("short.rs"), false);
    app.show_files();
    app.run_action(winc_keymap::Action::ToggleAgent);
    assert!(
        app.sidebar_tabs_on(true)
            .iter()
            .all(|(_, v)| *v != SidebarView::Debug)
    );
    app.native_debug.layout.place(
        DebugView::Variables,
        Placement::Split(DebugDock::RightSidebar),
    );
    app.relayout();
    let select_debug = |app: &mut App, right| {
        paint(app);
        let (rect, _) = app
            .sidebar_tabs_on(right)
            .into_iter()
            .find(|(_, view)| *view == SidebarView::Debug)
            .unwrap();
        click(app, (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0));
        paint(app);
        assert_eq!(app.sidebar_active_view(right), Some(SidebarView::Debug));
    };
    select_debug(&mut app, false);
    assert!(app.sidebar_view_shown(SidebarView::Agent));
    select_debug(&mut app, true);
    assert_eq!(app.sidebar_active_view(false), Some(SidebarView::Debug));
    for (hit, side) in app
        .hits
        .sidebar_projects
        .iter()
        .zip([app.layout.sidebar, app.layout.right_sidebar])
    {
        assert!(hit.w > 0. && side.contains(hit.x + hit.w / 2., hit.y + hit.h / 2.));
    }
    app.show_files();
    assert!(app.sidebar_view_shown(SidebarView::Files));
    assert_eq!(app.sidebar_active_view(true), Some(SidebarView::Debug));
    app.native_debug.layout.place(
        DebugView::Variables,
        Placement::Split(DebugDock::BottomPanel),
    );
    app.relayout();
    assert_eq!(app.sidebar_active_view(true), Some(SidebarView::Agent));
    assert!(app.sidebar_view_shown(SidebarView::Files));
    drop(app);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[cfg(windows)]
#[test]
#[ignore = "requires WSL_DEBUG_ROOT and WSL_LLDB_DAP pointing to a demo fixture"]
fn real_wsl_source_mapping() {
    let dir = PathBuf::from(std::env::var_os("WSL_DEBUG_ROOT").unwrap());
    let src = dir.join("demo.cpp");
    let mut app = app_with(&src, false);
    let adapter = std::env::var("WSL_LLDB_DAP").unwrap();
    app.config.lldb_dap_path = Some(adapter.clone());
    let root = app.editor.root().unwrap().to_owned();
    assert!(matches!(
        winc_editor::shell::LspPlace::of(&root),
        winc_editor::shell::LspPlace::Wsl(_)
    ));
    let cfg = winc_config::load_debug_configs(&root)
        .0
        .remove(0)
        .expand(&root, Some(&src))
        .unwrap();
    let key = cfg.approval_key(&root);
    app.state.approve_command_only(
        &key,
        &crate::app::native_debug::launch::fingerprint(&cfg, Path::new(&adapter)),
    );
    app.toggle_debug_breakpoint(2);
    app.debug_command("start");
    wait_for(&mut app, |app| !app.native_debug.variables.is_empty());
    let (path, line, _) = app.native_debug.execution.as_ref().unwrap();
    assert_eq!(*line, 2);
    assert_eq!(
        winc_editor::shell::lsp_native_path(path),
        winc_editor::shell::lsp_native_path(&src)
    );
    paint(&mut app);
    target(
        &app,
        |h| matches!(h,Hit::Variable(_,name,value,..) if name=="counter" && value=="42"),
    );
    app.debug_command("start");
    wait_for(&mut app, |app| app.native_debug.phase == Phase::Idle);
}

/// The private SSH config supplies a pinned host key, identity and a
/// RemoteCommand that runs the matching winc-server on the test host.
#[cfg(unix)]
#[test]
#[ignore = "requires WINC_DEBUG_SSH_CONFIG, SSH_DEBUG_ROOT and SSH_LLDB_DAP"]
fn real_ssh_source_mapping() {
    use winc_backend::{Target, remote};
    let _guard = super::remote::remote_test();
    let host = Target::new("winc-dap-test").unwrap();
    let mut ssh = std::process::Command::new("ssh");
    ssh.arg("-F")
        .arg(std::env::var_os("WINC_DEBUG_SSH_CONFIG").unwrap())
        .args(["-T", "-o", "BatchMode=yes", host.as_str()]);
    let connection = remote::Connection::spawn(ssh).expect("SSH winc-server handshake");
    remote::register(host.clone(), connection);
    struct Disconnect(Target);
    impl Drop for Disconnect {
        fn drop(&mut self) {
            remote::disconnect(&self.0);
        }
    }
    let _disconnect = Disconnect(host.clone());
    let dir =
        winc_backend::virtual_path(&host, std::env::var("SSH_DEBUG_ROOT").unwrap().as_bytes());
    let src = dir.join("demo.cpp");
    let adapter = std::env::var("SSH_LLDB_DAP").unwrap();
    let mut app = blank_app(false);
    app.config.remote_enabled = Some(true);
    app.config.lldb_dap_path = Some(adapter.clone());
    app.open_folder(&dir);
    app.open_path(&src);
    assert_eq!(app.editor.active().unwrap().path.as_ref(), Some(&src));
    let root = app.editor.root().unwrap().to_owned();
    let cfg = std::thread::scope(|scope| {
        scope
            .spawn(|| {
                let (mut configs, errors) = winc_config::load_debug_configs(&root);
                assert!(errors.is_empty(), "{errors:?}");
                configs.remove(0).expand(&root, Some(&src)).unwrap()
            })
            .join()
            .unwrap()
    });
    app.state.approve_command_only(
        &cfg.approval_key(&root),
        &crate::app::native_debug::launch::fingerprint(&cfg, Path::new(&adapter)),
    );
    app.toggle_debug_breakpoint(2);
    app.open_path(&root.join(".winc/debug.json"));
    assert_ne!(app.editor.active().unwrap().path.as_ref(), Some(&src));
    app.debug_command("start");
    wait_for(&mut app, |app| {
        !app.native_debug.variables.is_empty() || app.native_debug.phase == Phase::Idle
    });
    assert_eq!(app.native_debug.phase, Phase::Paused, "{:?}", app.native_debug.console);
    let (path, line, _) = app.native_debug.execution.as_ref().unwrap();
    assert_eq!((path, *line), (&src, 2));
    assert_eq!(app.editor.active().unwrap().path.as_ref(), Some(&src));
    paint(&mut app);
    target(
        &app,
        |h| matches!(h,Hit::Variable(_,name,value,..) if name=="counter" && value=="42"),
    );
    app.debug_command("start");
    wait_for(&mut app, |app| app.native_debug.phase == Phase::Idle);
}

#[test]
fn debug_large_thread_menu_scrolls_without_activating_underlying_controls() {
    use winc_config::Json;
    use winit::keyboard::NamedKey;
    let mut app = blank_app(false);
    app.debug_command("panel");
    app.native_debug.phase = Phase::Paused;
    app.native_debug.threads = (1..=200)
        .map(|i| Json::object([("id", Json::Number(f64::from(i)))]))
        .collect();
    paint(&mut app);
    let open = target(&app, |a| matches!(a, Hit::Threads));
    click(&mut app, open);
    paint(&mut app);
    assert!(app.native_debug.menu.as_ref().unwrap().rows < 200);
    assert!(app.debug_wheel(10.));
    paint(&mut app);
    assert_eq!(app.native_debug.menu.as_ref().unwrap().offset, 10);
    assert!(app.debug_menu_key(NamedKey::End));
    paint(&mut app);
    let last = target(&app, |a| matches!(a, Hit::Thread(200)));
    assert!(app.layout.window.contains(last.0, last.1));
    assert!(app.debug_menu_key(NamedKey::Enter));
    assert_eq!(app.native_debug.thread, Some(200));
    assert!(app.native_debug.menu.is_none());
    paint(&mut app);
    let close = target(&app, |a| matches!(a, Hit::Close));
    click(&mut app, open);
    paint(&mut app);
    click(&mut app, close);
    paint(&mut app);
    assert!(app.native_debug.menu.is_none());
    target(&app, |a| matches!(a, Hit::Close));
}

#[test]
fn debug_restore_from_disk_reopens_breakpoints_and_docks_without_a_session() {
    use crate::app::native_debug::Input;
    let dir = sample_folder("debug-restore-from-disk");
    let src = dir.join("short.rs");
    let file = dir.join("state.json");
    let mut first = app_with(&src, false);
    first.toggle_debug_breakpoint(1);
    let path = first.editor.active().unwrap().path.clone().unwrap();
    first.native_debug.input = Some(Input::Point(path.clone(), 1, 0));
    first.native_debug.field.set_text("count > 2");
    first.submit_debug_input();
    first.native_debug.layout.place(
        DebugView::Variables,
        Placement::Split(DebugDock::RightSidebar),
    );
    first.save_session();
    first.state.save_to(&file).unwrap();
    drop(first);

    let state = winc_config::State::load_from(&file);
    let session = state.last_session().unwrap();
    let mut editor = Editor::default();
    assert!(crate::open_session_folder(&mut editor, session));
    let restored = crate::app::restore_at_launch(&mut editor, Some(session), None);
    let mut next = App::for_test(editor, Config::default());
    next.state = state;
    next.adopt_restored(restored);
    next.restore_launch_group();
    next.restore_aux_for_window();
    let points = next.editor.breakpoints_for(&path).unwrap();
    let point = points.iter().next().unwrap();
    assert_eq!(point.line, 1);
    assert_eq!(point.condition.as_deref(), Some("count > 2"));
    assert!(point.enabled && !point.verified);
    assert_eq!(next.native_debug.layout.right[0].current(), DebugView::Variables);
    assert_eq!(next.native_debug.phase, Phase::Idle);
    assert!(next.native_debug.execution.is_none());
    drop(next);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
#[ignore = "requires LLDB_DAP, a C++ compiler (MSVC developer shell on Windows) and permission to debug a child"]
fn debug_cpp_inspector_edits_nested_members_and_pages_memory() {
    use crate::app::native_debug::{Input, inspect::Action as Inspect, string};
    use std::process::Command;

    let dir = sample_folder("debug-cpp-inspector");
    let src = dir.join("packet.cpp");
    let source = r#"#include <cstdio>

struct Packet {
    int answer;
    unsigned char data[2048];
};

int main() {
    Packet packet = {42, {}};
    packet.data[0] = 'A';
    packet.data[512] = 'B';
    if (packet.answer != 73) return 1;
    std::puts("accepted edit");
    return 0;
}
"#;
    let line = source
        .lines()
        .position(|s| s.contains("if (packet.answer"))
        .unwrap();
    std::fs::write(&src, source).unwrap();
    let binary = format!("packet{}", std::env::consts::EXE_SUFFIX);
    let mut compiler = if cfg!(target_env = "msvc") {
        let mut cl = Command::new("cl");
        cl.args(["/nologo", "/Od", "/Z7", "/Fepacket.exe"])
            .arg(&src)
            .args(["/link", "/debug", "/incremental:no"]);
        cl
    } else {
        let mut cxx = Command::new(std::env::var_os("CXX").unwrap_or_else(|| "c++".into()));
        cxx.args(["-g", "-O0", "-o"]).arg(&binary).arg(&src);
        cxx
    };
    assert!(compiler.current_dir(&dir).status().unwrap().success());

    let config = winc_config::debug_configs_path(&dir);
    std::fs::create_dir_all(config.parent().unwrap()).unwrap();
    std::fs::write(&config, r#"{"configurations":[{"type":"lldb-dap","request":"launch","name":"Packet","program":"${workspaceFolder}/BINARY"}]}"#
        .replace("BINARY", &binary)).unwrap();
    let mut app = app_with(&src, false);
    app.config.lldb_dap_path = Some(std::env::var("LLDB_DAP").unwrap());
    app.toggle_debug_breakpoint(line);
    app.debug_command("start");
    wait_for(&mut app, |app| app.overlays.alert.is_some());
    paint(&mut app);
    let approve = app.overlays.alert.as_ref().unwrap().parts.buttons[0];
    click(
        &mut app,
        (approve.x + approve.w / 2., approve.y + approve.h / 2.),
    );
    wait_for(&mut app, |app| !app.native_debug.variables.is_empty());
    assert_eq!(app.native_debug.execution.as_ref().unwrap().1, line);
    paint(&mut app);

    // Click the checkboxes, not the adjacent source navigation target.
    for expected in [false, true] {
        let toggle = target(
            &app,
            |h| matches!(h, Hit::Point(_, row, true) if *row == line),
        );
        click(&mut app, toggle);
        assert_eq!(
            app.editor
                .active()
                .unwrap()
                .breakpoints()
                .get(line)
                .unwrap()
                .enabled,
            expected
        );
        paint(&mut app);
    }
    wait_for(&mut app, |app| {
        app.editor
            .active()
            .unwrap()
            .breakpoints()
            .get(line)
            .unwrap()
            .verified
    });
    let initial = app.native_debug.filters[0].2;
    for expected in [!initial, initial] {
        let filter = target(&app, |h| matches!(h, Hit::Filter(0)));
        click(&mut app, filter);
        assert_eq!(app.native_debug.filters[0].2, expected);
        paint(&mut app);
    }

    let packet = target(
        &app,
        |h| matches!(h, Hit::Variable(_, name, _, child, _) if name == "packet" && *child > 0),
    );
    click(&mut app, packet);
    let has_answer = |app: &App, expected: &str| {
        app.native_debug
            .variables
            .values()
            .flatten()
            .any(|v| string(v, "name") == "answer" && string(v, "value") == expected)
    };
    wait_for(&mut app, |app| has_answer(app, "42"));
    shoot_if_asked(&mut app, "debug-cpp-variables");
    let answer = target(
        &app,
        |h| matches!(h, Hit::Variable(_, name, ..) if name == "answer"),
    );
    right_click(&mut app, answer);
    shoot_if_asked(&mut app, "debug-cpp-context");
    let set = target(
        &app,
        |h| matches!(h, Hit::Input(Input::Set(_, name)) if name == "answer"),
    );
    click(&mut app, set);
    assert_eq!(app.focus, Focus::DebugInput);
    app.native_debug.field.set_text("73");
    app.submit_debug_input();
    wait_for(&mut app, |app| has_answer(app, "73"));
    paint(&mut app);

    if app.native_debug.supports_memory_read() {
        let data = target(
            &app,
            |h| matches!(h, Hit::Variable(_, name, _, _, addr) if name == "data" && !addr.is_empty()),
        );
        right_click(&mut app, data);
        paint(&mut app);
        let inspect = target(&app, |h| matches!(h, Hit::Inspect(Inspect::ViewMemory(_))));
        click(&mut app, inspect);
        wait_for(&mut app, |app| app.native_debug.inspect.page.is_some());
        assert_eq!(app.native_debug.inspect.page.as_ref().unwrap().bytes[0], b'A');
        shoot_if_asked(&mut app, "debug-cpp-memory");
        let area = target(&app, |h| matches!(h, Hit::Area(DebugView::Memory)));
        app.on_mouse_move(area.0, area.1);
        let columns = app.native_debug.inspect.columns;
        assert!(columns > 0);
        for (offset, byte) in [(512, b'B'), (0, b'A')] {
            let rows = (offset - app.native_debug.inspect.offset) / columns as i64;
            assert!(app.debug_wheel(rows as f32));
            wait_for(&mut app, |app| {
                app.native_debug
                    .inspect
                    .page
                    .as_ref()
                    .is_some_and(|p| p.start == offset)
            });
            assert_eq!(app.native_debug.inspect.page.as_ref().unwrap().bytes[0], byte);
            paint(&mut app);
        }
    }
    let resume = target(&app, |h| matches!(h, Hit::Cmd("start")));
    click(&mut app, resume);
    wait_for(&mut app, |app| app.native_debug.phase == Phase::Idle);
    assert!(
        app.native_debug
            .console
            .iter()
            .any(|(_, line)| line.contains("accepted edit")),
        "{:?}",
        app.native_debug.console
    );
    drop(app);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn shared_debug_keys_follow_the_selected_debugger() {
    use winc_keymap::Action;
    let mut app = blank_app(false);
    app.config.terminal_enabled = Some(true);
    for (enabled, visible, native) in [(false, false, true), (true, false, false), (true, true, true)] {
        app.config.debug_enabled = Some(enabled);
        app.native_debug.visible = visible;
        let expected = if native { Action::DebugStart } else { Action::StartDebugging };
        assert_eq!(app.keyboard_action(Action::StartDebugging), expected);
        let expected = if native { Action::DebugToggleBreakpoint } else { Action::ToggleBreakpoint };
        assert_eq!(app.keyboard_action(Action::ToggleBreakpoint), expected);
    }
}
