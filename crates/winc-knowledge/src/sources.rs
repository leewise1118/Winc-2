//! 显式启用的本机会话来源。只访问约定的目录结构，不按会话内的路径打开文件。
//! 由后台线程调用；不写回编辑器，不发起网络请求，不执行历史内容。
mod database;
mod exports;
#[cfg(test)]
mod tests;
mod vscode;
mod zed;

use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs,
    io::{BufRead, BufReader, Read},
    path::{Component, Path, PathBuf},
};

use serde_json::Value;
use sha2::{Digest, Sha256};

#[derive(Default, Debug)]
pub struct Scan {
    pub records: Vec<Record>,
    pub warnings: Vec<String>,
}

pub struct Record {
    pub key: String,
    pub index: usize,
    pub origin: String,
    pub workspace: PathBuf,
    pub updated: i64,
    pub text: String,
}

impl std::fmt::Debug for Record {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Record")
            .field("key", &self.key)
            .field("index", &self.index)
            .field("updated", &self.updated)
            .field("bytes", &self.text.len())
            .finish_non_exhaustive()
    }
}

const CODEX: usize = 0;
const ZED: usize = 1;
const VSCODE: usize = 2;
const CLAUDE: usize = 3;
const GPT: usize = 4;
const NAMES: [&str; 5] = ["Codex", "Zed", "VS Code", "Claude Code", "ChatGPT"];
const MIB: u64 = 1024 * 1024;
const ENTRY_LIMIT: usize = 4096;
const BAD_DATA: &str = "部分会话损坏或格式暂不支持，已跳过";
const TOO_LARGE: &str = "部分记录超过采集限制，已跳过或截短";
const NOT_READABLE: &str = "历史不可读或正忙，请核对路径与访问权限";
const AMBIGUOUS: &str = "部分会话的工作区信息无效或互相冲突，已跳过";

#[derive(Default)]
struct Collector {
    records: BTreeMap<(usize, String), Record>,
    warnings: BTreeSet<String>,
    // Zed 的侧栏只有索引。仅使用用户另外开启的共享来源补充正文。
    sidebar: BTreeMap<String, zed::Index>,
    // 未标明目录的镜像不能覆盖另一份副本中已有的归属信息。
    locations: BTreeMap<String, PathBuf>,
    blocked: BTreeSet<String>,
    bytes: [u64; 5],
    files: [usize; 5],
    output: [usize; 5],
}

pub fn scan(settings: &crate::SmartSettings) -> Scan {
    let mut c = Collector::default();
    for source in [ZED, CODEX, VSCODE, CLAUDE, GPT] {
        if !settings.sources[source] {
            continue;
        }
        let path = settings.source_paths[source].trim();
        let custom = !path.is_empty();
        let roots = if custom {
            vec![PathBuf::from(path)]
        } else if source == GPT {
            c.warn(GPT, "请选择本地导出的 conversations.json 文件或所在目录");
            continue;
        } else {
            defaults(source)
        };
        let mut detected = false;
        for root in roots {
            if !local(&root) || !root.exists() {
                continue;
            }
            detected = true;
            match source {
                CODEX => database::codex(&mut c, &root),
                ZED => zed::collect(&mut c, &root),
                VSCODE => vscode::collect(&mut c, &root),
                CLAUDE => exports::claude(&mut c, &root),
                GPT => exports::chatgpt(&mut c, &root),
                _ => unreachable!(),
            }
        }
        if custom && !detected {
            c.warn(source, "请选择存在的本机绝对路径，不支持网络路径或链接");
        }
    }
    c.finish()
}

