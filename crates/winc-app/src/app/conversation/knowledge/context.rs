//! The Agent sees only explicitly selected, current revisions of allowed articles.
//! Keep the body out of the prompt queue. Recheck on both send and steering.
use super::{App, Id, Path, PathBuf};
use crate::app::conversation::sessions::Prompt;
use std::collections::BTreeSet;
use winc_knowledge::{State, Store};

const PREFIX: &str = "@知识库#";
const DENIED: &str = "引用已失效或不适用于当前工作区、分支或模块，请移除后重新选择";

pub(in crate::app::conversation) fn reference_id(label: &str) -> Option<Id> {
    label.strip_prefix(PREFIX)?.split_once(' ')?.0.parse().ok()
}

fn label_version(label: &str) -> Option<u64> {
    label
        .split_whitespace()
        .nth(1)?
        .strip_prefix('v')?
        .parse()
        .ok()
}

fn branch_at(path: &Path) -> Option<String> {
    if path.as_os_str().is_empty() || winc_backend::is_remote(path) {
        return None;
    }
    let root = winc_editor::git::find_root(path)?;
    // Reading HEAD at dispatch avoids using stale status during a branch switch.
    let mut git = root.join(".git");
    if git.is_file() {
        let file = std::fs::read_to_string(git).ok()?;
        git = root.join(file.trim().strip_prefix("gitdir:")?.trim());
    }
    let head = std::fs::read_to_string(git.join("HEAD")).ok()?;
    head.trim()
        .strip_prefix("ref: refs/heads/")
        .map(str::to_owned)
}

// Resolve a file alias as well as a symlink in an existing parent of a new file.
fn normalized(path: &Path) -> PathBuf {
    // New files can be several missing directories below a junction.
    let path = path
        .ancestors()
        .find_map(|ancestor| {
            let existing = winc_config::files::canonicalize(ancestor).ok()?;
            Some(existing.join(path.strip_prefix(ancestor).ok()?))
        })
        .unwrap_or_else(|| path.to_owned());
    #[cfg(windows)]
    let path = PathBuf::from(path.to_string_lossy().to_lowercase());
    path
}

fn check_path(root: &Path, path: &Path) -> Result<(), String> {
    if normalized(path).starts_with(normalized(root)) {
        return Err("知识库文件禁止直接交给 Agent，请在知识库中选择可引用文章".into());
    }
    Ok(())
}

/// The file selected when a prompt enters the queue, not whatever happens
/// to be open when a busy Agent eventually accepts it.
#[derive(Debug)]
struct ModuleTarget {
    root: PathBuf,
    file: PathBuf,
    relative: PathBuf,
}

impl ModuleTarget {
    fn from_file(workspace: &Path, file: &Path) -> Option<Self> {
        if !workspace.is_absolute()
            || !file.is_absolute()
            || winc_backend::is_remote(workspace)
            || winc_backend::is_remote(file)
        {
            return None;
        }
        let relative = file.strip_prefix(workspace).ok()?;
        if !relative
            .components()
            .all(|part| matches!(part, std::path::Component::Normal(_)))
        {
            return None;
        }
        let root = winc_config::files::canonicalize(workspace).ok()?;
        // Do not allow an in-tree junction to select a file outside the
        // declared directory, even when its destination is another module.
        if !file.is_file() || winc_config::files::canonicalize(file).ok()? != root.join(relative) {
            return None;
        }
        Some(Self {
            root,
            file: file.to_owned(),
            relative: relative.to_owned(),
        })
    }

    fn current(&self, cwd: &Path) -> bool {
        !winc_backend::is_remote(cwd)
            && winc_config::files::canonicalize(cwd).ok().as_ref() == Some(&self.root)
            && self.file.is_file()
            && winc_config::files::canonicalize(&self.file)
                .is_ok_and(|path| path == self.root.join(&self.relative))
    }

    fn includes(&self, module: &str) -> bool {
        let module = module.replace('\\', "/");
        if module
            .split('/')
            .any(|part| matches!(part, "" | "." | "..") || part.contains(':'))
        {
            return false;
        }
        self.relative
            .parent()
            .is_some_and(|dir| dir.starts_with(Path::new(&module)))
    }
}

