//! LLDB on Windows does not implement runInTerminal. Let ConPTY launch
//! the approved executable once, then attach to the PID it reports. The
//! helper retains the primary thread until configurationDone succeeds.
use super::*;

impl App {
    pub(super) fn launch_windows_terminal(&mut self) {
        let d = &mut self.native_debug;
        if !d.supports("supportsConfigurationDoneRequest") {
            d.log(winc_i18n::t!("debug-terminal-config"));
            d.stop(false);
            return;
        }
        let Some(cfg) = &d.config else { return };
        let Some(program) = &cfg.program else {
            d.log(winc_i18n::t!("debug-terminal-program"));
            d.stop(false);
            return;
        };
        let argv = std::iter::once(program)
            .chain(&cfg.args)
            .map(|s| text(s))
            .collect();
        let args = Json::object([
            ("args", Json::Array(argv)),
            ("cwd", text(cfg.cwd.as_deref().unwrap_or(""))),
            (
                "env",
                Json::object(cfg.env.iter().map(|(k, v)| (k, text(v)))),
            ),
        ]);
        self.start_held_terminal(args);
    }

    pub(in crate::app) fn attach_debug_terminal(&mut self, result: Result<u32, String>) {
        let d = &mut self.native_debug;
        if !d.allows_terminal() || matches!(d.phase, Phase::Stopping | Phase::Idle) {
            return;
        }
        match result {
            Ok(pid) if pid != 0 && d.phase == Phase::Launching => {
                let Some(cfg) = &d.config else { return };
                let mut attach = cfg.clone();
                attach.request = DebugRequest::Attach;
                attach.pid = Some(pid);
                attach.program = None;
                attach.console = winc_config::DebugConsole::Internal;
                attach.args.clear();
                attach.env.clear();
                d.request("attach", attach.arguments(), Query::Launch);
            }
            Ok(_) => {
                // No valid attach can follow. Never leave a suspended child
                // waiting for a configurationDone that will not arrive.
                d.log(winc_i18n::t!("debug-terminal-process"));
                d.stop(false);
                self.stop_debug_terminal();
            }
            Err(e) => {
                d.log(e);
                d.stop(false);
            }
        }
    }
}