fn defaults(source: usize) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    let mut add = |p: PathBuf| {
        if !paths.contains(&p) {
            paths.push(p);
        }
    };
    let var = |key: &str| {
        env::var_os(key)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
    };
    let home = var(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
    let pde = var("PDE_ROOT").or_else(|| {
        let exe = env::current_exe().ok()?;
        let apps = exe.ancestors().nth(4)?;
        (apps.file_name()?.to_str()?.eq_ignore_ascii_case("Apps"))
            .then(|| apps.parent().map(Path::to_path_buf))?
    });
    match source {
        CODEX | CLAUDE => {
            let (a, b, dir) = if source == CODEX {
                ("PDE_CODEX_HOME", "CODEX_HOME", ".codex")
            } else {
                ("PDE_CLAUDE_CONFIG_DIR", "CLAUDE_CONFIG_DIR", ".claude")
            };
            if let Some(path) = var(a)
                .or_else(|| var(b))
                .or_else(|| home.map(|p| p.join(dir)))
            {
                add(path);
            }
        }
        ZED => {
            if let Some(root) = pde {
                add(root.join("Apps/Zed"));
            }
            for appdata in [var("LOCALAPPDATA"), var("PDE_USER_LOCALAPPDATA")]
                .into_iter()
                .flatten()
            {
                add(appdata.join("Zed"));
            }
            if let Some(home) = home {
                if cfg!(windows) {
                    add(home.join("AppData/Local/Zed"));
                } else if cfg!(target_os = "macos") {
                    add(home.join("Library/Application Support/Zed"));
                } else {
                    add(var("XDG_DATA_HOME")
                        .unwrap_or_else(|| home.join(".local/share"))
                        .join("zed"));
                }
            }
        }
        VSCODE => {
            if let Some(root) = pde {
                add(root.join("Apps/VSCode/data/profile/User"));
                add(root.join("Apps/VSCode/User"));
            }
            let user_root = home.map(|p| {
                if cfg!(windows) {
                    p.join("AppData/Roaming")
                } else if cfg!(target_os = "macos") {
                    p.join("Library/Application Support")
                } else {
                    var("XDG_CONFIG_HOME").unwrap_or_else(|| p.join(".config"))
                }
            });
            for root in [var("APPDATA"), var("PDE_USER_APPDATA"), user_root]
                .into_iter()
                .flatten()
            {
                for app in ["Code", "Code - Insiders", "VSCodium"] {
                    add(root.join(app).join("User"));
                }
            }
        }
        _ => {}
    }
    paths
}

// 空目录表示来源没有提供路径。显式的远程、相对或多根路径不能降级成无目录授权。
fn workspace(path: &str) -> Option<PathBuf> {
    let path = path.trim();
    if path.is_empty() {
        return Some(PathBuf::new());
    }
    #[cfg(windows)]
    let path = path.strip_prefix(r"\\?\").unwrap_or(path);
    let p = Path::new(path);
    #[cfg(windows)]
    if !matches!(p.components().next(),Some(Component::Prefix(prefix)) if matches!(prefix.kind(),std::path::Prefix::Disk(_)))
    {
        return None;
    }
    (p.is_absolute()
        && path.len() <= 32768
        && !path.contains(['\0', '\n', '\r'])
        && !path.starts_with("//")
        && !path.starts_with("\\\\")
        && !p.components().any(|c| matches!(c, Component::ParentDir)))
    .then(|| p.to_path_buf())
}

fn same_directory(a: &Path, b: &Path) -> bool {
    a == b
        || (cfg!(windows)
            && a.to_string_lossy()
                .replace('/', "\\")
                .eq_ignore_ascii_case(&b.to_string_lossy().replace('/', "\\")))
}

fn linked(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    meta.is_symlink()
}

// 不追随符号链接、目录联接或 Windows 重解析点，包括自定义根目录内的中间节点。
fn local(path: &Path) -> bool {
    if !path.is_absolute() || path.components().any(|c| matches!(c, Component::ParentDir)) {
        return false;
    }
    #[cfg(windows)]
    if !matches!(path.components().next(),Some(Component::Prefix(p)) if matches!(p.kind(),std::path::Prefix::Disk(_)))
    {
        return false;
    }
    let mut p = PathBuf::new();
    for c in path.components() {
        p.push(c);
        if matches!(c, Component::Normal(_)) && fs::symlink_metadata(&p).is_ok_and(|m| linked(&m)) {
            return false;
        }
    }
    true
}

fn file_time(path: &Path) -> i64 {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs() as i64)
}

fn timestamp(v: &Value) -> i64 {
    let t = v
        .as_str()
        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
        .map(|t| t.timestamp())
        .or_else(|| v.as_f64().map(|t| t as i64))
        .or_else(|| v.as_str()?.parse().ok())
        .unwrap_or_default();
    if t > 100_000_000_000 { t / 1000 } else { t }
}

pub(crate) fn session_key(input: &str) -> String {
    let id = input.trim().to_ascii_lowercase();
    let id = id
        .split(['/', '?', '#'])
        .filter(|s| uuid(s))
        .next_back()
        .unwrap_or(&id);
    format!("session:{:x}", Sha256::digest(id.as_bytes()))
}

fn uuid(s: &str) -> bool {
    s.len() == 36
        && s.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
}

fn hidden(v: &Value) -> bool {
    [
        "hidden",
        "isHidden",
        "is_hidden",
        "hiddenFromTranscript",
        "isHiddenFromTranscript",
        "requestHiddenFromTranscript",
        "isRequestHiddenFromTranscript",
        "isRequestHidden",
        "isMeta",
        "isDraft",
        "isPending",
        "isSystemInitiated",
        "isSidechain",
        "isSubagent",
        "isSubAgent",
        "is_subagent",
        "is_synthetic",
        "isSynthetic",
        "isDeleted",
        "is_deleted",
        "isTest",
        "is_visually_hidden_from_conversation",
    ]
    .iter()
    .any(|k| v[*k].as_bool().unwrap_or(false))
        || v["_meta"]["vscode.chat.hiddenFromTranscript"] == true
        || v["_meta"]["vscode.chat.requestHiddenFromTranscript"] == true
        || matches!(
            v["status"].as_str(),
            Some("pending" | "queued" | "draft" | "in_progress" | "streaming")
        )
}

