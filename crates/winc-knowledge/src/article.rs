//! Versioned knowledge. Candidate text never becomes current until explicitly accepted.
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

use crate::{Article, Candidate, Decision, Id, State};

fn unique<T: Ord>(values: &mut Vec<T>) {
    values.sort();
    values.dedup();
}

impl State {
    /// Search as a human reader; AI clients also have to pass allowed_in.
    /// Tags form cross-project topics without moving article bodies.
    pub fn search_articles(&self, query: &str, project: Id, tag: &str) -> Vec<&Article> {
        let query = query.trim().to_lowercase();
        let mut results = Vec::new();
        for article in &self.articles {
            if article.archived
                || (project != 0 && article.project != project)
                || (!tag.is_empty() && !article.tags.iter().any(|s| s == tag))
            {
                continue;
            }
            let title = article.title.to_lowercase();
            let rank = if title == query {
                0
            } else if title.contains(&query) {
                1
            } else if article
                .tags
                .iter()
                .any(|t| t.to_lowercase().contains(&query))
                || article
                    .sources
                    .iter()
                    .filter_map(|&id| self.activity(id))
                    .any(|a| a.task.to_lowercase().contains(&query))
            {
                2
            } else if article.body.to_lowercase().contains(&query) {
                3
            } else {
                continue;
            };
            results.push((rank, article));
        }
        results.sort_by_key(|&(rank, a)| (rank, !a.pinned, std::cmp::Reverse(a.updated), a.id));
        results.into_iter().map(|(_, article)| article).collect()
    }

    pub fn backlinks(&self, id: Id) -> Vec<&Article> {
        self.articles
            .iter()
            .filter(|a| !a.archived && a.references.contains(&id))
            .collect()
    }

    /// All references, including dependencies of a summary, must still be shareable.
    pub fn allowed_in(&self, article: Id, root: &Path, branch: &str, module: &str) -> bool {
        let project = self.project_for(root);
        if project == 0 || self.project(project).is_none() {
            return false;
        }
        let mut pending = vec![article];
        let mut checked = BTreeSet::new();
        while let Some(id) = pending.pop() {
            if !checked.insert(id) {
                continue;
            }
            let Some(a) = self.article(id) else {
                return false;
            };
            if a.project != project
                || a.archived
                || a.no_ai
                || a.stale
                || !a.verified
                || (!a.branch.is_empty() && a.branch != branch)
                || (!a.module.is_empty() && a.module != module)
            {
                return false;
            }
            pending.extend(&a.references);
            for &source in &a.sources {
                let Some(activity) = self.activity(source) else {
                    return false;
                };
                if activity.stale
                    || activity.project != project
                    || (!activity.workspace.as_os_str().is_empty()
                        && self.project_for(&activity.workspace) != project)
                {
                    return false;
                }
                pending.extend(&activity.references);
            }
        }
        true
    }

    pub fn allowed(&self, article: Id, root: &Path, branch: &str) -> bool {
        self.allowed_in(article, root, branch, "")
    }

    /// An article may depend on another indirectly through one or more journal rows.
    /// Walk both kinds of edge to a fixed point, even if a review cites an earlier version
    /// of the article it is now correcting.
    pub(crate) fn expand_dependents(&self, changed: &mut BTreeSet<Id>) {
        let mut children = BTreeMap::<Id, Vec<Id>>::new();
        let mut from_log = BTreeMap::<Id, Vec<Id>>::new();
        for doc in &self.articles {
            for &id in &doc.references {
                children.entry(id).or_default().push(doc.id);
            }
            for &id in &doc.sources {
                from_log.entry(id).or_default().push(doc.id);
            }
        }
        for row in &self.activities {
            if let Some(docs) = from_log.get(&row.id) {
                for &id in &row.references {
                    children.entry(id).or_default().extend(docs);
                }
            }
        }
        let mut pending: Vec<_> = changed.iter().copied().collect();
        while let Some(id) = pending.pop() {
            if let Some(list) = children.remove(&id) {
                for child in list {
                    if changed.insert(child) {
                        pending.push(child);
                    }
                }
            }
        }
    }

    pub(crate) fn invalidate(&mut self, ids: &[Id], include_self: bool) {
        if ids.is_empty() {
            return;
        }
        let mut changed: BTreeSet<_> = ids.iter().copied().collect();
        self.expand_dependents(&mut changed);
        for activity in &mut self.activities {
            if !activity.stale && activity.references.iter().any(|id| changed.contains(id)) {
                activity.stale = true;
                activity.revision = activity.revision.saturating_add(1);
            }
        }
        for article in &mut self.articles {
            if !article.stale
                && changed.contains(&article.id)
                && (include_self || !ids.contains(&article.id))
            {
                self.history.push(article.clone());
                article.stale = true;
                article.version = article.version.saturating_add(1);
            }
        }
    }

