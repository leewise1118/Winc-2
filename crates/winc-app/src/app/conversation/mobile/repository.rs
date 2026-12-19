use std::{
    collections::HashMap,
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use winc_bridge::transport::Repository;
use winc_editor::{
    git::{self, Change, Git, Head},
    shell::{Cancel, Shell},
};
use winc_protocol::{Commit, File, Frame, Group, Line, Request};

type Result<T> = std::result::Result<T, &'static str>;
const MAX: u64 = 2 * 1024 * 1024;
struct Resource {
    path: PathBuf,
    from: Option<PathBuf>,
    group: Group,
    change: Change,
    stamp: Option<(u64, std::time::SystemTime)>,
}
#[derive(Default)]
struct Listing {
    version: String,
    resources: HashMap<String, Resource>,
    cached: Option<(String, Vec<Vec<Line>>)>,
    head: Option<String>,
    index_path: PathBuf,
    index: Option<(u64, std::time::SystemTime)>,
}
impl Listing {
    fn current(&self, resource: &Resource) -> bool {
        stamp(&resource.path) == resource.stamp && stamp(&self.index_path) == self.index
    }
}
struct Reader {
    git: crate::app::git::SharedGit,
    shell: Shell,
    program: Option<String>,
    root: PathBuf,
    cancel: Cancel,
    listing: Mutex<Listing>,
}
#[cfg(test)]
fn open(root: PathBuf) -> Arc<dyn Repository> {
    configured(root, Shell::with_vars(std::env::vars_os().collect()), None)
}
pub(super) fn configured(
    root: PathBuf,
    shell: Shell,
    program: Option<String>,
) -> Arc<dyn Repository> {
    Arc::new(Reader {
        // Use the desktop executable and shell, but keep trust decisions and
        // cancellation scoped to this read-only mobile connection.
        git: Default::default(),
        shell,
        program,
        root,
        cancel: Cancel::default(),
        listing: Default::default(),
    })
}
impl Repository for Reader {
    fn image(&self, id: &str, edge: u32) -> Option<Vec<u8>> {
        if self.cancel.is_cancelled() {
            return None;
        }
        let list = self.listing.lock().ok()?;
        let resource = list.resources.get(id)?;
        if !previewable(&resource.path, &resource.group, resource.change) || !list.current(resource)
        {
            return None;
        }
        let bytes = if resource.group == Group::Staged {
            let git = self.git().ok()?;
            self.index(&git, resource).ok()?
        } else {
            disk(&self.root, &resource.path, 16 * 1024 * 1024).ok()?
        };
        if self.cancel.is_cancelled() {
            return None;
        }
        let result = winc_preview::image::mobile_preview(&bytes, edge).ok()?;
        (!self.cancel.is_cancelled() && list.current(resource)).then_some(result)
    }
    fn cancel(&self) {
        self.cancel.cancel()
    }
    fn read(&self, req: Request) -> Frame {
        self.query(req)
            .unwrap_or_else(|code| Frame::Error { code: code.into() })
    }
}
fn stamp(path: &Path) -> Option<(u64, std::time::SystemTime)> {
    let meta = fs::symlink_metadata(path).ok()?;
    Some((meta.len(), meta.modified().ok()?))
}
fn previewable(path: &Path, group: &Group, change: Change) -> bool {
    group != &Group::Untracked
        && !matches!(change, Change::Conflicted | Change::Deleted)
        && path
            .extension()
            .and_then(|x| x.to_str())
            .is_some_and(|s| matches!(s.to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg"))
}
fn allowed(path: &Path) -> bool {
    path.components().all(|c| {
        let std::path::Component::Normal(name) = c else {
            return false;
        };
        let Some(name) = name.to_str() else {
            return false;
        };
        let s = name.to_ascii_lowercase();
        !s.contains(':')
            && !s.starts_with(".env")
            && ![
                ".git",
                ".ssh",
                ".aws",
                ".npmrc",
                ".netrc",
                ".pypirc",
                "id_rsa",
                "id_ed25519",
                "credentials",
                "secrets",
            ]
            .contains(&s.as_str())
            && ![".key", ".pem", ".p12", ".pfx", ".jks", ".keystore", ".kdbx"]
                .iter()
                .any(|ext| s.ends_with(ext))
            && !s.contains("secret")
            && !s.contains("credential")
            && !s.contains("password")
    })
}
fn opaque() -> Result<String> {
    winc_bridge::resource_id().map_err(|_| "unavailable")
}
// Only retry idempotent Git reads. The process may fail after writing a
// partial response, so restart the entire read rather than appending to it.
fn git_read<T>(cancel: &Cancel, mut read: impl FnMut() -> Result<T>) -> Result<T> {
    if cancel.is_cancelled() {
        return Err("cancelled");
    }
    let result = read();
    if cancel.is_cancelled() {
        return Err("cancelled");
    }
    match result {
        Err(
            "status_failed" | "status_incomplete" | "index_failed" | "head_failed" | "log_failed",
        ) => {
            let retry = read();
            if cancel.is_cancelled() {
                Err("cancelled")
            } else {
                retry
            }
        }
        other => other,
    }
}
impl Reader {
    fn git(&self) -> Result<Git> {
        self.git
            .resolve(&self.shell, self.program.as_deref())
            .map_err(|_| "git_unavailable")
    }
    fn index(&self, git: &Git, resource: &Resource) -> Result<Vec<u8>> {
        git_read(&self.cancel, || {
            git.index_content(&self.root, &resource.path, &self.cancel)
                .map_err(|_| "index_failed")?
                .ok_or("expired")
        })
    }
    fn query(&self, req: Request) -> Result<Frame> {
        if self.cancel.is_cancelled() || git::find_root(&self.root).as_ref() != Some(&self.root) {
            return Err("not_repository");
        }
        let git = self.git()?;
        let mut list = self.listing.lock().map_err(|_| "unavailable")?;
        match req {
            Request::GitStatus => {
                // --branch supplies a header even for an unborn branch. Never
                // report a missing header as a clean working tree.
                let status = git_read(&self.cancel, || {
                    let status = git
                        .status(&self.root, &self.cancel)
                        .map_err(|_| "status_failed")?;
                    status
                        .head
                        .is_some()
                        .then_some(status)
                        .ok_or("status_incomplete")
                })?;
                if status.truncated {
                    return Err("too_large");
                }
                let branch = match status.head {
                    Some(Head::Branch(b) | Head::Detached(b)) => b,
                    None => return Err("status_incomplete"),
                };
                let mut files = Vec::new();
                let index_path = status.git_dir.ok_or("not_repository")?.join("index");
                let mut next = Listing {
                    version: opaque()?,
                    head: status.oid,
                    index: stamp(&index_path),
                    index_path,
                    ..Default::default()
                };
                for entry in status.entries {
                    let Ok(name) = entry.path.strip_prefix(&self.root) else {
                        continue;
                    };
                    if entry.is_dir
                        || !allowed(name)
                        || entry
                            .from
                            .as_ref()
                            .is_some_and(|p| !p.strip_prefix(&self.root).is_ok_and(allowed))
                    {
                        continue;
                    }
                    for (group, change) in [
                        (Group::Staged, entry.staged),
                        (Group::Unstaged, entry.unstaged),
                    ] {
                        let Some(change) = change else { continue };
                        let group = if change == Change::Untracked {
                            Group::Untracked
                        } else {
                            group
                        };
                        let id = opaque()?;
                        files.push(File {
                            id: id.clone(),
                            name: name.to_string_lossy().into_owned(),
                            group: group.clone(),
                            change: change.letter().to_string(),
                            image: previewable(&entry.path, &group, change).then(|| id.clone()),
                        });
                        next.resources.insert(
                            id,
                            Resource {
                                path: entry.path.clone(),
                                from: entry.from.clone(),
                                group,
                                change,
                                stamp: stamp(&entry.path),
                            },
                        );
                    }
                }
                *list = next;
                Ok(Frame::GitStatus {
                    branch,
                    version: list.version.clone(),
                    files,
                })
            }
            Request::GitLog { page } => {
                if page > 2500 {
                    return Err("invalid_page");
                }
                let commits = git_read(&self.cancel, || {
                    let mut log = git
                        .log_stream_cancellable(&self.root, &Default::default(), &self.cancel)
                        .map_err(|_| "log_failed")?;
                    let mut commits = Vec::new();
                    for _ in 0..=page {
                        if self.cancel.is_cancelled() {
                            return Err("cancelled");
                        }
                        commits = log.next(20).map_err(|_| "log_failed")?;
                        if commits.is_empty() {
                            if page == 0 && list.head.is_some() {
                                return Err("log_failed");
                            }
                            break;
                        }
                    }
                    Ok(commits)
                })?;
                Ok(Frame::GitLog {
                    page,
                    commits: commits
                        .into_iter()
                        .map(|c| Commit {
                            hash: c.oid,
                            subject: c.subject.chars().take(1024).collect(),
                            timestamp: c.time,
                        })
                        .collect(),
                })
            }
            Request::Diff {
                id,
                version,
                group,
                page,
            } => {
                let r = list.resources.get(&id).ok_or("expired")?;
                if list.version != version || group != r.group || !list.current(r) {
                    return Err("expired");
                }
                if group == Group::Untracked {
                    return Err("untracked");
                }
                if r.change == Change::Conflicted {
                    return Err("conflict");
                }
                if list.cached.as_ref().is_none_or(|(key, _)| key != &id) {
                    if page != 0 {
                        return Err("expired");
                    }
                    let index = if group == Group::Staged && r.change == Change::Deleted {
                        vec![]
                    } else {
                        self.index(&git, r)?
                    };
                    let (old, new) = if group == Group::Staged {
                        let old = if let Some(oid) =
                            list.head.as_deref().filter(|_| r.change != Change::Added)
                        {
                            git_read(&self.cancel, || {
                                git.content_at(
                                    &self.root,
                                    oid,
                                    r.from.as_ref().unwrap_or(&r.path),
                                    &self.cancel,
                                )
                                .map_err(|_| "head_failed")?
                                .ok_or("expired")
                            })?
                        } else {
                            vec![]
                        };
                        (old, index)
                    } else {
                        let disk = if r.change == Change::Deleted {
                            vec![]
                        } else {
                            disk(&self.root, &r.path, MAX)?
                        };
                        (index, disk)
                    };
                    if self.cancel.is_cancelled() {
                        return Err("cancelled");
                    }
                    let result = pages(&old, &new)?;
                    if !list.current(r) {
                        return Err("expired");
                    }
                    list.cached = Some((id.clone(), result));
                }
                let pages = &list.cached.as_ref().ok_or("expired")?.1;
                let lines = pages.get(page as usize).ok_or("invalid_page")?.clone();
                Ok(Frame::Diff {
                    id,
                    version,
                    page,
                    lines,
                    more: (page as usize + 1) < pages.len(),
                })
            }
            _ => Err("unsupported"),
        }
    }
}

fn disk(root: &Path, path: &Path, limit: u64) -> Result<Vec<u8>> {
    let relative = path.strip_prefix(root).map_err(|_| "outside")?;
    if !allowed(relative) {
        return Err("sensitive");
    }
    let mut current = root.to_owned();
    for part in relative.components() {
        current.push(part);
        let meta = fs::symlink_metadata(&current).map_err(|_| "missing")?;
        if meta.is_symlink() || (!meta.is_file() && !meta.is_dir()) {
            return Err("special");
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if meta.file_attributes() & 0x400 != 0 {
                return Err("reparse");
            }
        }
    }
    let file = fs::File::open(path).map_err(|_| "missing")?;
    let meta = file.metadata().map_err(|_| "missing")?;
    if !meta.is_file() || meta.len() > limit {
        return Err("too_large");
    }
    #[cfg(windows)]
    let actual = {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::GetFinalPathNameByHandleW;
        let mut buf = vec![0u16; 32768];
        // SAFETY: file stays open and the buffer holds the declared number of UTF-16 units.
        #[allow(unsafe_code)] // GetFinalPathNameByHandleW
        let len = unsafe {
            GetFinalPathNameByHandleW(file.as_raw_handle(), buf.as_mut_ptr(), buf.len() as u32, 0)
        } as usize;
        if len == 0 || len >= buf.len() {
            return Err("outside");
        }
        use std::os::windows::ffi::OsStringExt;
        PathBuf::from(std::ffi::OsString::from_wide(&buf[..len]))
    };
    #[cfg(target_os = "linux")]
    let actual = {
        use std::os::fd::AsRawFd;
        fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd())).map_err(|_| "outside")?
    };
    #[cfg(not(any(windows, target_os = "linux")))]
    let actual = return Err("unsupported");
    if actual != root.canonicalize().map_err(|_| "outside")?.join(relative) {
        return Err("outside");
    }
    let mut data = vec![];
    file.take(limit + 1)
        .read_to_end(&mut data)
        .map_err(|_| "read_failed")?;
    if data.len() as u64 > limit {
        return Err("too_large");
    }
    Ok(data)
}

fn pages(old: &[u8], new: &[u8]) -> Result<Vec<Vec<Line>>> {
    use winc_core::diff::{line_hunks, lines};
    fn text(data: &[u8]) -> Result<&str> {
        if data.len() as u64 > MAX {
            return Err("too_large");
        }
        if data.contains(&0) {
            return Err("binary");
        }
        std::str::from_utf8(data).map_err(|_| "binary")
    }
    let (old, new) = (text(old)?, text(new)?);
    if old
        .bytes()
        .chain(new.bytes())
        .filter(|b| matches!(b, b'\r' | b'\n'))
        .count()
        > 300_000
    {
        return Err("too_large");
    }
    let a = lines(old);
    let b = lines(new);
    let mut pages = vec![vec![]];
    let mut bytes = 0;
    let mut emit = |x: Option<usize>, y: Option<usize>, s: &str| {
        let raw = s.trim_end_matches(['\n', '\r']);
        let mut text: String = raw.chars().take(4096).collect();
        if text.len() < raw.len() {
            text.push('…')
        }
        let size = 64 + 6 * text.len();
        if bytes + size > 250 * 1024 || pages.last().unwrap().len() >= 200 {
            pages.push(vec![]);
            bytes = 0
        }
        bytes += size;
        pages.last_mut().unwrap().push(Line {
            old: x.map(|i| i as u32 + 1),
            new: y.map(|i| i as u32 + 1),
            text,
        });
    };
    let mut cursor = 0;
    for h in line_hunks(old, new) {
        let before = 3.min(h.old.start.saturating_sub(cursor)).min(h.new.start);
        for i in (1..=before).rev() {
            emit(
                Some(h.old.start - i),
                Some(h.new.start - i),
                a[h.old.start - i],
            )
        }
        for i in h.old.clone() {
            emit(Some(i), None, a[i])
        }
        for i in h.new.clone() {
            emit(None, Some(i), b[i])
        }
        let after = 3.min(a.len() - h.old.end).min(b.len() - h.new.end);
        let after = (0..after)
            .take_while(|i| a[h.old.end + i] == b[h.new.end + i])
            .count();
        for i in 0..after {
            emit(Some(h.old.end + i), Some(h.new.end + i), a[h.old.end + i])
        }
        cursor = h.old.end + after;
    }
    Ok(pages)
}
#[test]
fn bounded_git_read_recovery() {
    for failure in [
        "index_failed",
        "head_failed",
        "log_failed",
        "status_failed",
        "status_incomplete",
    ] {
        let mut attempts = 0;
        let data = git_read(&Cancel::default(), || {
            attempts += 1;
            if attempts == 1 { Err(failure) } else { Ok(42) }
        });
        assert_eq!(data, Ok(42));
        assert_eq!(attempts, 2);
    }
    for (failure, expected) in [("log_failed", 2), ("expired", 1), ("conflict", 1)] {
        let mut attempts = 0;
        let result = git_read::<()>(&Cancel::default(), || {
            attempts += 1;
            Err(failure)
        });
        assert_eq!(result, Err(failure));
        assert_eq!(attempts, expected);
    }
    let cancel = Cancel::default();
    let mut calls = 0;
    let result = git_read::<()>(&cancel, || {
        calls += 1;
        cancel.cancel();
        Err("index_failed")
    });
    assert_eq!(result, Err("cancelled"));
    assert_eq!(calls, 1);
    assert_eq!(
        git_read::<()>(&cancel, || panic!("cancelled")),
        Err("cancelled")
    );
}

#[test]
fn missing_configured_git_is_not_cached_or_replaced_by_path() {
    let temp = tempfile::tempdir().unwrap();
    let program = temp.path().join("fixture-git.exe");
    let shell = Shell::with_vars(std::env::vars_os().collect());
    let git = crate::app::git::SharedGit::default();
    let path = program.to_str();
    assert!(git.resolve(&shell, path).is_err());
    // Resolution only checks this path; never execute the placeholder.
    fs::write(&program, b"placeholder").unwrap();
    assert!(git.resolve(&shell, path).is_ok());
}

#[test]
fn conflict_and_preview_versions() {
    use std::{
        io::Write,
        process::{Command, Stdio},
    };
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let git = |args: &[&str], input: &[u8]| {
        let mut child = Command::new("git")
            .current_dir(root)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(input).unwrap();
        let result = child.wait_with_output().unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        String::from_utf8(result.stdout).unwrap().trim().to_owned()
    };
    git(&["init", "-q"], b"");
    let png = |width| {
        let mut data = vec![];
        let mut encoder = png::Encoder::new(&mut data, width, 1);
        encoder.set_color(png::ColorType::Rgba);
        let mut writer = encoder.write_header().unwrap();
        writer
            .write_image_data(&vec![255; width as usize * 4])
            .unwrap();
        writer.finish().unwrap();
        data
    };
    let file = root.join("photo.png");
    fs::write(&file, png(2)).unwrap();
    git(&["add", "photo.png"], b"");
    fs::write(&file, png(3)).unwrap();
    fs::write(root.join("private.png"), png(4)).unwrap();
    let mut stages = String::new();
    for stage in 1..=3 {
        let hash = git(&["hash-object", "-w", "--stdin"], &[stage]);
        stages.push_str(&format!("100644 {hash} {stage}\tconflict.png\n"));
    }
    git(&["update-index", "--index-info"], stages.as_bytes());
    let reader = open(root.into());
    let status = reader.read(Request::GitStatus);
    let Frame::GitStatus { files, version, .. } = status else {
        panic!("{status:?}")
    };
    assert_eq!(files.len(), 4, "{files:?}");
    for item in &files {
        match item.name.as_str() {
            "conflict.png" => {
                assert!(item.image.is_none());
                assert!(reader.image(&item.id, 480).is_none());
                let diff = reader.read(Request::Diff {
                    id: item.id.clone(),
                    version: version.clone(),
                    group: item.group.clone(),
                    page: 0,
                });
                assert!(matches!(diff,Frame::Error{code} if code=="conflict"));
            }
            "private.png" => {
                assert_eq!(item.group, Group::Untracked);
                assert!(item.image.is_none() && reader.image(&item.id, 480).is_none());
            }
            "photo.png" => {
                let id = item.image.as_deref().unwrap();
                assert!(open(root.into()).image(id, 480).is_none());
                let preview = reader.image(id, 480).expect("authorized preview");
                let pixels = winc_preview::image::decode_bytes(&preview).unwrap();
                assert_eq!(
                    pixels.width,
                    if item.group == Group::Staged { 2 } else { 3 }
                );
            }
            _ => panic!("unexpected resource"),
        }
    }
    fs::write(&file, b"modified").unwrap();
    for item in files {
        assert!(reader.image(&item.id, 480).is_none());
    }
}

#[test]
fn repository_groups_and_expiry() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let git = |args: &[&str]| {
        let output = std::process::Command::new("git")
            .current_dir(root)
            .args([
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=test@example.invalid",
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.autocrlf=false",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    git(&["init", "-q"]);
    let reader = open(root.into());
    let status = || {
        let frame = reader.read(Request::GitStatus);
        let Frame::GitStatus { files, version, .. } = frame else {
            panic!("{frame:?}")
        };
        (files, version)
    };
    let path = root.join("one.txt");
    fs::write(&path, "first\n").unwrap();
    git(&["add", "one.txt"]);
    let diff = |file: &File, version: &str| {
        reader.read(Request::Diff {
            id: file.id.clone(),
            group: file.group.clone(),
            version: version.into(),
            page: 0,
        })
    };
    let (files, version) = status();
    let initial = diff(&files[0], &version);
    assert!(
        matches!(&initial,Frame::Diff{lines,..} if lines.len()==1 && lines[0].old.is_none()),
        "unborn HEAD: {files:?} -> {initial:?}"
    );
    git(&["commit", "-qm", "first"]);
    fs::write(&path, "second\n").unwrap();
    git(&["add", "one.txt"]);
    fs::write(&path, "third\n").unwrap();
    fs::write(root.join(".env"), "sensitive").unwrap();
    fs::write(root.join("untracked.txt"), "list only").unwrap();
    let (files, version) = status();
    assert_eq!(files.len(), 3);
    for file in &files {
        let frame = diff(file, &version);
        if file.group == Group::Untracked {
            assert!(matches!(frame, Frame::Error { .. }));
            continue;
        }
        let Frame::Diff { lines, .. } = frame else {
            panic!("{frame:?}")
        };
        assert_eq!(
            lines[1].text,
            if file.group == Group::Staged {
                "second"
            } else {
                "third"
            }
        );
    }
    let history = reader.read(Request::GitLog { page: 0 });
    assert!(
        matches!(&history,Frame::GitLog{commits,..} if commits.len()==1),
        "{history:?}"
    );
    fs::write(&path, "unexpected change\n").unwrap();
    let file = files.iter().find(|f| f.group == Group::Unstaged).unwrap();
    assert!(matches!(diff(file,&version),Frame::Error{code} if code=="expired"));
    git(&[
        "restore",
        "--source=HEAD",
        "--staged",
        "--worktree",
        "--",
        "one.txt",
    ]);
    git(&["mv", "one.txt", "two.txt"]);
    let (files, version) = status();
    let renamed = files
        .iter()
        .find(|f| f.change == "R")
        .unwrap_or_else(|| panic!("{files:?}"));
    assert!(matches!(diff(renamed,&version),Frame::Diff{lines,..} if lines.is_empty()));
    git(&["commit", "-qm", "rename"]);
    fs::remove_file(root.join("two.txt")).unwrap();
    let (files, version) = status();
    let deleted = files.iter().find(|f| f.group == Group::Unstaged).unwrap();
    assert!(matches!(diff(deleted,&version),Frame::Diff{lines,..}
        if lines.len()==1 && lines[0].new.is_none() && lines[0].text=="first"));
    git(&["add", "-u"]);
    let (files, version) = status();
    let removed = files.iter().find(|f| f.group == Group::Staged).unwrap();
    assert!(matches!(diff(removed,&version),Frame::Diff{lines,..}
        if lines.len()==1 && lines[0].new.is_none() && lines[0].text=="first"));
    reader.cancel();
    assert!(matches!(
        reader.read(Request::GitStatus),
        Frame::Error { .. }
    ));
}

#[test]
fn disk_scope_and_size() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("project");
    fs::create_dir(&root).unwrap();
    let file = root.join("test.png");
    fs::write(&file, b"abcd").unwrap();
    assert_eq!(disk(&root, &file, 4).unwrap(), b"abcd");
    assert_eq!(disk(&root, &file, 3).unwrap_err(), "too_large");
    assert_eq!(disk(&root, temp.path(), 4).unwrap_err(), "outside");
    assert!(disk(&root, &root.join("../test.png"), 4).is_err());
    assert!(!previewable(&file, &Group::Untracked, Change::Added));
    assert!(!previewable(&file, &Group::Staged, Change::Conflicted));
    assert!(previewable(&file, &Group::Staged, Change::Added));
}

#[cfg(windows)]
#[test]
fn rejects_directory_junction() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("project");
    fs::create_dir(&root).unwrap();
    fs::create_dir(temp.path().join("external")).unwrap();
    fs::write(temp.path().join("external/file.png"), b"outside").unwrap();
    let result = std::process::Command::new("cmd.exe")
        .current_dir(temp.path())
        .args(["/d", "/c", "mklink", "/J", r"project\escape", "external"])
        .output()
        .unwrap();
    assert!(result.status.success());
    let file = root.join("escape/file.png");
    assert_eq!(fs::read(&file).unwrap(), b"outside");
    assert!(matches!(
        disk(&root, &file, 100),
        Err("special" | "reparse")
    ));
}

#[test]
fn diff_context_and_limits() {
    let pages1 = pages(
        b"a\nb\nc\nd\ne\nf\ng\nh\ni\n",
        b"a\nb\nc\nd\nnew\nf\ng\nh\ni\n",
    )
    .unwrap();
    assert_eq!(pages1[0].len(), 8);
    assert_eq!(pages1[0][3].new, None);
    assert_eq!(pages1[0][4].old, None);
    assert_eq!(pages(b"x\0", b"").unwrap_err(), "binary");
    let long = pages(b"", "新增\n".repeat(10000).as_bytes()).unwrap();
    assert_eq!(long.len(), 50);
    assert!(long.iter().all(|p| p.len() <= 200));
    assert!(!allowed(Path::new(".env.local")));
    assert!(!allowed(Path::new("../file")));
}