fn test_source(s: &str) -> bool {
    matches!(
        s,
        "test"
            | "pde-acp-probe"
            | "pde-live-text-test"
            | "guardian_review"
            | "agent_created_thread"
            | "onboarding_checklist"
            | "subagent"
            | "subAgent"
    )
}

// 仅拼接已提交的用户正文和可见答复；上限按字节截到字符边界。
#[derive(Default)]
struct Transcript {
    text: String,
    clipped: bool,
    block_end: Option<&'static str>,
}

impl Transcript {
    fn push(&mut self, user: bool, message: &str) {
        let s = message.trim();
        if s.is_empty()
            || (!user && self.text.is_empty())
            || [
                "# AGENTS.md instructions",
                "<environment_context>",
                "<INSTRUCTIONS>",
                "<system-reminder>",
                "<task-notification>",
                "<command-name>",
                "<local-command-",
                "<user_instructions>",
                "<turn_aborted>",
                "<subagent_notification>",
                "PDE_ACP_",
                "<ide_opened_file>",
                "<ide_selection>",
                "<!-- vscode-hidden-from-transcript -->",
                "<!-- vscode-request-hidden-from-transcript -->",
            ]
            .iter()
            .any(|prefix| s.starts_with(prefix))
        {
            return;
        }
        let mut added = false;
        for line in s.lines().map(str::trim).filter(|l| !l.is_empty()) {
            let lower = line.to_ascii_lowercase();
            // 标记和内容可能被编辑器分在几个片段内。在截断前过滤整块，防止尾部泄露。
            if self.block_end.is_none() {
                self.block_end = [
                    ("-----begin ", "-----end "),
                    ("<think>", "</think>"),
                    ("<thinking>", "</thinking>"),
                    ("<analysis>", "</analysis>"),
                    ("<reasoning>", "</reasoning>"),
                ]
                .into_iter()
                .find_map(|(start, end)| lower.contains(start).then_some(end));
            }
            if let Some(end) = self.block_end {
                if lower.contains(end) {
                    self.block_end = None;
                }
                continue;
            }
            if crate::smart::sensitive(line)
                || line.contains('\0')
                || lower.contains("access_token")
                || lower.contains("refresh_token")
                || lower.contains("set-cookie:")
                || lower
                    .split(|ch: char| {
                        !(ch.is_ascii_alphanumeric() || matches!(ch, '+' | '/' | '=' | '_' | '-'))
                    })
                    .any(|token| token.len() >= 48)
            {
                continue;
            }
            if !self.text.is_empty() {
                self.text.push('\n');
            }
            if !added {
                self.text.push_str(if user { "用户：" } else { "助手：" });
                added = true;
            }
            self.text.push_str(line);
            // 保留最初的问题与最近的进展，避免长会话的后续消息永远被截掉。
            if self.text.len() > 192 * 1024 {
                let mut first = self.text.find('\n').unwrap_or(1024).min(1024);
                while !self.text.is_char_boundary(first) {
                    first -= 1;
                }
                let mut cut = self.text.len() - 160 * 1024;
                while !self.text.is_char_boundary(cut) {
                    cut += 1;
                }
                if let Some(next) = self.text[cut..].find('\n').filter(|n| *n < 16 * 1024) {
                    cut += next + 1;
                }
                self.text.replace_range(first..cut, "\n…中间部分已省略…\n");
                self.clipped = true;
            }
        }
    }
}

impl Collector {
    fn warn(&mut self, source: usize, message: &str) {
        self.warnings
            .insert(format!("{} · {}", NAMES[source], message));
    }

    fn location(&mut self, source: usize, id: &str, directory: Option<PathBuf>) -> Option<PathBuf> {
        if id.trim().is_empty() || id.len() > 1024 {
            return None;
        }
        let key = session_key(id);
        if let Some(dir) = directory
            && !self.blocked.contains(&key)
        {
            if dir.as_os_str().is_empty() {
                return Some(dir);
            }
            let known = self
                .locations
                .entry(key.clone())
                .or_insert_with(|| dir.clone());
            if same_directory(known, &dir) {
                return Some(dir);
            }
        }
        self.blocked.insert(key);
        self.warn(source, AMBIGUOUS);
        None
    }