pub(in crate::app::conversation) struct Authorization {
    store: Store,
    attached: Vec<Id>,
    versions: Vec<(Id, u64)>,
    target: Option<ModuleTarget>,
    pub(in crate::app::conversation) draft_sources: Vec<(Id, u64)>,
}

fn checked_versions(
    state: &State,
    ids: impl IntoIterator<Item = Id>,
    cwd: &Path,
    branch: &str,
    target: Option<&ModuleTarget>,
) -> Result<Vec<(Id, u64)>, String> {
    let mut versions = Vec::new();
    for id in ids.into_iter().collect::<BTreeSet<_>>() {
        let article = state.article(id).ok_or(DENIED)?;
        if (!article.module.is_empty()
            && target.is_none_or(|file| !file.includes(&article.module) || !file.current(cwd)))
            || !state.allowed_in(id, cwd, branch, &article.module)
        {
            return Err(DENIED.into());
        }
        versions.push((id, article.version));
    }
    Ok(versions)
}

fn revalidate(
    state: &State,
    versions: &[(Id, u64)],
    cwd: &Path,
    branch: &str,
    target: Option<&ModuleTarget>,
) -> Result<(), String> {
    let ids = versions.iter().map(|pair| pair.0);
    if checked_versions(state, ids, cwd, branch, target)? != versions {
        return Err("引用文章已更新，请重新核对后发送".into());
    }
    Ok(())
}

impl Authorization {
    pub(in crate::app::conversation) fn references(&self) -> Vec<Id> {
        self.versions.iter().map(|(id, _)| *id).collect()
    }

    fn resolve(&self, cwd: &Path, blocks: &mut Vec<String>) -> Result<(), String> {
        let state = self.store.load()?;
        let branch = branch_at(cwd).unwrap_or_default();
        revalidate(&state, &self.versions, cwd, &branch, self.target.as_ref())?;
        for &(id, _) in &self.versions {
            let path = self.store.article_path(id);
            if path.is_symlink()
                || std::fs::read_to_string(path).ok().as_deref()
                    != Some(state.article(id).ok_or(DENIED)?.body.as_str())
            {
                return Err("Markdown 原文已有变化，先在知识库中核对并重新验证".into());
            }
        }
        for &id in &self.attached {
            let article = state.article(id).ok_or(DENIED)?;
            let scope = if article.module.is_empty() {
                String::new()
            } else {
                let target = self.target.as_ref().ok_or(DENIED)?;
                format!(
                    " · 限模块 {} · 目标文件 {}",
                    article.module,
                    target.relative.display()
                )
            };
            blocks.push(format!(
                "项目知识 · {} · v{}{scope}\n{}",
                article.title, article.version, article.body
            ));
        }
        Ok(())
    }
}

impl Prompt {
    pub(in crate::app::conversation) fn authorized_blocks(
        &self,
        cwd: &Path,
    ) -> Result<Vec<String>, String> {
        let mut blocks = self.blocks.clone();
        if let Some(auth) = self.authorization.as_ref() {
            auth.resolve(cwd, &mut blocks)?;
        } else if self.extra.iter().any(|name| reference_id(name).is_some()) {
            return Err(DENIED.into());
        }
        Ok(blocks)
    }
}

impl App {
    pub(in crate::app) fn knowledge_branch(&self) -> String {
        self.editor.root().and_then(branch_at).unwrap_or_default()
    }

    fn active_module_target(&self) -> Option<ModuleTarget> {
        let path = self.editor.active()?.path.as_deref()?;
        check_path(&self.knowledge_root().ok()?, path).ok()?;
        ModuleTarget::from_file(self.editor.root()?, path)
    }

    /// The store includes drafts, pending decisions and databases as well as Markdown.
    /// Direct ACP file reads and writes cannot bypass the document-level checks.
    pub(in crate::app::conversation) fn check_knowledge_path(
        &self,
        path: &Path,
    ) -> Result<(), String> {
        if winc_backend::is_remote(path) {
            return Ok(());
        }
        let absolute = std::path::absolute(path).map_err(|error| error.to_string())?;
        // Ordinary ACP reads and writes must not open, migrate or lock SQLite.
        let root = self.knowledge_root()?;
        check_path(&root, &absolute)
    }

