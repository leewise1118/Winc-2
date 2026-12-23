//! Project debug configurations. Only the user configuration may select the adapter binary.

use std::io;
use std::path::{Path, PathBuf};
use winc_backend::fs;
use winc_i18n::t;

use crate::{
    ConfigProblem, Json,
    problem::{self, Problems},
    run,
};

mod expand;
#[cfg(test)]
mod tests;
pub use expand::{find_codelldb, find_lldb_dap};

/// How the adapter should acquire its target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DebugRequest {
    /// Start a new process.
    Launch,
    /// Attach to an existing process.
    Attach,
}

impl DebugRequest {
    /// DAP request command.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Launch => "launch",
            Self::Attach => "attach",
        }
    }
}

/// Destination for the debuggee's standard streams.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DebugConsole {
    /// Adapter output events.
    Internal,
    /// Delegate to Winc via the DAP reverse request.
    IntegratedTerminal,
}

/// A single configuration from the project's debug.json file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DebugConfig {
    /// Display name, unique within this file.
    pub name: String,
    /// Adapter identifier, never a path.
    pub adapter_type: String,
    /// Launch or attach.
    pub request: DebugRequest,
    /// Launch executable or optional attach target name.
    pub program: Option<String>,
    /// Arguments as separate strings.
    pub args: Vec<String>,
    /// Working directory, defaulting to the workspace root.
    pub cwd: Option<String>,
    /// Environment overrides sorted by key.
    pub env: Vec<(String, String)>,
    /// Request a stop on entry.
    pub stop_on_entry: bool,
    /// Program I/O destination.
    pub console: DebugConsole,
    /// Commands run during debugger initialization.
    pub init_commands: Vec<String>,
    /// Commands run before launch or attach.
    pub pre_run_commands: Vec<String>,
    /// Optional source languages for adapters such as CodeLLDB (e.g. `["rust"]`).
    pub source_languages: Vec<String>,
    /// Existing process. If both target fields are absent, prompt for a PID.
    pub pid: Option<u32>,
}

impl DebugConfig {
    /// Scope a persisted approval to the project and configuration. Encoding
    /// the display name as one component prevents absolute names escaping root.
    pub fn approval_key(&self, root: &Path) -> PathBuf {
        use std::fmt::Write;
        let mut name = String::with_capacity(self.name.len() * 2);
        for byte in self.name.as_bytes() {
            let _ = write!(name, "{byte:02x}");
        }
        debug_configs_path(root).join(name)
    }

    /// Length-prefixed identity for the exact launch/attach data. Expand and select
    /// the PID before requesting approval. Never log this value (it includes env).
    pub fn approval(&self) -> String {
        let mut text = String::from("winc-debug-v1:");
        for part in [
            &self.adapter_type,
            self.request.as_str(),
            &self.arguments().compact(),
        ] {
            text.push_str(&part.len().to_string());
            text.push(':');
            text.push_str(part);
        }
        text
    }