    fn add(
        &mut self,
        source: usize,
        id: &str,
        workspace: Option<PathBuf>,
        updated: i64,
        t: Transcript,
    ) {
        let Some(workspace) = self.location(source, id, workspace) else {
            return;
        };
        if t.text.is_empty() {
            return;
        }
        let key = session_key(id);
        let tag = (source, key.clone());
        if let Some(prev) = self.records.get(&tag)
            && (
                !prev.workspace.as_os_str().is_empty(),
                prev.updated,
                prev.text.len(),
            ) >= (!workspace.as_os_str().is_empty(), updated, t.text.len())
        {
            return;
        }
        if self.output[source] + t.text.len() > 32 * MIB as usize
            || self.records.len() >= 5 * ENTRY_LIMIT
        {
            self.warn(source, TOO_LARGE);
            return;
        }
        if t.clipped {
            self.warn(source, TOO_LARGE);
        }
        self.output[source] += t.text.len();
        self.records.insert(
            tag,
            Record {
                key,
                index: source,
                origin: NAMES[source].into(),
                workspace,
                updated,
                text: t.text,
            },
        );
    }

    fn finish(mut self) -> Scan {
        for (key, data) in self.sidebar {
            if self.records.contains_key(&(ZED, key.clone())) {
                continue;
            }
            if let Some(record) = self.records.get_mut(&(data.agent, key)) {
                // 侧栏只用于标明关联，不能把缺少工作区的共享来源授权给某个项目。撤销实际正文来源的授权后，
                // 已采集的历史也不能仅凭 Zed 侧栏授权再次发给模型。
                record.origin = format!("Zed · {}", NAMES[data.agent]);
                if record.workspace.as_os_str().is_empty() && !data.workspace.as_os_str().is_empty()
                {
                    self.warnings.insert(format!("Zed · {AMBIGUOUS}"));
                }
            } else {
                self.warnings
                    .insert("Zed · 部分侧栏条目只有索引，未找到已授权的对应正文".into());
            }
        }
        let mut records: Vec<_> = self
            .records
            .into_values()
            .filter(|record| {
                !self.blocked.contains(&record.key)
                    && (!record.workspace.as_os_str().is_empty()
                        || !self.locations.contains_key(&record.key))
            })
            .collect();
        records.sort_by_key(|r| std::cmp::Reverse(r.updated));
        Scan {
            records,
            warnings: self.warnings.into_iter().collect(),
        }
    }

    fn list(&mut self, source: usize, dir: &Path) -> Vec<PathBuf> {
        if !local(dir) || !dir.is_dir() {
            return vec![];
        }
        let Ok(entries) = fs::read_dir(dir) else {
            self.warn(source, NOT_READABLE);
            return vec![];
        };
        let mut out = Vec::new();
        for (n, entry) in entries.enumerate() {
            if n >= ENTRY_LIMIT || self.files[source] >= ENTRY_LIMIT * 4 {
                self.warn(source, TOO_LARGE);
                break;
            }
            self.files[source] += 1;
            if let Ok(entry) = entry
                && entry.metadata().is_ok_and(|m| !linked(&m))
            {
                out.push(entry.path());
            }
        }
        out.sort();
        out
    }

    fn open(&mut self, source: usize, path: &Path, max: u64) -> Option<fs::File> {
        if !local(path) {
            return None;
        }
        let meta = fs::symlink_metadata(path).ok()?;
        if !meta.is_file() || linked(&meta) {
            return None;
        }
        if meta.len() > max || self.bytes[source] + meta.len() > 768 * MIB {
            self.warn(source, TOO_LARGE);
            return None;
        }
        self.bytes[source] += meta.len();
        fs::File::open(path)
            .map_err(|_| self.warn(source, NOT_READABLE))
            .ok()
    }

    fn json(&mut self, source: usize, path: &Path, max: u64) -> Option<Value> {
        let f = self.open(source, path, max)?;
        let mut bytes = Vec::new();
        f.take(max + 1).read_to_end(&mut bytes).ok()?;
        if bytes.len() > max as usize {
            self.warn(source, TOO_LARGE);
            return None;
        }
        serde_json::from_slice(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes))
            .map_err(|_| self.warn(source, BAD_DATA))
            .ok()
    }
}

// 按行限制峰值。跳过超长记录后继续时不会把同一行剩余部分当成新记录。
fn lines(f: fs::File, max: u64, mut visit: impl FnMut(&[u8])) -> Result<(), ()> {
    let mut reader = BufReader::new(f.take(max + 1));
    let mut buf = Vec::new();
    let mut bad = false;
    loop {
        buf.clear();
        let n = reader
            .by_ref()
            .take(2 * MIB)
            .read_until(b'\n', &mut buf)
            .map_err(|_| ())?;
        if n == 0 {
            break;
        }
        if n as u64 == 2 * MIB && !buf.ends_with(b"\n") {
            bad = true;
            reader.skip_until(b'\n').map_err(|_| ())?;
            continue;
        }
        let line = buf.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&buf);
        if !line.iter().all(u8::is_ascii_whitespace) {
            visit(line);
        }
    }
    if bad { Err(()) } else { Ok(()) }
}
