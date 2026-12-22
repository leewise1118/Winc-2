//! WSL 路径的纯文本换算，供配置展开和编辑器的工具进程共用。
use std::path::{Path, PathBuf};

/// 访问发行版文件系统的主机名：`wsl.localhost` 是当前的写法，`wsl$` 是早期的写法，两者均可用。
const HOSTS: [&str; 2] = ["wsl.localhost", "wsl$"];

/// 发行版中的一个位置。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Location {
    /// 路径开头到发行版名称之前的部分，按原样保留（`\\wsl.localhost\`、`\\?\UNC\WSL$\` 等）。
    ///
    /// 换算回 Windows 路径时沿用该部分，同一仓库中的路径才能直接比较：Windows 上比较路径时，
    /// 前缀的种类或主机名的大小写不同即视为不同的路径。
    prefix: String,
    /// 发行版名称。
    pub distro: String,
    /// 发行版内的绝对路径。
    pub path: String,
}

/// 返回 `path` 对应的发行版位置；不是发行版中的路径时返回 `None`。
///
/// 接受 `\\?\UNC\` 前缀和两种斜杠，主机名不区分大小写。
#[must_use]
pub fn locate(path: &Path) -> Option<Location> {
    let text = path.to_string_lossy().replace('/', "\\");
    let verbatim = r"\\?\UNC\";
    let rest = text
        .strip_prefix(verbatim)
        .or_else(|| text.strip_prefix(r"\\"))?;
    let mut parts = rest.split('\\').filter(|part| !part.is_empty());
    let host = parts.next()?;
    if !HOSTS.iter().any(|h| h.eq_ignore_ascii_case(host)) {
        return None;
    }
    let lead = if text.starts_with(verbatim) {
        verbatim
    } else {
        r"\\"
    };
    let distro = parts.next()?.to_owned();
    let path = parts.fold(String::new(), |path, part| path + "/" + part);
    Some(Location {
        prefix: format!(r"{lead}{host}\"),
        distro,
        path: if path.is_empty() {
            "/".to_owned()
        } else {
            path
        },
    })
}

/// 同 [`locate`]，但仅在 Windows 上生效：其他平台上这种写法不表示发行版中的路径。
#[must_use]
pub fn locate_here(path: &Path) -> Option<Location> {
    if cfg!(windows) { locate(path) } else { None }
}

/// `a` 与 `b` 是否位于同一系统中：同一个发行版，或者都不在发行版中。
///
/// 一侧的 `git` 无法使用另一侧的路径，由 `git` 记录路径的目录（例如工作树）须与仓库位于同一系统。
#[must_use]
pub fn same_system(a: &Path, b: &Path) -> bool {
    match (locate_here(a), locate_here(b)) {
        (Some(a), Some(b)) => a.distro.eq_ignore_ascii_case(&b.distro),
        (a, b) => a.is_none() && b.is_none(),
    }
}

impl Location {
    /// 返回本发行版内的绝对路径 `linux` 在 Windows 上的访问路径。
    #[must_use]
    pub fn windows_path(&self, linux: &str) -> PathBuf {
        let mut text = format!("{}{}", self.prefix, self.distro);
        for part in linux.split('/').filter(|part| !part.is_empty()) {
            text.push('\\');
            text.push_str(part);
        }
        PathBuf::from(text)
    }
}
