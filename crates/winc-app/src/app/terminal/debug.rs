//! DAP reverse requests use a separate helper, so restarting a shell or
//! rearranging the user's regular terminals cannot redirect debug input.
use super::*;
use crate::app::native_debug::Phase;
use crate::app::native_debug::layout::{DebugDock, DebugView, Placement};
use winc_config::{NativeDebugConfig as DebugConfig, Json};

#[derive(Clone, Copy)]
enum Pending {
    Reverse(u32),
    #[cfg(windows)]
    Suspended,
}

pub(super) struct DebugPty {
    session: u64,
    request: Option<Pending>,
    spawn: Option<ToHelper>,
    client: Option<Client>,
    tab: TermTab,
}

impl DebugPty {
    fn close(&mut self) {
        if let Some(client) = self.client.take() {
            // Stop the whole debug job, including children that detached from
            // ConPTY. Closing a regular terminal intentionally preserves them.
            client.send(&ToHelper::Stop { tab: self.tab.id });
            client.send(&ToHelper::Close { tab: self.tab.id });
        }
        self.spawn = None;
    }
}

impl Drop for DebugPty {
    fn drop(&mut self) {
        self.close();
    }
}

impl TerminalPanel {
    pub(crate) fn debug_tab(&self) -> Option<&TermTab> {
        self.debug_pty.as_ref().map(|d| &d.tab)
    }

    pub(in crate::app) fn input_tab(&self) -> Option<&TermTab> {
        if self.debug_focused {
            self.debug_tab()
        } else {
            self.tab()
        }
    }

    pub(crate) fn debug_resize(&mut self, size: Size) {
        self.debug_drawn = true;
        let Some(d) = self.debug_pty.as_mut() else {
            return;
        };
        if d.tab.size == size || d.tab.ended.is_some() {
            return;
        }
        d.tab.size = size;
        if let Some(ToHelper::Spawn { size: initial, .. }) = &mut d.spawn {
            *initial = size;
        } else if let Some(c) = &d.client {
            c.send(&ToHelper::Resize {
                tab: d.tab.id,
                size,
            });
        }
    }
}

// Never treat an adapter request as an independent approval. The only
// additional command permitted is the approved LLDB executable in launcher
// mode. Its transport arguments must precede the exact approved target.
fn approved_runner(args: &Json, cfg: &DebugConfig, adapter: &std::path::Path) -> bool {
    let Some(program) = cfg.program.as_deref() else {
        return false;
    };
    let Some(cwd) = cfg.cwd.as_deref() else {
        return false;
    };
    if args.get("cwd").and_then(Json::as_str) != Some(cwd) || cwd.is_empty() {
        return false;
    }
    let env = Json::object(cfg.env.iter().map(|(k, v)| (k, Json::String(v.clone()))));
    if !args.get("env").map_or(cfg.env.is_empty(), |v| v == &env) {
        return false;
    }
    let Some(argv) = args.get("args").and_then(Json::as_array) else {
        return false;
    };
    let Some(prefix_len) = argv.len().checked_sub(cfg.args.len() + 1) else {
        return false;
    };
    let (prefix, target) = argv.split_at(prefix_len);
    if !target
        .iter()
        .map(Json::as_str)
        .eq(std::iter::once(Some(program)).chain(cfg.args.iter().map(|s| Some(s.as_str()))))
    {
        return false;
    }
    if prefix.is_empty() {
        return true;
    }
    if !adapter.is_absolute() || prefix[0].as_str() != adapter.to_str() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::FileTypeExt;
        let Some(flags) = prefix[1..]
            .iter()
            .map(Json::as_str)
            .collect::<Option<Vec<_>>>()
        else {
            return false;
        };
        let fifo = match flags.as_slice() {
            ["--comm-file", path, "--launch-target"] => path,
            [
                "--comm-file",
                path,
                "--debugger-pid",
                pid,
                "--launch-target",
            ]
            | [
                "--debugger-pid",
                pid,
                "--comm-file",
                path,
                "--launch-target",
            ] if pid.parse::<u32>().is_ok_and(|id| id > 0) => path,
            _ => return false,
        };
        return std::path::Path::new(fifo).is_absolute()
            && std::fs::symlink_metadata(fifo).is_ok_and(|m| m.file_type().is_fifo());
    }
    #[cfg(not(unix))]
    false
}

