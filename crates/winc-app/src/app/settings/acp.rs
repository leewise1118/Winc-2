use super::*;
use crate::layout::{Acp, kept};
use std::{
    path::Path,
    process::Command,
    time::{Duration, Instant},
};
use winc_config::AgentProfile;

#[derive(Default)]
pub(in crate::app) struct Editor {
    draft: Option<Draft>,
    confirm: bool,
    probe: Option<u64>,
}
impl std::fmt::Debug for Editor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ACP editor")
    }
}
#[derive(Default)]
struct Draft {
    original: Option<String>,
    name: String,
    command: String,
    args: Vec<String>,
    env: Vec<String>,
}
impl Draft {
    fn profile(&self) -> Option<AgentProfile> {
        if self.command.trim().is_empty() || self.name.trim().is_empty() {
            return None;
        }
        let mut env = std::collections::BTreeMap::new();
        for line in self.env.iter().filter(|v| !v.is_empty()) {
            let (key, value) = line.split_once('=')?;
            if key.trim().is_empty()
                || key.contains('\0')
                || env
                    .keys()
                    .any(|k: &String| k.eq_ignore_ascii_case(key.trim()))
            {
                return None;
            }
            env.insert(key.trim().to_string(), value.into());
        }
        Some(AgentProfile {
            command: self.command.clone(),
            args: self
                .args
                .iter()
                .filter(|s| !s.is_empty())
                .cloned()
                .collect(),
            env,
        })
    }
}

fn expand(text: &str, root: Option<&Path>) -> Option<String> {
    let mut rest = text;
    let mut out = String::new();
    while let Some((prefix, after)) = rest.split_once("${") {
        out.push_str(prefix);
        let Some((key, tail)) = after.split_once('}') else {
            out.push_str("${");
            out.push_str(after);
            return Some(out);
        };
        match key {
            "appDir" => out.push_str(std::env::current_exe().ok()?.parent()?.to_str()?),
            "dataDir" => out.push_str(winc_config::config_path()?.parent()?.to_str()?),
            "workspaceFolder" => out.push_str(root?.to_str()?),
            _ if key.starts_with("env:") => out.push_str(&std::env::var(&key[4..]).ok()?),
            _ => {
                out.push_str("${");
                out.push_str(key);
                out.push('}');
            }
        }
        rest = tail;
    }
    out.push_str(rest);
    Some(out)
}
pub(in crate::app) fn command(p: &AgentProfile, root: Option<&Path>) -> Option<Command> {
    let mut cmd = Command::new(expand(&p.command, root)?);
    for a in &p.args {
        cmd.arg(expand(a, root)?);
    }
    for (k, v) in &p.env {
        cmd.env(k, expand(v, root)?);
    }
    Some(cmd)
}