    pub(in crate::app::conversation) fn knowledge_authorization(
        &self,
    ) -> Result<Option<Authorization>, String> {
        let c = &self.conversation;
        let attached: Vec<_> = c
            .extra
            .iter()
            .filter_map(|label| reference_id(label))
            .collect();
        let mut ids: Vec<_> = c.draft_sources.iter().map(|&(id, _)| id).collect();
        ids.extend(attached.iter().copied());
        for name in &c.extra {
            if let Some(sources) = c.thread_sources.get(name) {
                ids.extend(sources.iter().copied());
            }
        }
        if ids.is_empty() {
            return Ok(None);
        }
        let store = self.knowledge_store()?;
        let state = store.load()?;
        let branch = branch_at(&c.cwd).unwrap_or_default();
        let scoped = ids
            .iter()
            .any(|&id| state.article(id).is_some_and(|a| !a.module.is_empty()));
        let target = scoped.then(|| self.active_module_target()).flatten();
        revalidate(&state, &c.draft_sources, &c.cwd, &branch, target.as_ref())?;
        let versions = checked_versions(&state, ids, &c.cwd, &branch, target.as_ref())?;
        for label in &c.extra {
            if let Some(id) = reference_id(label)
                && label_version(label) != state.article(id).map(|a| a.version)
            {
                return Err("引用文章已更新，请先移除并重新核对".into());
            }
        }
        Ok(Some(Authorization {
            store,
            attached,
            versions,
            target,
            draft_sources: c.draft_sources.clone(),
        }))
    }

    pub(in crate::app) fn knowledge_attach(&mut self, id: Id) -> Result<(), String> {
        self.sync_agent_workspace();
        let cwd = if self.conversation.cwd.as_os_str().is_empty() {
            self.editor.root().ok_or("请先打开已绑定的工作区")?
        } else {
            &self.conversation.cwd
        };
        let state = self.knowledge_store()?.load()?;
        let branch = branch_at(cwd).unwrap_or_default();
        let article = state.article(id).ok_or(DENIED)?;
        let scoped = !article.module.is_empty();
        let target = scoped.then(|| self.active_module_target()).flatten();
        checked_versions(&state, [id], cwd, &branch, target.as_ref())?;
        let scope = match (article.branch.is_empty(), scoped) {
            (true, false) => "全项目".to_string(),
            (false, false) => format!("分支 {}", article.branch),
            (true, true) => format!("模块 {}", article.module),
            (false, true) => format!("分支 {} · 模块 {}", article.branch, article.module),
        };
        let label = format!(
            "{PREFIX}{id} v{} · 手动引用 · {scope} · {}",
            article.version,
            article.title.replace(['\n', '\r'], " ")
        );
        if self.conversation.controls.readonly {
            return Err("当前会话为只读，请新建会话后引用".into());
        }
        self.conversation
            .extra
            .retain(|s| reference_id(s) != Some(id));
        self.conversation.extra.push(label);
        if scoped {
            // Keep the target document active for the enqueue-time recheck.
            self.show_agent();
        } else {
            self.show_knowledge_agent();
        }
        Ok(())
    }

    pub(in crate::app::conversation) fn knowledge_draft_versions(
        &self,
        references: &[Id],
    ) -> Result<Vec<(Id, u64)>, String> {
        if references.is_empty() {
            return Ok(Vec::new());
        }
        let root = self.editor.root().ok_or(DENIED)?;
        let state = self.knowledge_store()?.load()?;
        checked_versions(
            &state,
            references.iter().copied(),
            root,
            &self.knowledge_branch(),
            self.active_module_target().as_ref(),
        )
    }

