use super::{DebugConfig, DebugRequest};
use crate::files::{canonicalize, wsl};
use std::path::{Path, PathBuf};
use winc_backend::{fs, host_path, locate, remote};

/// Look up a local LLDB adapter on a worker thread. An explicit user override
/// never silently falls back to an unrelated installation.
pub fn find_lldb_dap(configured: Option<&str>) -> Option<PathBuf> {
    let probe = |p: PathBuf| {
        fs::metadata(&p)
            .is_ok_and(|m| m.is_executable())
            .then(|| canonicalize(&p).unwrap_or(p))
    };
    let lookup = |name: &str| {
        let mut path = PathBuf::from(name);
        if cfg!(windows) && path.extension().is_none() {
            path.set_extension("exe");
        }
        if path.is_absolute() {
            return probe(path);
        }
        if path.components().count() != 1 {
            return None;
        }
        std::env::split_paths(&std::env::var_os("PATH")?)
            .filter(|p| p.is_absolute())
            .find_map(|p| probe(p.join(&path)))
    };
    if let Some(name) = configured.filter(|s| !s.trim().is_empty()) {
        return lookup(name);
    }
    if let Some(path) = lookup("lldb-dap").or_else(|| lookup("lldb-vscode")) {
        return Some(path);
    }
    #[cfg(target_os = "macos")]
    if let Ok(out) = std::process::Command::new("/usr/bin/xcrun")
        .args(["--find", "lldb-dap"])
        .output()
        && out.status.success()
    {
        return probe(PathBuf::from(std::str::from_utf8(&out.stdout).ok()?.trim()));
    }
    #[cfg(windows)]
    for base in ["ProgramFiles", "ProgramW6432", "ProgramFiles(x86)"]
        .iter()
        .filter_map(std::env::var_os)
    {
        let bin = PathBuf::from(base).join("LLVM/bin");
        if let Some(path) =
            probe(bin.join("lldb-dap.exe")).or_else(|| probe(bin.join("lldb-vscode.exe")))
        {
            return Some(path);
        }
    }
    None
}

/// Look up a local CodeLLDB adapter (`codelldb` / `codelldb.exe`) on a worker thread.
/// An explicit user override never silently falls back to an unrelated installation.
pub fn find_codelldb(configured: Option<&str>) -> Option<PathBuf> {
    let probe = |p: PathBuf| {
        fs::metadata(&p)
            .is_ok_and(|m| m.is_executable())
            .then(|| canonicalize(&p).unwrap_or(p))
    };
    let lookup = |name: &str| {
        let mut path = PathBuf::from(name);
        if cfg!(windows) && path.extension().is_none() {
            path.set_extension("exe");
        }
        if path.is_absolute() {
            return probe(path);
        }
        if path.components().count() != 1 {
            return None;
        }
        std::env::split_paths(&std::env::var_os("PATH")?)
            .filter(|p| p.is_absolute())
            .find_map(|p| probe(p.join(&path)))
    };
    if let Some(name) = configured.filter(|s| !s.trim().is_empty()) {
        return lookup(name);
    }
    if let Some(path) = lookup("codelldb") {
        return Some(path);
    }
    #[cfg(windows)]
    if let Some(pde) = std::env::var_os("PDE_ROOT") {
        let candidate = PathBuf::from(pde).join("Apps/CodeLLDB/runtime/windows-x64/adapter/codelldb.exe");
        if let Some(path) = probe(candidate) {
            return Some(path);
        }
    }
    None
}

fn native(path: &Path) -> Result<String, String> {
    if let Some(remote) = locate(path) {
        if remote::host(&remote.target).is_some_and(remote::Host::is_windows) {
            return host_path::windows_text(&remote.path)
                .ok_or_else(|| "Invalid Windows debug path".into());
        }
        return String::from_utf8(remote.path).map_err(|e| e.to_string());
    }
    if winc_backend::is_remote(path) {
        return Err("Invalid remote path".into());
    }
    if let Some(at) = wsl::locate_here(path) {
        return Ok(at.path);
    }
    let path = canonicalize(path).unwrap_or_else(|_| path.to_owned());
    path.into_os_string()
        .into_string()
        .map_err(|_| "Expected a UTF-8 debug path".into())
}

// Normalize on the remote drive. The client may be a Unix machine.
pub(super) fn windows_debug_path(root: &[u8], value: &str) -> Result<Vec<u8>, String> {
    let base = host_path::windows_text(root).ok_or("Invalid Windows debug workspace")?;
    let value = value.replace('\\', "/");
    let absolute = if host_path::from_windows_text(&value).is_some() {
        value
    } else if value.starts_with('/') || value.contains(':') {
        return Err("Expected a drive-qualified or relative Windows debug path".into());
    } else {
        format!("{base}/{value}")
    };
    let wire = host_path::from_windows_text(&absolute).ok_or("Invalid Windows debug path")?;
    let root_len = if wire.starts_with(b"/UNC/") { 3 } else { 1 };
    let mut parts = Vec::new();
    for part in wire[1..].split(|b| *b == b'/') {
        match part {
            b"." | b"" => {}
            b".." => {
                if parts.len() > root_len {
                    parts.pop();
                }
            }
            name => parts.push(name),
        }
    }
    let mut path = vec![b'/'];
    path.extend(parts.join(&b'/'));
    Ok(path)
}