    /// Human edit or explicit approval. Zero version means a new article.
    pub fn save_article(&mut self, mut article: Article, expected: u64) -> Result<Id, String> {
        article.title = article.title.trim().to_owned();
        article.module = article.module.trim().to_owned();
        article.branch = article.branch.trim().to_owned();
        if article.title.is_empty() {
            return Err("请输入文章标题".into());
        }
        if article.project != 0 && self.project(article.project).is_none() {
            return Err("项目不存在".into());
        }
        for tag in &mut article.tags {
            *tag = tag.trim().to_owned();
        }
        article.tags.retain(|s| !s.is_empty());
        unique(&mut article.tags);
        unique(&mut article.sources);
        unique(&mut article.references);
        if article.references.contains(&article.id) {
            return Err("文章不能引用自身".into());
        }
        article.updated = chrono::Utc::now().timestamp();
        article.version = expected.checked_add(1).ok_or("版本号超出范围")?;
        if article.id == 0 {
            if expected != 0 {
                return Err("新文章版本号应为 0".into());
            }
            article.id = self.alloc();
            let id = article.id;
            self.articles.push(article);
            return Ok(id);
        }
        let id = article.id;
        let old = self
            .articles
            .iter_mut()
            .find(|v| v.id == id)
            .ok_or("找不到文章")?;
        if old.version != expected {
            return Err("文章已修改，请重新对照最新版本".into());
        }
        let changed = article.body != old.body
            || article.title != old.title
            || article.project != old.project
            || article.branch != old.branch
            || article.module != old.module
            || article.references != old.references
            || article.sources != old.sources
            || (article.no_ai && !old.no_ai)
            || (article.archived && !old.archived)
            || (!article.verified && old.verified)
            || (article.stale && !old.stale);
        self.history.push(std::mem::replace(old, article));
        if changed {
            self.invalidate(&[id], false);
        }
        Ok(id)
    }

    /// Restoring a previous body records another revision, preserving current access controls.
    pub fn rollback(&mut self, article: Id) -> Result<(), String> {
        let current = self.article(article).ok_or("找不到文章")?;
        let mut old = self
            .history
            .iter()
            .rev()
            .find(|a| a.id == article)
            .ok_or("没有可回滚的历史版本")?
            .clone();
        old.no_ai |= current.no_ai;
        old.protected |= current.protected;
        old.stale |= current.stale;
        self.save_article(old, current.version).map(|_| ())
    }

    /// No duplicate proposals for the same inputs, even after rejection or deferral.
    pub fn propose(&mut self, mut c: Candidate) -> Result<Id, String> {
        if c.body.trim().is_empty() || c.title.trim().is_empty() {
            return Err("请填写候选标题和正文".into());
        }
        if c.project != 0 && self.project(c.project).is_none() {
            return Err("项目不存在".into());
        }
        unique(&mut c.sources);
        if let Some(existing) = self.candidates.iter().find(|v| {
            v.project == c.project
                && v.branch == c.branch
                && ((!c.key.is_empty() && c.key == v.key)
                    || (v.decision == Decision::Rejected
                        && !c.sources.is_empty()
                        && v.sources == c.sources
                        && v.title == c.title
                        && v.body == c.body)
                    || (c.key.is_empty()
                        && v.key.is_empty()
                        && v.article == c.article
                        && c.sources == v.sources
                        && v.title == c.title
                        && v.body == c.body
                        && v.base_version == c.base_version))
        }) {
            return Ok(existing.id);
        }
        if c.article != 0 {
            let current = self.article(c.article).ok_or("原文章不存在")?;
            if current.project != c.project || current.no_ai || current.archived {
                return Err("此文章不在可整理范围内".into());
            }
            if current.version != c.base_version {
                return Err("原文已更新，需重新生成建议".into());
            }
        }
        c.source_versions = c
            .sources
            .iter()
            .filter_map(|&id| self.activity(id).map(|a| (id, a.revision)))
            .collect();
        c.created = chrono::Utc::now().timestamp();
        // Replace only an unedited, still pending generated draft of the same subject.
        // Its stable ID survives late notes. A user's rejection or edit remains intact.
        let kind = c.key.split_once('/').map(|(prefix, _)| prefix);
        if matches!(kind, Some("weekly" | "month"))
            && let Some(existing) = self.candidates.iter_mut().find(|old| {
                old.project == c.project
                    && old.branch == c.branch
                    && old.title == c.title
                    && old.key.split_once('/').map(|(prefix, _)| prefix) == kind
                    && matches!(old.decision, Decision::Pending | Decision::Deferred)
            })
        {
            if !existing.edited {
                c.id = existing.id;
                c.decision = existing.decision;
                *existing = c;
            }
            return Ok(existing.id);
        }
        c.id = self.alloc();
        c.decision = Decision::Pending;
        let id = c.id;
        self.candidates.push(c);
        Ok(id)
    }

