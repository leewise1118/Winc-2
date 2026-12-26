//! Article and proposal commands. Editing a Markdown mirror is a manual action.
//! A proposal is always separate from the active article until it is reviewed.
use super::*;
use winc_knowledge::{Activity, Article, Candidate, Decision, Id, State};

const MISSING: &str = "找不到文章，请刷新知识库";
const CHANGED: &str = "原文已更新，请保留手工修改并重新核对最新版本";
const CANDIDATE_CHANGED: &str = "建议或相关记录已更新，请重新打开审核页";
const PENDING: &str = "只会保存为待审核建议。请移除客户资料、本地路径和临时调试参数。";

fn article(s: &State, id: Id, expected: u64) -> Result<&Article, String> {
    let a = s.article(id).ok_or(MISSING)?;
    if a.version != expected {
        return Err(CHANGED.into());
    }
    Ok(a)
}

fn proposal(s: &State, id: Id) -> Result<&Candidate, String> {
    s.candidate(id)
        .filter(|c| matches!(c.decision, Decision::Pending | Decision::Deferred))
        .ok_or_else(|| "建议已处理或不存在".into())
}

fn editable_target(s: &State, id: Id) -> Result<&Article, String> {
    let a = s.article(id).ok_or(MISSING)?;
    if a.no_ai || a.protected || a.archived {
        return Err("原文已受保护、禁止 AI 引用或已归档，可在文章页手工编辑".into());
    }
    Ok(a)
}

fn source(s: &State, id: Id) -> Result<&Activity, String> {
    let a = s.activity(id).ok_or("找不到日志来源")?;
    if a.project == 0 || s.project(a.project).is_none() {
        return Err("请先在日志中确认项目归属".into());
    }
    if a.stale
        || a.references
            .iter()
            .any(|&id| !s.allowed(id, &a.workspace, ""))
    {
        return Err("来源已失效或引用受限，不能提炼为共享文章".into());
    }
    if !a.workspace.as_os_str().is_empty() && s.project_for(&a.workspace) != a.project {
        return Err("来源工作区的项目归属已变化，请先复核".into());
    }
    Ok(a)
}

fn parts(text: &str) -> impl Iterator<Item = &str> {
    text.split([',', '，', '、', ';', '；'])
        .map(str::trim)
        .filter(|t| !t.is_empty())
}

fn article_id(s: &State, value: &str) -> Result<Id, String> {
    let value = value.trim();
    if let Ok(id) = value.trim_start_matches('#').parse::<Id>() {
        return s
            .article(id)
            .map(|a| a.id)
            .ok_or_else(|| format!("找不到文章 #{id}"));
    }
    let mut matched = s.articles.iter().filter(|a| a.title == value);
    let id = matched.next().ok_or("请填写已有文章的编号或完整标题")?.id;
    if matched.next().is_some() {
        return Err("存在重名文章，请填写编号".into());
    }
    Ok(id)
}

fn article_form(action: Action, doc: &Article) -> Form {
    let refs = doc
        .references
        .iter()
        .map(|id| format!("#{id}"))
        .collect::<Vec<_>>()
        .join("、");
    let mut f = Form::new(
        action,
        if doc.id == 0 {
            "新建文章"
        } else {
            "编辑文章"
        },
        &[
            ("标题", &doc.title),
            ("专题", &doc.tags.join("、")),
            ("适用分支", &doc.branch),
            ("模块", &doc.module),
            ("引用文章", &refs),
            ("Markdown", &doc.body),
        ],
        Some(5),
    );
    f.version = doc.version;
    f.project = doc.project;
    f.hint="右上角可切换项目。专题和文章编号用逗号分开。模块填相对目录，如 src/display。分支和模块留空表示项目通用，正文修改后需重新验证。".into();
    f
}

fn save_form(s: &mut State, id: Id, f: &Form) -> Result<Id, String> {
    let mut a = if id == 0 {
        Article::default()
    } else {
        article(s, id, f.version)?.clone()
    };
    let references = parts(f.text(4))
        .map(|v| article_id(s, v))
        .collect::<Result<Vec<_>, _>>()?;
    if a.project != f.project
        || a.branch != f.text(2).trim()
        || a.module != f.text(3).trim()
        || a.body != f.text(5)
        || a.references != references
        || a.title != f.text(0).trim()
    {
        a.verified = false;
    }
    a.project = f.project;
    a.title = f.text(0).trim().to_owned();
    a.tags = parts(f.text(1)).map(str::to_owned).collect();
    a.branch = f.text(2).trim().to_owned();
    a.module = f.text(3).trim().to_owned();
    a.references = references;
    a.body = f.text(5).to_owned();
    s.save_article(a, f.version)
}