fn runner(args: &Json, tab: u16, size: Size) -> Result<ToHelper, String> {
    if args
        .get("argsCanBeInterpretedByShell")
        .and_then(Json::as_bool)
        == Some(true)
        || args
            .get("kind")
            .and_then(Json::as_str)
            .is_some_and(|s| s != "integrated")
    {
        return Err("Only an integrated terminal with literal arguments is supported".into());
    }
    let bytes = |v: &Json| {
        v.as_str()
            .filter(|s| !s.contains(char::from(0)))
            .map(|s| s.as_bytes().to_vec())
            .ok_or("Invalid terminal argument")
    };
    let argv = args
        .get("args")
        .and_then(Json::as_array)
        .ok_or("Missing command")?;
    let (program, argv) = argv.split_first().ok_or("Missing program")?;
    let program = bytes(program)?;
    if program.is_empty() {
        return Err("Empty program".into());
    }
    let cwd = bytes(args.get("cwd").ok_or("Missing working directory")?)?;
    let mut env = helper::environment(false, &python::TermPython::Off, false);
    let mut overrides = Vec::new();
    if let Some(extra) = args.get("env") {
        for (key, val) in extra.as_object().ok_or("Invalid environment")? {
            if key.is_empty() || key.contains('=') || key.contains(char::from(0)) {
                return Err("Invalid environment key".into());
            }
            env.retain(|(name, _)| {
                if cfg!(windows) {
                    !name.eq_ignore_ascii_case(key.as_bytes())
                } else {
                    name != key.as_bytes()
                }
            });
            if !matches!(val, Json::Null) {
                overrides.push((key.as_bytes().to_vec(), bytes(val)?));
            }
        }
    }
    Ok(ToHelper::Spawn {
        suspended: false,
        overrides,
        tab,
        program: Some(program),
        args: argv.iter().map(bytes).collect::<Result<_, _>>()?,
        login: false,
        cwd,
        env,
        scrollback: 0,
        size,
        integration: None,
        banner: vec![],
        replay: vec![],
        record: None,
    })
}

impl App {
    pub(crate) fn native_debug_terminal(&mut self, seq: u32, args: Json) {
        // The Windows path already owns a suspended target. A reverse
        // request must never create another process in the same session.
        if cfg!(windows) {
            self.debug_terminal_result(seq, Err("Unexpected runInTerminal on Windows".into()));
            return;
        }
        self.spawn_debug_terminal(Pending::Reverse(seq), args);
    }

    #[cfg(windows)]
    pub(in crate::app) fn start_held_terminal(&mut self, args: Json) {
        self.spawn_debug_terminal(Pending::Suspended, args);
    }

    #[cfg(windows)]
    pub(in crate::app) fn resume_held_terminal(&self) {
        if let Some(pty) = &self.terminal.debug_pty
            && pty.session == self.native_debug.session_id
            && let Some(client) = &pty.client
        {
            client.send(&ToHelper::Resume { tab: pty.tab.id });
        }
    }

    fn terminal_started(&mut self, request: Pending, result: Result<u32, String>) {
        match request {
            Pending::Reverse(seq) => self.debug_terminal_result(
                seq,
                result.map(|pid| Json::object([("processId", Json::Number(f64::from(pid)))])),
            ),
            #[cfg(windows)]
            Pending::Suspended => self.attach_debug_terminal(result),
        }
    }