    pub(in crate::app) fn knowledge_continue_checked(
        &mut self,
        text: String,
        references: Vec<Id>,
    ) -> Result<(), String> {
        if text.trim().is_empty() {
            return Err("暂无可继续的摘要".into());
        }
        let versions = self.knowledge_draft_versions(&references)?;
        self.sync_agent_workspace();
        self.new_parallel();
        let c = &mut self.conversation;
        c.input.set_text(&text);
        c.input.set_caret(text.len(), false);
        c.draft_sources = versions;
        self.show_knowledge_agent();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use winc_knowledge::{Article, WorkKind};

    #[test]
    fn queued_knowledge_is_rechecked_on_send_and_steer() {
        let mut state = State::default();
        let first = Path::new("test-debug");
        let other = Path::new("test-2027");
        let project = state.add_project("sample", WorkKind::Unknown).unwrap();
        state.bind(first, project, Vec::new()).unwrap();
        state.bind(other, project, Vec::new()).unwrap();
        let article = Article {
            title: "调试指南".into(),
            project,
            branch: "v27".into(),
            body: "固定图纸和视口".into(),
            verified: true,
            ..Default::default()
        };
        let id = state.save_article(article, 0).unwrap();
        let queued = checked_versions(&state, [id], first, "v27", None).unwrap();
        revalidate(&state, &queued, other, "v27", None).unwrap();
        assert!(revalidate(&state, &queued, first, "", None).is_err());
        assert!(revalidate(&state, &queued, first, "v28", None).is_err());
        assert!(revalidate(&state, &queued, Path::new("tools"), "v27", None).is_err());
        state.bind(first, 0, Vec::new()).unwrap();
        assert!(revalidate(&state, &queued, first, "v27", None).is_err());
        state.articles[0].no_ai = true;
        assert!(revalidate(&state, &queued, other, "v27", None).is_err());
        state.articles[0].no_ai = false;
        state.articles[0].version += 1;
        assert!(revalidate(&state, &queued, other, "v27", None).is_err());
    }

    #[test]
    fn store_and_attachments_cannot_be_passed_as_plain_files() {
        let root = std::env::temp_dir().join("knowledge-store-fixture");
        assert!(check_path(&root, &root.join("article/1.md")).is_err());
        assert!(check_path(&root, &root.join("index.db")).is_err());
        assert!(check_path(&root, &root.with_extension("md")).is_ok());
        assert_eq!(reference_id("@知识库#37 · 手动引用"), Some(37));
        assert_eq!(label_version("@知识库#37 v23 · 手动引用"), Some(23));
        assert_eq!(reference_id("@thread:1 其他会话"), None);
    }

    #[test]
    fn ordinary_agent_files_do_not_open_the_knowledge_database() {
        let app = App::for_test(
            winc_editor::Editor::default(),
            winc_config::Config::default(),
        );
        let protected = app.knowledge_root().unwrap();
        let ordinary = protected.with_file_name("code").join("src/main.rs");
        assert!(!protected.exists());
        assert!(app.check_knowledge_path(&ordinary).is_ok());
        assert!(
            app.check_knowledge_path(&protected.join("article/new/1.md"))
                .is_err()
        );
        assert!(!protected.exists());
    }

    #[test]
    fn module_scope_uses_directory_components_and_a_real_workspace_file() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("checkout");
        let target = repo.join("src/display/cache/renderer.rs");
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::write(&target, "").unwrap();
        let file = ModuleTarget::from_file(&repo, &target).unwrap();
        for allowed in ["src", "src/display", "src/display/cache", r"src\display"] {
            assert!(file.includes(allowed), "{allowed}");
        }
        for denied in [
            "",
            ".",
            "display",
            "src/dis",
            "src/display/cache/renderer.rs",
            "/src/display",
            "src/../src",
            "src//display",
            "C:/src/display",
        ] {
            assert!(!file.includes(denied), "{denied}");
        }
        assert!(ModuleTarget::from_file(&repo, &repo.join("src/display/cache")).is_none());
        assert!(ModuleTarget::from_file(&repo, &repo.join("src/display/missing.rs")).is_none());
        assert!(ModuleTarget::from_file(&repo, &tmp.path().join("outside.rs")).is_none());
    }