fn candidate_form(
    action: Action,
    title: &str,
    body: &str,
    reason: &str,
    branch: &str,
    version: u64,
) -> Form {
    let mut f = Form::new(
        action,
        "编辑待审核建议",
        &[
            ("标题", title),
            ("依据或理由", reason),
            ("适用分支", branch),
            ("建议正文", body),
        ],
        Some(3),
    );
    f.version = version;
    f.hint = PENDING.into();
    f.submit = "提交审核".into();
    f
}

fn candidate_versions(s: &State, c: &Candidate) -> Vec<(Id, u64)> {
    s.article(c.article)
        .map(|a| (a.id, a.version))
        .into_iter()
        .chain(
            c.article_versions
                .keys()
                .filter_map(|&id| s.article(id).map(|a| (id, a.version))),
        )
        .chain(
            c.sources
                .iter()
                .filter_map(|&id| s.activity(id).map(|a| (a.id, a.revision))),
        )
        .collect()
}

fn edit_candidate_form(s: &State, id: Id) -> Result<Form, String> {
    let c = proposal(s, id)?;
    let mut f = candidate_form(
        Action::EditCandidate(id),
        &c.title,
        &c.body,
        &c.reason,
        &c.branch,
        s.revision,
    );
    f.candidate_baseline = Some(c.clone());
    f.library_versions = candidate_versions(s, c);
    f.hint = "请对照最新原文和来源修改建议。保存后重新显示差异，接受发布后生效。".into();
    Ok(f)
}

fn save_candidate(s: &mut State, f: &Form) -> Result<Id, String> {
    let title = f.text(0).trim().to_owned();
    let reason = f.text(1).trim().to_owned();
    let branch = f.text(2).trim().to_owned();
    let body = f.text(3).to_owned();
    if title.is_empty() || body.trim().is_empty() {
        return Err("请补充建议标题和正文".into());
    }
    let mut c = Candidate {
        title,
        reason,
        body,
        branch,
        ..Default::default()
    };
    match f.action {
        Action::Propose(id) => {
            let target = editable_target(s, id)?;
            if target.version != f.version {
                return Err(CHANGED.into());
            }
            if target.branch != c.branch {
                return Err("请在文章页手工修改适用分支".into());
            }
            c.article = id;
            c.project = target.project;
            c.base_version = target.version;
            c.sources.clone_from(&target.sources);
        }
        Action::Extract(id) => {
            let a = source(s, id)?;
            if a.revision != f.version {
                return Err(CANDIDATE_CHANGED.into());
            }
            c.sources.push(id);
            c.project = a.project;
        }
        Action::EditCandidate(id) => {
            let old = proposal(s, id)?;
            if f.candidate_baseline.as_ref() != Some(old)
                || f.library_versions != candidate_versions(s, old)
            {
                return Err(CANDIDATE_CHANGED.into());
            }
            let mut changed = old.clone();
            for (&id, version) in &mut changed.article_versions {
                *version = s.article(id).ok_or(CANDIDATE_CHANGED)?.version;
            }
            if old.article != 0 {
                let target = editable_target(s, old.article)?;
                if target.project != old.project || target.branch != c.branch {
                    return Err("项目或分支范围已变，请重新提议".into());
                }
                changed.base_version = target.version;
            }
            for &source_id in &old.sources {
                let a = source(s, source_id)?;
                if a.project != old.project {
                    return Err("日志归属已改变，请重新提议".into());
                }
                changed.source_versions.insert(a.id, a.revision);
            }
            changed.title = c.title;
            changed.reason = c.reason;
            changed.branch = c.branch;
            changed.body = c.body;
            changed.edited = true;
            changed.decision = Decision::Pending;
            *s.candidates
                .iter_mut()
                .find(|v| v.id == id)
                .ok_or(CANDIDATE_CHANGED)? = changed;
            return Ok(id);
        }
        _ => return Err("无效的审核操作".into()),
    }
    let id = s.propose(c)?;
    proposal(s, id).map_err(|_| "同一依据的建议已处理，请补充新依据")?;
    Ok(id)
}