    /// LLDB DAP arguments, excluding Winc-only metadata.
    pub fn arguments(&self) -> Json {
        let mut args = std::collections::BTreeMap::new();
        for (key, value) in [("program", &self.program), ("cwd", &self.cwd)] {
            if let Some(value) = value {
                args.insert(key, Json::String(value.clone()));
            }
        }
        for (key, values) in [
            ("args", &self.args),
            ("initCommands", &self.init_commands),
            ("preRunCommands", &self.pre_run_commands),
        ] {
            args.insert(
                key,
                Json::Array(values.iter().cloned().map(Json::String).collect()),
            );
        }
        if !self.source_languages.is_empty() {
            args.insert(
                "sourceLanguages",
                Json::Array(
                    self.source_languages
                        .iter()
                        .cloned()
                        .map(Json::String)
                        .collect(),
                ),
            );
        }
        args.insert(
            "env",
            if self.adapter_type == "codelldb" {
                Json::object(
                    self.env
                        .iter()
                        .map(|(k, v)| (k.as_str(), Json::String(v.clone()))),
                )
            } else {
                // Older LLDB adapters silently ignore object-form environment
                // overrides, including when constructing runInTerminal requests.
                Json::Array(
                    self.env
                        .iter()
                        .map(|(k, v)| Json::String(format!("{k}={v}")))
                        .collect(),
                )
            },
        );
        args.insert("stopOnEntry", Json::Bool(self.stop_on_entry));
        if let Some(pid) = self.pid {
            args.insert("pid", Json::Number(pid.into()));
        }
        let terminal = self.console == DebugConsole::IntegratedTerminal;
        // A PTY resize delivers SIGWINCH to the foreground process group.
        // LLDB otherwise interrupts interactive input when the dock is resized.
        #[cfg(unix)]
        if terminal && self.request == DebugRequest::Launch {
            args.insert(
                "postRunCommands",
                Json::Array(vec![Json::String(
                    "process handle -s false -n false -p true SIGWINCH".into(),
                )]),
            );
        }
        // LLVM versions before the console setting used runInTerminal.
        args.insert("runInTerminal", Json::Bool(terminal));
        args.insert(
            "console",
            Json::String(
                if terminal {
                    "integratedTerminal"
                } else {
                    "internalConsole"
                }
                .into(),
            ),
        );
        Json::object(args)
    }
}

/// Path to the project debugging configuration.
pub fn debug_configs_path(root: &Path) -> PathBuf {
    root.join(".winc").join("debug.json")
}

/// Read local or remote configurations on a worker. A missing file is normal.
pub fn load_debug_configs(root: &Path) -> (Vec<DebugConfig>, Vec<ConfigProblem>) {
    let path = debug_configs_path(root);
    match fs::read_to_string(&path) {
        Ok(text) => parse_debug_configs(&path, &text),
        Err(e) if fs::is_absent(&e) => Default::default(),
        Err(e) => (
            vec![],
            vec![ConfigProblem::file(
                &path,
                t!("config-run-read-failed", error = e.to_string()),
            )],
        ),
    }
}

/// Create a starter configuration without replacing existing work.
///
/// # Errors
/// Returns backend errors creating the directory or file.
pub fn create_debug_configs(root: &Path) -> io::Result<bool> {
    let path = debug_configs_path(root);
    fs::create_dir_all(root.join(".winc"))?;
    let template = include_str!("../debug.example.jsonc");
    let suffix = if cfg!(windows) && !winc_backend::is_remote(root) {
        ".exe"
    } else {
        ""
    };
    match fs::create_new(
        path,
        template
            .replace("myapp", &format!("myapp{suffix}"))
            .as_bytes(),
    ) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(false),
        Err(e) => Err(e),
    }
}

/// Parse JSONC, retaining unrelated valid entries when an item is malformed.
pub fn parse_debug_configs(path: &Path, source: &str) -> (Vec<DebugConfig>, Vec<ConfigProblem>) {
    let root = match problem::root(path, source) {
        Ok(value) => value,
        Err(p) => return (vec![], p),
    };
    let mut pending = problem::Pending::default();
    let mut problems = pending.root();
    let mut configs: Vec<DebugConfig> = Vec::new();
    for key in root.as_object().into_iter().flatten().map(|(k, _)| k) {
        if key != run::CONFIGURATIONS {
            problems.key(key).unknown(
                key,
                [run::CONFIGURATIONS],
                t!("config-run-unsupported-key", key = key.as_str()),
            );
        }
    }
    let p = &mut problems.key(run::CONFIGURATIONS);
    match root.get(run::CONFIGURATIONS) {
        Some(Json::Array(items)) => {
            for (i, item) in items.iter().enumerate() {
                let entry = &mut p.index(i);
                if let Some(cfg) = parse_entry(item, entry) {
                    if configs.iter().any(|c| c.name == cfg.name) {
                        entry
                            .key("name")
                            .with_value(t!("config-run-duplicate-name", name = cfg.name.as_str()));
                    } else {
                        configs.push(cfg);
                    }
                }
            }
        }
        Some(_) => p.push(t!("config-not-array", name = run::CONFIGURATIONS)),
        None => p.on_key(t!("config-missing-field", key = run::CONFIGURATIONS)),
    }
    (configs, pending.finish(path, source))
}

