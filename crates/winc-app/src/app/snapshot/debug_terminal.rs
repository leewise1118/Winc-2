//! Real PTY + LLDB regression. `WINC_PTY` must point to the matching helper.
use super::*;
use crate::app::native_debug::{Phase, launch::fingerprint};
use std::time::{Duration, Instant};

fn poll_until(app: &mut App, ready: impl Fn(&App) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        app.poll_terminal();
        app.poll_dap();
        if ready(app) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "phase={:?}, source={:?}, output={:?}, terminal={:?}",
            app.native_debug.phase,
            app.native_debug.execution,
            app.native_debug.console,
            app.terminal.debug_tab().map(|tab| tab
                .rows
                .iter()
                .map(|r| r.trimmed())
                .collect::<Vec<_>>())
        );
        std::thread::sleep(Duration::from_millis(12));
    }
}

#[test]
#[ignore = "requires WINC_PTY, LLDB_DAP and permission to debug a child"]
fn debug_integrated_terminal_real_session() {
    let dir = sample_folder("debug-integrated-terminal");
    let src = dir.join("interactive.rs");
    let program = format!("interactive{}", std::env::consts::EXE_SUFFIX);
    std::fs::write(
        &src,
        r#"fn main(){
    std::hint::black_box(1_i32);
    println!("read-now-{}", std::env::var("WINC_DEBUG_TEST").unwrap());
    let mut input=String::new();
    std::io::stdin().read_line(&mut input).unwrap();
    println!("received-{}",input.trim());
    std::hint::black_box(input);
}
"#,
    )
    .unwrap();
    assert!(
        std::process::Command::new("rustc")
            .current_dir(&dir)
            .arg("-g")
            .arg(&src)
            .arg("-o")
            .arg(&program)
            .status()
            .unwrap()
            .success()
    );
    let config = winc_config::debug_configs_path(&dir);
    std::fs::create_dir_all(config.parent().unwrap()).unwrap();
    std::fs::write(&config,r#"{"configurations":[{"type":"lldb-dap","name":"CLI","request":"launch","program":"${workspaceFolder}/PROGRAM","env":{"WINC_DEBUG_TEST":"a=b c"},"console":"integratedTerminal"}]}"#.replace("PROGRAM",&program)).unwrap();
    let mut app = app_with(&src, false);
    app.config.lldb_dap_path = Some(std::env::var("LLDB_DAP").unwrap());
    let adapter = winc_config::find_lldb_dap(app.config.lldb_dap_path.as_deref()).unwrap();
    let cfg = winc_config::load_debug_configs(&dir)
        .0
        .remove(0)
        .expand(&dir, Some(&src))
        .unwrap();
    app.state
        .approve_command_only(&cfg.approval_key(&dir), &fingerprint(&cfg, &adapter));
    app.toggle_debug_breakpoint(1);
    app.toggle_debug_breakpoint(6);
    app.debug_command("start");
    poll_until(&mut app, |a| {
        a.native_debug
            .execution
            .as_ref()
            .is_some_and(|(_, line, _)| *line == 1)
    });
    assert_eq!(app.native_debug.phase, Phase::Paused);
    app.debug_command("start");
    poll_until(&mut app, |a| {
        a.terminal.debug_tab().is_some_and(|tab| {
            tab.rows
                .iter()
                .any(|row| row.text.contains("read-now-a=b c"))
        })
    });
    paint(&mut app);
    app.focus_debug_terminal();
    app.terminal_commit("hello-winc\r");
    poll_until(&mut app, |a| {
        a.native_debug
            .execution
            .as_ref()
            .is_some_and(|(_, line, _)| *line == 6)
            && a.terminal.debug_tab().is_some_and(|tab| {
                tab.rows
                    .iter()
                    .any(|row| row.text.contains("received-hello-winc"))
            })
    });
    app.debug_command("start");
    poll_until(&mut app, |a| a.native_debug.phase == Phase::Idle);
    assert!(app.terminal.debug_tab().unwrap().ended.is_some());
    drop(app);
    std::fs::remove_dir_all(dir).unwrap();
}
