//! 本机附加进程选择器。只列进程号和名称，避免在界面或日志中暴露命令行参数。
//! 选择器关闭就丢弃接收端；已取消的请求不会覆盖下一次选择的结果。
use crate::app::{App, Focus, UserEvent};
use std::process::Command;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use winc_i18n::t;

type ProcessLoad = Receiver<Result<Vec<(u32, String)>, String>>;

pub(crate) struct ProcessList {
    pub(crate) rows: Vec<(u32, String)>,
    loading: Option<ProcessLoad>,
}
impl ProcessList {
    pub(crate) fn loading(&self) -> bool {
        self.loading.is_some()
    }
    pub(crate) fn filter(&self, query: &str) -> Vec<usize> {
        let query = query.trim().to_lowercase();
        let mut hits = Vec::new();
        for (index, (pid, name)) in self.rows.iter().enumerate() {
            let id = pid.to_string();
            if id == query {
                hits.insert(0, index);
            } else if query.is_empty()
                || id.contains(&query)
                || name.to_lowercase().contains(&query)
            {
                hits.push(index);
            }
        }
        hits
    }
}

#[cfg(windows)]
fn command() -> Command {
    use std::os::windows::process::CommandExt;
    // 固定系统工具的绝对路径，不在工作区中搜索同名可执行文件。
    let mut exe = std::path::PathBuf::from(
        std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into()),
    );
    exe.push(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    let mut cmd = Command::new(exe);
    cmd.creation_flags(0x0800_0000).args([
        "-NoLogo","-NoProfile","-NonInteractive","-Command",
        "[Console]::OutputEncoding=[Text.UTF8Encoding]::new($false); [Diagnostics.Process]::GetProcesses() | ForEach-Object { if ($_.Id -ne $PID) { '{0} {1}.exe' -f $_.Id,$_.ProcessName } }"
    ]);
    cmd
}
#[cfg(not(windows))]
fn command() -> Command {
    let mut cmd = Command::new("/bin/ps");
    cmd.args(["-A", "-o", "pid=", "-o", "comm="]);
    cmd
}

fn parse(stdout: &str, own: u32) -> Vec<(u32, String)> {
    let mut rows: Vec<_> = stdout
        .lines()
        .filter_map(|line| {
            let (pid, name) = line.trim().split_once(char::is_whitespace)?;
            let pid = pid.parse::<u32>().ok()?;
            let name = name.trim();
            (pid != 0 && pid != own && !name.is_empty()).then(|| (pid, name.to_owned()))
        })
        .collect();
    rows.sort_by_cached_key(|(id, name)| (name.to_lowercase(), *id));
    rows
}
fn processes() -> Result<Vec<(u32, String)>, String> {
    let output = command().output().map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err(output.status.to_string());
    }
    Ok(parse(
        &String::from_utf8_lossy(&output.stdout),
        std::process::id(),
    ))
}

impl App {
    pub(super) fn pick_debug_process(&mut self) {
        self.finish_name_input();
        if self.overlays.picker.open {
            self.close_picker();
        }
        let (tx, rx) = mpsc::channel();
        let picker = &mut self.overlays.picker;
        picker.process = Some(ProcessList {
            rows: Vec::new(),
            loading: Some(rx),
        });
        picker.open = true;
        picker.doc = self.editor.active().map(|d| d.id);
        picker.input.set_text("");
        picker.default = None;
        self.set_focus(Focus::Picker);
        self.picker_refresh();
        self.relayout();
        self.reset_blink();
        self.request_redraw();
        let proxy = self.link.proxy.clone();
        winc_editor::background::spawn_blocking(move || {
            if tx.send(processes()).is_ok()
                && let Some(proxy) = proxy
            {
                let _ = proxy.send_event(UserEvent::Dap);
            }
        });
    }
    pub(super) fn poll_debug_process(&mut self) {
        let Some(list) = self.overlays.picker.process.as_mut() else {
            return;
        };
        let Some(rx) = &list.loading else { return };
        let result = match rx.try_recv() {
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err(t!("debug-process-error").to_owned()),
            Ok(result) => result,
        };
        list.loading = None;
        match result {
            Ok(rows) => {
                list.rows = rows;
                self.picker_refresh();
                self.relayout();
                self.request_redraw();
            }
            Err(error) => {
                self.native_debug.log(error);
                self.close_picker();
                self.flash(t!("debug-process-error"));
            }
        }
    }
    pub(in crate::app) fn process_picker_accept(&mut self) {
        let p = &mut self.overlays.picker;
        let Some(&hit) = p.hits.get(p.selected) else {
            return;
        };
        let Some(&(pid, _)) = p.process.as_ref().and_then(|list| list.rows.get(hit)) else {
            return;
        };
        p.process = None;
        self.close_picker();
        self.debug_pid(Some(pid));
    }
    pub(in crate::app) fn cancel_process_picker(&mut self) {
        if self.overlays.picker.process.take().is_some() {
            self.debug_pid(None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn process_list_filters_by_name_or_pid_and_skips_self() {
        let rows = parse(
            "  135 Paint Studio.exe\r\n42 winc.exe\n 0 system\n  35 数据.exe\nbad\n55 other\r\n",
            42,
        );
        let list = ProcessList {
            rows,
            loading: None,
        };
        assert_eq!(list.rows.len(), 3);
        assert_eq!(list.filter("STUDIO"), [1]);
        assert_eq!(list.filter("数据"), [2]);
        assert_eq!(list.filter("35"), [2, 1]);
        assert!(list.filter("winc").is_empty());
    }
    #[test]
    #[ignore = "requires local process enumeration"]
    fn process_list_local_smoke() {
        let rows = processes().unwrap();
        assert!(!rows.is_empty());
        assert!(
            rows.iter()
                .all(|(id, name)| *id > 0 && *id != std::process::id() && !name.is_empty())
        );
    }
}