    pub fn accept(&mut self, id: Id) -> Result<Id, String> {
        let index = self
            .candidates
            .iter()
            .position(|c| c.id == id)
            .ok_or("找不到候选")?;
        let c = self.candidates[index].clone();
        crate::smart::validate_candidate(self, &c)?;
        if !matches!(c.decision, Decision::Pending | Decision::Deferred) {
            return Err("该候选已经处理".into());
        }
        for source in &c.sources {
            let a = self.activity(*source).ok_or("找不到候选依据")?;
            if c.source_versions
                .get(source)
                .is_some_and(|&v| v != a.revision)
            {
                return Err("候选依据已被修改，请先重新生成建议".into());
            }
            if a.project != c.project
                || !self.usable_activity(a)
                || (!a.workspace.as_os_str().is_empty()
                    && self.project_for(&a.workspace) != c.project)
            {
                return Err("候选依据的归属已改变，请重新核实".into());
            }
        }
        let mut article = if c.article == 0 {
            Article {
                project: c.project,
                branch: c.branch.clone(),
                ..Default::default()
            }
        } else {
            let current = self.article(c.article).ok_or("找不到文章")?;
            if current.protected {
                return Err("文章正文受保护，请手工编辑或先解除保护".into());
            }
            if current.no_ai || current.archived || current.project != c.project {
                return Err("文章已移出整理范围".into());
            }
            if !c.branch.is_empty() && current.branch != c.branch {
                return Err("适用版本有变化，请先核对作用域".into());
            }
            current.clone()
        };
        article.title = c.title;
        article.body = c.body;
        if c.key.starts_with("smart/") {
            article.tags.extend(c.tags);
            article
                .references
                .extend(c.article_versions.keys().copied());
        }
        for source in &c.sources {
            if let Some(activity) = self.activity(*source) {
                article.references.extend(
                    activity
                        .references
                        .iter()
                        .filter(|&&r| r != article.id)
                        .copied(),
                );
            }
        }
        article.sources.extend(c.sources);
        // A monthly progress page is a record, not a validated project rule.
        // It can be explicitly verified later by a human editor.
        article.verified = !c.key.starts_with("month/");
        article.stale = false;
        let article_id = self.save_article(article, c.base_version)?;
        self.candidates[index].decision = Decision::Accepted;
        self.candidates[index].article = article_id;
        Ok(article_id)
    }

    pub fn split_article(
        &mut self,
        id: Id,
        expected: u64,
        at: usize,
        new_title: &str,
    ) -> Result<Id, String> {
        let mut original = self.article(id).ok_or("找不到文章")?.clone();
        if !original.body.is_char_boundary(at)
            || at == 0
            || at == original.body.len()
            || new_title.trim().is_empty()
        {
            return Err("请选择文章中间的分割位置并填写新标题".into());
        }
        let body = original.body.split_off(at);
        let mut new = original.clone();
        original.verified = false;
        self.save_article(original, expected)?;
        new.id = 0;
        new.title = new_title.to_owned();
        new.body = body;
        new.verified = false;
        self.save_article(new, 0)
    }

    pub fn merge_articles(&mut self, target: Id, removed: Id) -> Result<(), String> {
        let mut a = self.article(target).ok_or("找不到保留文章")?.clone();
        let b = self.article(removed).ok_or("找不到合并文章")?;
        if target == removed
            || a.project != b.project
            || a.module != b.module
            || a.branch != b.branch
            || a.archived
            || b.archived
        {
            return Err("请选取作用域相同的两篇未归档文章".into());
        }
        a.body
            .push_str(&format!("\n\n## {}\n\n{}", b.title, b.body));
        a.tags.extend_from_slice(&b.tags);
        a.sources.extend_from_slice(&b.sources);
        a.references.extend_from_slice(&b.references);
        a.references.retain(|id| *id != target && *id != removed);
        a.no_ai |= b.no_ai;
        a.protected |= b.protected;
        a.stale |= b.stale;
        a.verified = false;
        let va = a.version;
        self.save_article(a, va)?;
        // The second article can cite the first. Invalidating that reference
        // records a revision, so archive the resulting version.
        let mut b = self.article(removed).ok_or("找不到合并文章")?.clone();
        let vb = b.version;
        b.archived = true;
        self.save_article(b, vb)?;
        Ok(())
    }
}