    #[test]
    fn enqueue_rechecks_the_active_file_and_dispatch_rechecks_that_same_target() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("debug");
        let clone = tmp.path().join("release");
        let source = repo.join("src/display/cache/renderer.rs");
        let other = repo.join("src/display_old/renderer.rs");
        for file in [&source, &other] {
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, "fn fixture() {}").unwrap();
        }
        std::fs::create_dir_all(&clone).unwrap();
        let mut editor = winc_editor::Editor::default();
        editor.workspace = Some(winc_editor::Workspace::open(&repo).unwrap());
        editor.open(&source);
        let mut app = App::for_test(editor, winc_config::Config::default());
        let cwd = app.editor.root().unwrap().to_owned();
        // Supply a synthetic conversation without starting an adapter.
        app.conversation.started = true;
        app.conversation.deleted = true;
        app.conversation.workspace = Some(cwd.clone());
        app.conversation.cwd = cwd.clone();
        let store = app.knowledge_store().unwrap();
        let id = store
            .update(|s| {
                let project = s.add_project("CAD", WorkKind::Company)?;
                s.bind(&cwd, project, vec![])?;
                s.bind(&clone, project, vec![])?;
                s.save_article(
                    Article {
                        project,
                        verified: true,
                        module: "src/display".into(),
                        title: "显示模块".into(),
                        body: "清空图形缓存".into(),
                        ..Default::default()
                    },
                    0,
                )
            })
            .unwrap();
        app.knowledge_attach(id).unwrap();
        assert!(app.conversation.extra[0].contains("模块 src/display"));
        app.editor.open(&other);
        assert!(app.knowledge_authorization().is_err());
        assert!(app.knowledge_attach(id).is_err());
        app.editor.new_untitled();
        assert!(app.knowledge_authorization().is_err());
        app.editor.open(&source);
        let queued = app.knowledge_authorization().unwrap().unwrap();
        app.editor.open(&other);
        let mut blocks = vec![];
        queued.resolve(&cwd, &mut blocks).unwrap();
        assert!(blocks[0].contains("renderer.rs") && blocks[0].contains("清空图形缓存"));
        assert!(queued.resolve(&clone, &mut blocks).is_err());
        std::fs::remove_file(&source).unwrap();
        assert!(queued.resolve(&cwd, &mut blocks).is_err());
        assert_eq!(blocks.len(), 1);
    }

    #[test]
    fn queued_body_is_loaded_only_if_still_authorized() {
        let temp = tempfile::tempdir().unwrap();
        let repo = temp.path().join("checkout");
        let head = repo.join(".git").join("HEAD");
        std::fs::create_dir_all(head.parent().unwrap()).unwrap();
        std::fs::write(&head, "ref: refs/heads/v27\n").unwrap();
        let store = Store::open(temp.path().join("knowledge")).unwrap();
        let id = store
            .update(|state| {
                let project = state.add_project("sample", WorkKind::Unknown)?;
                state.bind(&repo, project, Vec::new())?;
                state.save_article(
                    Article {
                        title: "检查步骤".into(),
                        project,
                        branch: "v27".into(),
                        body: "只在发送时加载".into(),
                        verified: true,
                        ..Default::default()
                    },
                    0,
                )
            })
            .unwrap();
        let prompt = Prompt {
            id: 1,
            blocks: vec!["请复查".into()],
            images: vec![],
            chips: vec![],
            extra: vec![format!("@知识库#{id} · 排查")],
            authorization: Some(Authorization {
                store: store.clone(),
                attached: vec![id],
                versions: vec![(id, 1)],
                target: None,
                draft_sources: vec![],
            }),
        };
        assert!(prompt.authorized_blocks(&repo).unwrap()[1].contains("只在发送时加载"));
        assert_eq!(prompt.blocks.len(), 1);
        let path = store.article_path(id);
        std::fs::write(&path, "changed outside the app").unwrap();
        assert!(prompt.authorized_blocks(&repo).is_err());
        std::fs::write(&path, "只在发送时加载").unwrap();
        std::fs::write(&head, "ref: refs/heads/v28\n").unwrap();
        assert!(prompt.authorized_blocks(&repo).is_err());
        std::fs::write(&head, "ref: refs/heads/v27\n").unwrap();
        store
            .update(|state| {
                state.articles[0].no_ai = true;
                Ok(())
            })
            .unwrap();
        assert!(prompt.authorized_blocks(&repo).is_err());
        assert_eq!(prompt.blocks, vec!["请复查"]);
    }
}