    fn spawn_debug_terminal(&mut self, request: Pending, args: Json) {
        if self.native_debug.phase != Phase::Launching
            || !self
                .native_debug
                .config
                .as_ref()
                .is_some_and(|cfg| approved_runner(&args, cfg, &self.native_debug.adapter))
        {
            self.terminal_started(
                request,
                Err(winc_i18n::t!("debug-terminal-mismatch").into()),
            );
            return;
        }
        if self
            .terminal
            .debug_pty
            .as_ref()
            .is_some_and(|d| d.client.is_some() || d.session == self.native_debug.session_id)
        {
            self.terminal_started(request, Err(winc_i18n::t!("debug-terminal-active").into()));
            return;
        }
        let id = self.terminal.next_id.wrapping_add(1);
        let size = Size {
            cols: 80,
            rows: 24,
            ..Size::default()
        };
        let start = || -> Result<DebugPty, String> {
            #[allow(unused_mut)]
            let mut spawn = runner(&args, id, size)?;
            #[cfg(windows)]
            if let ToHelper::Spawn { suspended, .. } = &mut spawn {
                *suspended = matches!(request, Pending::Suspended);
            }
            let path =
                helper::helper_path().ok_or_else(|| t!("terminal-helper-missing").to_owned())?;
            let proxy = self.link.proxy.clone();
            let client = Client::start(&path, move || {
                if let Some(p) = &proxy {
                    let _ = p.send_event(UserEvent::Terminal);
                }
            })
            .map_err(|e| e.to_string())?;
            Ok(DebugPty {
                session: self.native_debug.session_id,
                request: Some(request),
                spawn: Some(spawn),
                client: Some(client),
                tab: TermTab::new(id, size),
            })
        };
        match start() {
            Err(e) => self.terminal_started(request, Err(e)),
            Ok(pty) => {
                self.terminal.next_id = id;
                self.terminal.debug_pty = Some(pty);
                match self.native_debug.layout.select(DebugView::Terminal) {
                    Some(DebugDock::LeftSidebar) => self.show_debug_sidebar(false),
                    Some(DebugDock::RightSidebar) => self.show_debug_sidebar(true),
                    dock => {
                        if dock.is_none() {
                            self.native_debug.layout.place(
                                DebugView::Terminal,
                                Placement::Split(DebugDock::BottomPanel),
                            );
                        }
                        self.show_debug_panel();
                    }
                }
                self.focus_debug_terminal();
            }
        }
    }

    pub(crate) fn focus_debug_terminal(&mut self) {
        if self.terminal.debug_tab().is_some_and(|t| t.ended.is_none()) {
            self.set_focus(Focus::Terminal);
            self.terminal.debug_focused = true;
            self.request_redraw();
        }
    }

    pub(super) fn debug_input(&self, bytes: &[u8]) {
        let Some(d) = &self.terminal.debug_pty else {
            return;
        };
        let Some(client) = &d.client else { return };
        if d.session != self.native_debug.session_id || d.request.is_some() || d.tab.ended.is_some() {
            return;
        }
        let mut rest = bytes.len() as u64;
        for chunk in bytes.chunks(INPUT_CHUNK) {
            rest -= chunk.len() as u64;
            client.send(&ToHelper::Input {
                tab: d.tab.id,
                bytes: chunk.to_vec(),
                rest,
            });
        }
    }

    pub(super) fn poll_debug_terminal(&mut self) {
        while let Some(d) = self.terminal.debug_pty.as_mut() {
            let Some(c) = &d.client else { return };
            if d.session != self.native_debug.session_id
                || matches!(self.native_debug.phase, Phase::Stopping | Phase::Idle) && d.request.is_some()
            {
                self.stop_debug_terminal();
                return;
            }
            match c.poll() {
                Poll::Empty => return,
                Poll::Closed => {
                    self.debug_terminal_disconnected();
                    return;
                }
                Poll::Message(message) => match message {
                    FromHelper::Hello { magic, version, .. }
                        if magic == MAGIC && version == VERSION =>
                    {
                        if let Some(spawn) = d.spawn.take() {
                            c.send(&ToHelper::Theme(theme_colors(&self.palette)));
                            c.send(&spawn);
                        }
                    }
                    FromHelper::Spawned { pid, tab } if tab == d.tab.id => {
                        if let Some(request) = d.request.take() {
                            self.terminal_started(request, Ok(pid));
                        }
                    }
                    FromHelper::Frame { frame, tab } if tab == d.tab.id => {
                        d.tab.apply(frame);
                        c.send(&ToHelper::Credit { tab });
                        self.request_redraw();
                    }
                    FromHelper::Failed { error, program, .. } => {
                        let message = format!("{program}: {error}");
                        if let Some(request) = d.request.take() {
                            self.terminal_started(request, Err(message));
                        } else {
                            #[cfg(windows)]
                            self.attach_debug_terminal(Err(message));
                        }
                        self.stop_debug_terminal();
                        return;
                    }
                    FromHelper::Exited { code, .. } => {
                        // The helper can send the final frame after Exited.
                        d.tab.ended = Some(TabEnd::Exited(code));
                        if self.terminal.debug_focused {
                            self.set_focus(Focus::Editor);
                        }
                        self.request_redraw();
                    }
                    FromHelper::Hello { .. } | FromHelper::Disconnected { .. } => {
                        self.debug_terminal_disconnected();
                        return;
                    }
                    _ => {}
                },
            }
        }
    }