fn resolve(root: &Path, value: &str) -> Result<String, String> {
    if let Some(at) = wsl::locate_here(root) {
        // Resolve on the Linux host. Joining "/bin/..." on Windows would
        // reinterpret it as a path relative to a drive or UNC share.
        let value = value.replace('\\', "/");
        if let Some(other) = wsl::locate_here(Path::new(&value)) {
            if !at.distro.eq_ignore_ascii_case(&other.distro) {
                return Err("Debug path belongs to a different WSL distribution".into());
            }
            return Ok(other.path);
        }
        if winc_backend::names_host(&value) || value.as_bytes().get(1) == Some(&b':') {
            return Err("Expected a Linux path in a WSL debug configuration".into());
        }
        let base = if value.starts_with('/') { "" } else { &at.path };
        let mut parts = Vec::new();
        for name in base.split('/').chain(value.split('/')) {
            match name {
                "" | "." => {}
                ".." => {
                    parts.pop();
                }
                _ => parts.push(name),
            }
        }
        return Ok(format!("/{}", parts.join("/")));
    }
    if let Some(at) = locate(root)
        && remote::host(&at.target).is_some_and(remote::Host::is_windows)
    {
        let wire = windows_debug_path(&at.path, value)?;
        return host_path::windows_text(&wire).ok_or_else(|| "Invalid Windows debug path".into());
    }
    if let Some(path) = winc_backend::resolve(root, value) {
        return native(&path);
    }
    // Do not contact a network share specified by an unapproved project.
    if cfg!(windows) && winc_backend::names_host(value) {
        return Err("Unsupported network or device path".into());
    }
    native(&root.join(value))
}

struct Variables<'a> {
    root: &'a Path,
    file: Option<&'a Path>,
    workspace: String,
}

impl Variables<'_> {
    fn value(&self, key: &str) -> Result<String, String> {
        if key == "workspaceFolder" {
            return Ok(self.workspace.clone());
        }
        if key == "workspaceFolderBasename" {
            return Ok(self
                .workspace
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or_default()
                .to_owned());
        }
        let file = self
            .file
            .ok_or_else(|| format!("No current file for ${{{key}}}"))?;
        if !wsl::same_system(self.root, file)
            || locate(file).map(|v| v.target) != locate(self.root).map(|v| v.target)
        {
            return Err("Debug file and workspace must be on the same host".into());
        }
        let path = native(file)?;
        let name = path.rsplit(['/', '\\']).next().unwrap_or_default();
        match key {
            "file" => Ok(path),
            "fileDirname" => native(file.parent().ok_or("Missing file directory")?),
            "fileBasename" => Ok(name.to_owned()),
            "fileBasenameNoExtension" => Ok(name
                .rsplit_once('.')
                .filter(|(stem, _)| !stem.is_empty())
                .map_or(name, |(stem, _)| stem)
                .to_owned()),
            _ => Err(format!("Unknown debug variable ${{{key}}}")),
        }
    }
    fn expand(&self, mut input: &str) -> Result<String, String> {
        let mut out = String::new();
        while let Some((literal, rest)) = input.split_once("${") {
            let (key, tail) = rest.split_once('}').ok_or("Unclosed debug variable")?;
            out.push_str(literal);
            let value = self.value(key)?;
            out.push_str(&value);
            // At a distribution root, `${workspaceFolder}/bin` must stay
            // a Linux path. A second leading slash denotes a network host.
            input = if value == "/" && matches!(key, "workspaceFolder" | "fileDirname") {
                tail.strip_prefix(['/', '\\']).unwrap_or(tail)
            } else {
                tail
            };
        }
        out.push_str(input);
        Ok(out)
    }
}

impl DebugConfig {
    /// Resolve placeholders once on a worker before requesting approval. Remote
    /// arguments use the adapter host's paths instead of Winc virtual paths.
    ///
    /// # Errors
    /// Missing or invalid variables and non-UTF-8 paths cannot be sent to DAP.
    pub fn expand(&self, root: &Path, file: Option<&Path>) -> Result<Self, String> {
        let vars = Variables {
            root,
            file,
            workspace: native(root)?,
        };
        let mut cfg = self.clone();
        if let Some(program) = &self.program {
            let value = vars.expand(program)?;
            cfg.program = Some(
                if self.request == DebugRequest::Attach && !value.contains(['/', '\\']) {
                    value
                } else {
                    resolve(root, &value)?
                },
            );
        }
        cfg.cwd = Some(match &self.cwd {
            Some(cwd) => resolve(root, &vars.expand(cwd)?)?,
            None => vars.workspace.clone(),
        });
        for value in cfg
            .args
            .iter_mut()
            .chain(&mut cfg.init_commands)
            .chain(&mut cfg.pre_run_commands)
            .chain(cfg.env.iter_mut().map(|(_, v)| v))
        {
            *value = vars.expand(value)?;
        }
        Ok(cfg)
    }
}