const FIELDS: &[&str] = &[
    "name",
    "type",
    "request",
    "program",
    "cwd",
    "args",
    "env",
    "initCommands",
    "preRunCommands",
    "sourceLanguages",
    "pid",
    "stopOnEntry",
    "console",
];

fn choice(item: &Json, key: &str, options: &[&str], p: &mut Problems) -> Option<String> {
    let value = run::required(item, key, p)?;
    if options.contains(&value.as_str()) {
        return Some(value);
    }
    p.key(key).push(t!(
        "config-plugin-not-one-of",
        key = key,
        value = value.as_str(),
        values = options.join(", ")
    ));
    None
}

fn parse_entry(item: &Json, p: &mut Problems) -> Option<DebugConfig> {
    let Some(fields) = item.as_object() else {
        p.push(t!("config-not-object", name = "configurations[]"));
        return None;
    };
    let mut valid = true;
    for key in fields.keys().filter(|k| !FIELDS.contains(&k.as_str())) {
        p.key(key).unknown(
            key,
            FIELDS.iter().copied(),
            t!("config-run-unsupported-key", key = key.as_str()),
        );
        valid = false;
    }
    let name = run::required(item, "name", p)?;
    let adapter_type = choice(item, "type", &["lldb-dap", "codelldb"], p)?;
    let request = match choice(item, "request", &["launch", "attach"], p)?.as_str() {
        "launch" => DebugRequest::Launch,
        _ => DebugRequest::Attach,
    };
    let program = if request == DebugRequest::Launch || fields.contains_key("program") {
        Some(run::required(item, "program", p)?)
    } else {
        None
    };
    let cwd = if fields.contains_key("cwd") {
        Some(run::required(item, "cwd", p)?)
    } else {
        None
    };
    let pid = if let Some(value) = item.get("pid") {
        if request != DebugRequest::Attach {
            p.key("pid")
                .on_key(t!("config-run-unsupported-key", key = "pid"));
            return None;
        }
        let Some(n) = value
            .as_number()
            .filter(|n| n.fract() == 0.0 && (1.0..=f64::from(u32::MAX)).contains(n))
        else {
            p.key("pid").push(t!(
                "config-plugin-range",
                key = "pid",
                min = 1,
                max = u32::MAX
            ));
            return None;
        };
        Some(n as u32)
    } else {
        None
    };
    let console = if fields.contains_key("console")
        && choice(
            item,
            "console",
            &["internalConsole", "integratedTerminal"],
            p,
        )? == "integratedTerminal"
    {
        DebugConsole::IntegratedTerminal
    } else {
        DebugConsole::Internal
    };
    let stop_on_entry = match item.get("stopOnEntry") {
        Some(Json::Bool(value)) => *value,
        None => false,
        _ => {
            p.key("stopOnEntry")
                .push(t!("config-not-bool", name = "stopOnEntry"));
            return None;
        }
    };
    let args = run::string_list(item, "args", p)?;
    let init_commands = run::string_list(item, "initCommands", p)?;
    let pre_run_commands = run::string_list(item, "preRunCommands", p)?;
    let source_languages = run::string_list(item, "sourceLanguages", p)?;
    let env = run::environment(item, p)?;
    valid.then_some(DebugConfig {
        name,
        adapter_type,
        request,
        program,
        args,
        cwd,
        env,
        stop_on_entry,
        console,
        init_commands,
        pre_run_commands,
        source_languages,
        pid,
    })
}