    fn debug_terminal_disconnected(&mut self) {
        let unexpected = self.terminal.debug_tab().is_some_and(|t| t.ended.is_none());
        self.stop_debug_terminal();
        if unexpected && !matches!(self.native_debug.phase, Phase::Idle | Phase::Stopping) {
            self.native_debug.stop(false);
        }
    }

    pub(crate) fn stop_debug_terminal(&mut self) {
        let Some(d) = self.terminal.debug_pty.as_mut() else {
            return;
        };
        d.close();
        d.tab.ended.get_or_insert(TabEnd::Disconnected);
        if let Some(seq) = d.request.take()
            && d.session == self.native_debug.session_id
        {
            self.terminal_started(seq, Err(winc_i18n::t!("debug-terminal-closed").into()));
        }
        if self.terminal.debug_focused {
            self.set_focus(Focus::Editor);
        }
        self.request_redraw();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dap_runner_requires_the_approved_target_directory_and_environment() {
        let adapter = std::path::Path::new("/bin/lldb-dap");
        let cfg = winc_config::parse_debug_configs(std::path::Path::new("debug.json"),
            r#"{"configurations":[{"type":"lldb-dap","name":"CLI","request":"launch","program":"demo","args":["ok"],"cwd":"src","env":{"LANG":"C"},"console":"integratedTerminal"}]}"#).0.remove(0);
        let approved = r#"{"args":["demo","ok"],"cwd":"src","env":{"LANG":"C"}}"#;
        assert!(approved_runner(
            &Json::parse(approved).unwrap(),
            &cfg,
            adapter
        ));
        for (from, to) in [
            ("demo", "other"),
            ("ok", "different"),
            ("src", "elsewhere"),
            ("LANG", "LD_PRELOAD"),
            (r#""C""#, "null"),
            (r#""demo""#, r#""/bin/sh","-c","demo""#),
            (r#""demo""#, r#""/bin/lldb-dap","--other","demo""#),
        ] {
            let changed = Json::parse(&approved.replace(from, to)).unwrap();
            assert!(!approved_runner(&changed, &cfg, adapter));
        }
    }

    #[test]
    fn dap_runner_keeps_literal_arguments_and_environment() {
        let request=Json::parse(r#"{"cwd":"foo bar","args":["abc def","x & y","","$HOME"],"env":{"WINC_PROMPT":null,"CUSTOM":"X Y"}}"#).unwrap();
        let ToHelper::Spawn {
            program,
            args,
            cwd,
            env,
            overrides,
            login,
            integration,
            ..
        } = runner(&request, 1, Size::default()).unwrap()
        else {
            panic!()
        };
        assert_eq!(program.unwrap(), b"abc def");
        assert_eq!(args, vec![b"x & y".to_vec(), vec![], b"$HOME".to_vec()]);
        assert_eq!(cwd, b"foo bar");
        assert!(!env.iter().any(|(k, _)| k == b"WINC_PROMPT"));
        assert!(overrides.iter().any(|(k, v)| k == b"CUSTOM" && v == b"X Y"));
        assert!(!login && integration.is_none());
    }
    #[test]
    fn dap_runner_rejects_shell_or_empty_program() {
        for request in [
            r#"{"cwd":".","args":[""]}"#,
            r#"{"cwd":".","args":["x"],"argsCanBeInterpretedByShell":true}"#,
            r#"{"cwd":".","args":["x"],"kind":"external"}"#,
        ] {
            assert!(runner(&Json::parse(request).unwrap(), 1, Size::default()).is_err());
        }
    }
}