impl App {
    pub(super) fn refresh_acp(&mut self) {
        use Acp::*;
        let mut rows = Vec::new();
        let e = &self.settings.acp;
        if let Some(d) = &e.draft {
            rows.extend([Name, Command]);
            rows.extend((0..d.args.len()).map(Arg));
            rows.push(AddArg);
            rows.extend((0..d.env.len()).map(Env));
            rows.extend([AddEnv, Test, Save, Default, Cancel]);
            if d.original.is_some() {
                rows.push(if e.confirm { Confirm } else { Delete });
            }
        } else {
            rows.extend(self.config.agent_profiles.keys().map(|k| {
                Edit(
                    kept(k),
                    self.config.agent_default_profile.as_ref() == Some(k),
                )
            }));
            rows.push(New);
        }
        self.settings.cache = None;
        self.settings.listed.acp = rows.into_iter().map(Setting::Acp).collect();
    }
    pub(super) fn acp_value(&self, a: Acp) -> Option<String> {
        let d = self.settings.acp.draft.as_ref()?;
        Some(match a {
            Acp::Name => d.name.clone(),
            Acp::Command => d.command.clone(),
            Acp::Arg(i) => d.args.get(i)?.clone(),
            Acp::Env(i) => d.env.get(i)?.clone(),
            _ => return None,
        })
    }
    pub(crate) fn acp_display(&self, a: Acp) -> Option<String> {
        let value = self.acp_value(a)?;
        if value.is_empty() {
            return None;
        }
        if matches!(a, Acp::Env(_)) {
            return Some(format!(
                "{}=••••",
                value.split_once('=').map_or("?", |p| p.0)
            ));
        }
        Some(value)
    }
    pub(in crate::app) fn browse_acp_program(&mut self) {
        use crate::app::workspace::files::{Pick, PickField};
        self.settings_cancel_field();
        self.pick(Pick::PluginInputFile {
            field: PickField::Setting(Box::new(Setting::Acp(Acp::Command))),
            dir: std::env::home_dir(),
            extensions: Default::default(),
        });
    }
    pub(in crate::app) fn commit_acp_field(&mut self, a: Acp, value: String) {
        self.settings_cancel_field();
        let e = &mut self.settings.acp;
        e.confirm = false;
        let Some(d) = &mut e.draft else { return };
        match a {
            Acp::Name => d.name = value,
            Acp::Command => d.command = value,
            Acp::Arg(i) if i < d.args.len() => d.args[i] = value,
            Acp::Env(i) if i < d.env.len() => d.env[i] = value,
            _ => {}
        }
        self.refresh_acp();
    }
    pub(super) fn acp_action(&mut self, a: Acp) {
        use Acp::*;
        let mut focus = New;
        let mut edit = false;
        let e = &mut self.settings.acp;
        match a {
            New | Edit(..) => {
                let mut draft = Draft::default();
                if let Edit(n, _) = a {
                    let Some(p) = self.config.agent_profiles.get(n) else {
                        return;
                    };
                    draft = Draft {
                        original: Some(n.into()),
                        name: n.into(),
                        command: p.command.clone(),
                        args: p.args.clone(),
                        env: p.env.iter().map(|(k, v)| format!("{k}={v}")).collect(),
                    };
                }
                e.draft = Some(draft);
                e.confirm = false;
                focus = Name;
                edit = a == New;
            }
            Cancel => {
                e.draft = None;
                e.confirm = false;
            }
            AddArg | AddEnv => {
                let Some(d) = &mut e.draft else { return };
                focus = if a == AddArg {
                    d.args.push(String::new());
                    Arg(d.args.len() - 1)
                } else {
                    d.env.push(String::new());
                    Env(d.env.len() - 1)
                };
                e.confirm = false;
                edit = true;
            }
            Delete => {
                e.confirm = true;
                focus = Confirm;
            }
            Confirm if e.confirm => {
                let Some(name) = e.draft.take().and_then(|d| d.original) else {
                    return;
                };
                self.config.agent_profiles.remove(&name);
                if self.config.agent_default_profile.as_ref() == Some(&name) {
                    self.config.agent_default_profile = None;
                }
                e.confirm = false;
                self.save_config();
            }
            Test | Save | Default => {
                let Some(d) = &e.draft else { return };
                let Some(profile) = d.profile().filter(|_| {
                    d.original.as_ref() == Some(&d.name)
                        || !self.config.agent_profiles.contains_key(&d.name)
                }) else {
                    self.show_settings_error(t!("settings-acp-invalid"));
                    return;
                };
                if a == Test {
                    return self.probe_acp(profile);
                }
                let mut draft = e.draft.take().unwrap();
                let name = std::mem::take(&mut draft.name);
                if let Some(old) = &draft.original {
                    self.config.agent_profiles.remove(old);
                }
                if a == Default
                    || self.config.agent_default_profile.is_none()
                    || self.config.agent_default_profile == draft.original
                {
                    self.config.agent_default_profile = Some(name.clone());
                }
                focus = Edit(
                    kept(&name),
                    self.config.agent_default_profile.as_ref() == Some(&name),
                );
                self.config.agent_profiles.insert(name, profile);
                self.save_config();
                self.flash(t!("settings-acp-saved"));
            }
            _ => return,
        }
        if matches!(a, Save | Default | Confirm) {
            self.refresh_agent_profiles();
        }
        self.refresh_acp();
        self.settings.selected = Setting::Acp(focus);
        self.settings_scroll_into_view();
        if edit {
            self.settings_start_editing(Setting::Acp(focus));
        }
        self.request_redraw();
    }
    fn probe_acp(&mut self, p: AgentProfile) {
        if self.settings.acp.probe.is_some() {
            self.flash(t!("settings-acp-testing"));
            return;
        }
        let root = self
            .settings
            .lsp_context
            .as_ref()
            .map(|(_, path)| path.as_path())
            .or_else(|| self.editor.root());
        let Some(cmd) = command(&p, root) else {
            self.show_settings_error(t!("settings-acp-missing"));
            return;
        };
        let cwd = root
            .map(Path::to_owned)
            .or_else(std::env::home_dir)
            .unwrap_or_default();
        let Some(proxy) = self.link.proxy.clone() else {
            return;
        };
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.settings.acp.probe = Some(id);
        self.flash(t!("settings-acp-testing"));
        winc_editor::background::spawn(move || {
            let client = winc_acp::AsyncClient::start(cmd, cwd, || {});
            let start = Instant::now();
            let ok = 'probe: loop {
                for event in client.drain() {
                    match event {
                        winc_acp::Event::Connected { .. } => break 'probe true,
                        winc_acp::Event::Error { .. } | winc_acp::Event::Disconnected { .. } => {
                            break 'probe false;
                        }
                        _ => {}
                    }
                }
                if start.elapsed() > Duration::from_secs(15) {
                    break false;
                }
                std::thread::sleep(Duration::from_millis(60));
            };
            let _ = proxy.send_event(UserEvent::AcpProbe(id, ok));
        });
    }
    pub(in crate::app) fn acp_result(&mut self, id: u64, ok: bool) {
        if self.settings.acp.probe == Some(id) {
            self.settings.acp.probe = None;
            self.show_settings_error(if ok {
                t!("settings-acp-ok")
            } else {
                t!("settings-acp-fail")
            });
            self.request_redraw();
        }
    }
}

#[test]
fn agent_profile_expands_arguments_without_shell_parsing() {
    let root = Path::new("work dir");
    assert_eq!(
        expand("${workspaceFolder}/hello world", Some(root)).unwrap(),
        "work dir/hello world"
    );
    assert_eq!(expand("${workspaceFolder}", None), None);
    assert_eq!(expand("${unknown}", None).unwrap(), "${unknown}");
    assert_eq!(expand("${env:PATH}", None), std::env::var("PATH").ok());
    assert!(expand("${appDir}/agent", None).unwrap().ends_with("/agent"));
}