fn split_at(body: &str, line: &str) -> Result<usize, String> {
    let n = line
        .trim()
        .parse::<usize>()
        .map_err(|_| "请填写新文章的起始行号")?;
    if n < 2 {
        return Err("请从第二行或后面的行开始拆分".into());
    }
    body.match_indices('\n')
        .nth(n - 2)
        .map(|(at, _)| at + 1)
        .filter(|&at| !body[..at].trim().is_empty() && !body[at..].trim().is_empty())
        .ok_or_else(|| "请选择能保留两部分正文的行号".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use winc_knowledge::WorkKind;

    fn fixture() -> (State, Id) {
        let mut s = State::default();
        let project = s.add_project("CAD", WorkKind::Company).unwrap();
        let id = s
            .save_article(
                Article {
                    title: "回归记录".into(),
                    body: "先固定样图\n再核对视口".into(),
                    project,
                    verified: true,
                    ..Default::default()
                },
                0,
            )
            .unwrap();
        (s, id)
    }

    #[test]
    fn new_article_preserves_character_boundaries_and_is_not_verified() {
        let (mut s, id) = fixture();
        let project = s.article(id).unwrap().project;
        let mut f = article_form(
            Action::NewArticle,
            &Article {
                project,
                ..Default::default()
            },
        );
        assert!(save_form(&mut s, 0, &f).is_err());
        f.fields[0].set_text("排查方法");
        f.fields[4].set_text(&format!("#{id}"));
        f.fields[5].set_text("第一步\n\n第二步 📝");
        let saved = save_form(&mut s, 0, &f).unwrap();
        let doc = s.article(saved).unwrap();
        assert_eq!(doc.body, "第一步\n\n第二步 📝");
        assert_eq!(doc.project, project);
        assert_eq!(doc.references, vec![id]);
        assert_eq!(doc.version, 1);
        assert!(!doc.verified);
    }

    #[test]
    fn edited_forms_check_versions_and_invalidate_verification() {
        let (mut s, id) = fixture();
        let mut f = article_form(Action::EditArticle(id), s.article(id).unwrap());
        f.fields[1].set_text("性能、回归,性能");
        f.fields[5].set_text("新的复测步骤");
        save_form(&mut s, id, &f).unwrap();
        let doc = s.article(id).unwrap();
        assert_eq!(doc.body, "新的复测步骤");
        assert_eq!(doc.tags.len(), 2);
        assert!(!doc.verified);
        assert!(save_form(&mut s, id, &f).is_err());
        assert_eq!(s.history.len(), 1);
    }

    #[test]
    fn stale_proposals_require_a_new_review_and_protected_targets_stay_unchanged() {
        let (mut s, id) = fixture();
        let doc = s.article(id).unwrap().clone();
        let f = candidate_form(Action::Propose(id), &doc.title, "新建议", "复测记录", "", 1);
        let pid = save_candidate(&mut s, &f).unwrap();
        let stale = edit_candidate_form(&s, pid).unwrap();
        assert_eq!(s.article(id).unwrap().body, doc.body);
        let mut edited = doc;
        edited.body = "人工修正".into();
        s.save_article(edited, 1).unwrap();
        assert!(s.accept(pid).is_err());
        assert!(save_candidate(&mut s, &stale).is_err());
        let mut f = edit_candidate_form(&s, pid).unwrap();
        f.fields[1].set_text("新增证据");
        f.fields[3].set_text("经核对后的建议");
        s.revision += 1;
        save_candidate(&mut s, &f).unwrap();
        assert!(save_candidate(&mut s, &f).is_err());
        assert_eq!(s.candidate(pid).unwrap().base_version, 2);
        assert_eq!(s.article(id).unwrap().body, "人工修正");
        s.articles[0].protected = true;
        assert!(s.accept(pid).is_err());
        assert_eq!(s.article(id).unwrap().body, "人工修正");
    }

    #[test]
    fn references_and_split_lines_keep_unicode_boundaries() {
        let (s, id) = fixture();
        let body = &s.article(id).unwrap().body;
        assert_eq!(article_id(&s, &format!("#{id}")).unwrap(), id);
        assert_eq!(article_id(&s, "回归记录").unwrap(), id);
        assert_eq!(&body[split_at(body, "2").unwrap()..], "再核对视口");
        assert!(split_at(body, "1").is_err());
        assert!(split_at(body, "3").is_err());
    }
}

impl App {
    fn check_article_current(&self, id: Id) -> Result<(), String> {
        if id == 0 {
            return Ok(());
        }
        self.check_article_buffer(id)?;
        let path = self.knowledge_store()?.article_path(id);
        let disk = winc_backend::fs::read_to_string(&path).map_err(|e| e.to_string())?;
        if disk != self.knowledge.data.article(id).ok_or(MISSING)?.body {
            return Err("源文件与当前文章不同，请先导入已保存的 Markdown 或刷新知识库".into());
        }
        Ok(())
    }

    fn check_article_buffer(&self, id: Id) -> Result<(), String> {
        if id == 0 {
            return Ok(());
        }
        let path = self.knowledge_store()?.article_path(id);
        let key = winc_config::files::canonicalize(&path).unwrap_or(path);
        if self.editor.documents.iter().any(|d| {
            d.is_dirty()
                && d.path.as_deref().is_some_and(|p| {
                    p == key
                        || winc_config::files::canonicalize(p)
                            .as_ref()
                            .is_ok_and(|p| p == &key)
                })
        }) {
            return Err("源文件有未保存的修改，请先在编辑器中保存并导入".into());
        }
        Ok(())
    }

    fn show_library_article(&mut self, id: Id) {
        self.knowledge.article = id;
        self.knowledge.hide_inspector = false;
        self.k_page(Page::Article);
    }

    pub(super) fn library_action(&mut self, action: Action) -> Result<(), String> {
        let k = &self.knowledge;
        let s = &k.data;
        match action {
            Action::NewArticle => {
                let project = if k.project != 0 {
                    k.project
                } else {
                    self.editor.root().map_or(0, |root| s.project_for(root))
                };
                let tags = if k.tag.is_empty() {
                    Vec::new()
                } else {
                    vec![k.tag.clone()]
                };
                self.k_form(article_form(
                    action,
                    &Article {
                        project,
                        tags,
                        ..Default::default()
                    },
                ));
            }
            Action::EditArticle(id) => {
                self.check_article_current(id)?;
                self.k_form(article_form(action, s.article(id).ok_or(MISSING)?));
            }
            Action::ArticleSource(id) => {
                let version = s.article(id).ok_or(MISSING)?.version;
                let store = self.knowledge_store()?;
                store.sync_mirrors()?;
                let path = store.article_path(id);
                self.knowledge.opened_versions.insert(id, version);
                self.k_close();
                self.open_path(&path);
            }
            Action::ImportArticle(id) => {
                self.check_article_buffer(id)?;
                let a = s.article(id).ok_or(MISSING)?;
                let path = self.knowledge_store()?.article_path(id);
                let disk = winc_backend::fs::read_to_string(&path).map_err(|e| e.to_string())?;
                if disk == a.body {
                    self.k_message("已保存的 Markdown 与知识库一致");
                    return Ok(());
                }
                let mut f = Form::new(
                    action,
                    format!("导入已保存版 · 替换 v{}", a.version),
                    &[("文件正文", &disk)],
                    Some(0),
                );
                f.version = a.version;
                f.submit = "确认导入".into();
                f.hint = if k.opened_versions.get(&id).is_some_and(|&v| v != a.version) {
                    "打开文件后知识库版本已改变。请对照最新文章和文件，确认采用此版才继续。"
                } else {
                    "导入后保留旧版与来源，文章需重新验证。请在源文件中修改正文。"
                }
                .into();
                self.k_form(f);
            }
            Action::SplitArticle(id) => {
                let a = s.article(id).ok_or(MISSING)?;
                let lines = a.body.lines().count();
                if lines < 2 {
                    return Err("正文只有一行，请先编辑换行".into());
                }
                let mut f = Form::new(
                    action,
                    "拆分文章",
                    &[("新标题", ""), ("从第几行", "2")],
                    None,
                );
                f.version = a.version;
                f.hint = format!(
                    "正文共 {lines} 行。指定行及后续内容将移入新文章，保留项目、来源和权限。"
                );
                f.submit = "拆分".into();
                self.k_form(f);
            }
            Action::MergeArticle(id) => {
                let target = s.article(id).ok_or(MISSING)?;
                let names = s
                    .articles
                    .iter()
                    .filter(|a| {
                        a.id != id
                            && a.project == target.project
                            && a.module == target.module
                            && a.branch == target.branch
                            && !a.archived
                    })
                    .take(4)
                    .map(|a| format!("#{} {}", a.id, a.title))
                    .collect::<Vec<_>>();
                if names.is_empty() {
                    return Err("暂无相同项目、分支和模块的可合并文章".into());
                }
                let mut f = Form::new(action, "合并到当前文章", &[("另一个编号", "")], None);
                f.library_versions = s
                    .articles
                    .iter()
                    .filter(|a| {
                        a.project == target.project
                            && a.branch == target.branch
                            && a.module == target.module
                            && !a.archived
                    })
                    .map(|a| (a.id, a.version))
                    .collect();
                f.hint = format!(
                    "另一篇文章将归档，来源和权限保留。可选文章包括 {}",
                    names.join("、")
                );
                f.submit = "确认合并".into();
                self.k_form(f);
            }
            Action::Pin(id)
            | Action::Protect(id)
            | Action::NoAi(id)
            | Action::Verify(id)
            | Action::Archive(id)
            | Action::Rollback(id) => {
                let version = s.article(id).ok_or(MISSING)?.version;
                if matches!(action, Action::Rollback(_) | Action::Verify(_)) {
                    self.check_article_current(id)?;
                }
                self.k_change(|s| {
                    let mut a = article(s, id, version)?.clone();
                    match action {
                        Action::Pin(_) => {
                            let current =
                                s.articles.iter_mut().find(|v| v.id == id).ok_or(MISSING)?;
                            current.pinned = !current.pinned;
                            return Ok(());
                        }
                        Action::Protect(_) => a.protected = !a.protected,
                        Action::NoAi(_) => a.no_ai = !a.no_ai,
                        Action::Verify(_) => {
                            a.verified = !a.verified || a.stale;
                            a.stale = false;
                        }
                        Action::Archive(_) => a.archived = !a.archived,
                        Action::Rollback(_) => return s.rollback(id),
                        _ => unreachable!(),
                    }
                    s.save_article(a, version).map(|_| ())
                })?;
                if matches!(action, Action::NoAi(_) | Action::Archive(_)) {
                    self.k_message("已更新引用权限，相关摘要请重新核对");
                }
            }
            Action::Attach(id) => {
                self.knowledge_attach(id)?;
                self.k_close();
            }
            Action::ExportArticle(id) => {
                let doc = s.article(id).ok_or(MISSING)?;
                let mut f = Form::new(
                    action,
                    "撰写对外摘要",
                    &[("标题", ""), ("公开内容", "")],
                    Some(1),
                );
                f.hint = "请手工撰写获准披露的内容。原文、来源和附件均不会自动带入。".into();
                f.submit = "预览摘要".into();
                f.version = doc.version;
                self.k_form(f);
            }
            Action::Extract(id) => {
                let a = source(s, id)?;
                let title = if a.task.is_empty() {
                    String::new()
                } else {
                    format!("排查经验 · {}", a.task)
                };
                let mut f = candidate_form(
                    action,
                    &title,
                    "",
                    &format!("工作日志 #{id}"),
                    "",
                    a.revision,
                );
                f.hint = format!("提炼可复用的方法，不会自动带入日志原文。{PENDING}");
                self.k_form(f);
            }
            Action::Propose(id) => {
                let a = editable_target(s, id)?;
                self.k_form(candidate_form(
                    action, &a.title, &a.body, "", &a.branch, a.version,
                ));
            }
            Action::Candidate(id) => {
                let project = proposal(s, id)?.project;
                if k.project != 0 {
                    self.knowledge.project = project;
                }
                self.knowledge.candidate = id;
                self.k_page(Page::Audit);
            }
            Action::EditCandidate(id) => {
                self.k_form(edit_candidate_form(s, id)?);
            }
            Action::Decide(id, decision) => {
                let expected = proposal(s, id)?.clone();
                if decision == Decision::Accepted {
                    self.check_article_current(expected.article)?;
                }
                let published = self.k_change(|s| {
                    if proposal(s, id)? != &expected {
                        return Err(CANDIDATE_CHANGED.into());
                    }
                    if decision == Decision::Accepted {
                        return s.accept(id).map(Some);
                    }
                    let candidate = s
                        .candidates
                        .iter_mut()
                        .find(|c| c.id == id)
                        .ok_or(CANDIDATE_CHANGED)?;
                    candidate.decision = decision;
                    Ok(None)
                })?;
                if let Some(id) = published {
                    self.show_library_article(id);
                } else {
                    self.knowledge.candidate = self
                        .knowledge
                        .data
                        .candidates
                        .iter()
                        .find(|c| {
                            c.decision == Decision::Pending
                                && (self.knowledge.project == 0
                                    || c.project == self.knowledge.project)
                        })
                        .map_or(0, |c| c.id);
                    self.k_page(Page::Audit);
                    self.k_message(if decision == Decision::Deferred {
                        "已延期，仍可在审核列表中查看"
                    } else {
                        "已拒绝，原有文章保持不变"
                    });
                }
            }
            _ => return Err("此操作不适用于知识库".into()),
        }
        Ok(())
    }

    pub(super) fn library_submit(&mut self, f: &Form) -> Result<(), String> {
        match f.action {
            Action::NewArticle | Action::EditArticle(_) => {
                let id = if let Action::EditArticle(id) = f.action {
                    id
                } else {
                    0
                };
                self.check_article_current(id)?;
                let saved = self.k_change(|s| save_form(s, id, f))?;
                if self.knowledge.project != 0 {
                    self.knowledge.project = f.project;
                }
                self.show_library_article(saved);
            }
            Action::ImportArticle(id) => {
                self.check_article_buffer(id)?;
                let path = self.knowledge_store()?.article_path(id);
                self.k_change(|s| {
                    let mut a = article(s, id, f.version)?.clone();
                    let disk =
                        winc_backend::fs::read_to_string(&path).map_err(|e| e.to_string())?;
                    if disk != f.text(0) {
                        return Err("文件与预览不一致，请重新打开导入预览".into());
                    }
                    a.body = disk;
                    a.verified = false;
                    s.save_article(a, f.version)
                })?;
                self.knowledge.opened_versions.remove(&id);
                self.show_library_article(id);
            }
            Action::SplitArticle(id) => {
                self.check_article_buffer(id)?;
                let next = self.k_change(|s| {
                    let a = article(s, id, f.version)?;
                    let at = split_at(&a.body, f.text(1))?;
                    s.split_article(id, f.version, at, f.text(0))
                })?;
                self.show_library_article(next);
            }
            Action::MergeArticle(id) => {
                let other = article_id(&self.knowledge.data, f.text(0))?;
                self.check_article_current(id)?;
                self.check_article_current(other)?;
                self.k_change(|s| {
                    for target in [id, other] {
                        let (_, version) = f
                            .library_versions
                            .iter()
                            .find(|(key, _)| *key == target)
                            .ok_or(CHANGED)?;
                        article(s, target, *version)?;
                    }
                    s.merge_articles(id, other)
                })?;
                self.show_library_article(id);
            }
            Action::ExportArticle(id) => {
                let current = self.knowledge_store()?.load()?;
                article(&current, id, f.version)?;
                if f.fields.len() > 1 {
                    let (title, body) = (f.text(0).trim(), f.text(1).trim());
                    if title.is_empty() || body.is_empty() {
                        return Err("请填写对外摘要的标题和内容".into());
                    }
                    let content = format!("# {title}\n\n{body}");
                    let mut preview = Form::new(
                        f.action.clone(),
                        "核对最终对外摘要",
                        &[("", &content)],
                        Some(0),
                    );
                    preview.version = f.version;
                    preview.hint="检查客户信息、图纸、源码、内部地址、任务号和附件。仅在获准后复制，未获许可请取消。不会自动发送。".into();
                    preview.submit = "已核准并复制".into();
                    self.k_form(preview);
                } else {
                    if f.text(0).trim().is_empty() {
                        return Err("摘要为空".into());
                    }
                    self.set_clipboard(f.text(0).to_owned(), false);
                    self.k_message("已复制经你核对的摘要，原文保持不变");
                }
            }
            Action::Propose(_) | Action::Extract(_) | Action::EditCandidate(_) => {
                let id = self.k_change(|s| save_candidate(s, f))?;
                if self.knowledge.project != 0 {
                    self.knowledge.project = proposal(&self.knowledge.data, id)?.project;
                }
                self.knowledge.candidate = id;
                self.k_page(Page::Audit);
            }
            _ => return Err("此表单不适用于知识库".into()),
        }
        Ok(())
    }
}
