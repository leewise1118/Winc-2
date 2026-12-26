use super::*;
use crate::app::knowledge::SmartAction as Smart;

/// Keep the audit badge, initial selection and queue in the same project scope.
pub(super) fn review_queue(data: &State, project: Id) -> Vec<&Candidate> {
    let mut queue: Vec<_> = data
        .candidates
        .iter()
        .filter(|c| {
            matches!(c.decision, Decision::Pending | Decision::Deferred)
                && (project == 0 || c.project == project)
        })
        .collect();
    queue.sort_by_cached_key(|c| {
        let current = data.article(c.article);
        let conflict = current.is_some_and(|a| a.version != c.base_version)
            || c.reason.contains("冲突")
            || c.article_versions
                .iter()
                .any(|(&id, &v)| data.article(id).is_none_or(|a| a.version != v))
            || c.source_versions
                .iter()
                .any(|(&id, &revision)| data.activity(id).is_none_or(|a| a.revision != revision));
        let affected = data.bindings.values().filter(|&&p| p == c.project).count()
            + current.map_or(0, |a| data.backlinks(a.id).len())
            + c.sources.len();
        (
            c.decision == Decision::Deferred,
            !conflict,
            std::cmp::Reverse(affected),
        )
    });
    queue
}

fn status(article: &Article, p: &Palette) -> (&'static str, Color) {
    if article.archived {
        ("已归档", p.text_muted)
    } else if article.stale {
        ("待复核", p.warning)
    } else if article.verified {
        ("已验证", p.git_added)
    } else {
        ("待验证", p.text_muted)
    }
}

impl Ui<'_, '_> {
    /// A single primary action with a separate target for the scope menu.
    pub(super) fn smart_button(&mut self, right: f32, y: f32) {
        let x = right - 122.;
        let running = self.a.knowledge.smart.running;
        if running {
            self.btn(
                row(x, y, 90., 31.),
                "停止整理",
                false,
                Act::Smart(Smart::Stop),
            );
        } else {
            self.btn(
                row(x, y, 90., 31.),
                "智能整理",
                true,
                Act::Smart(Smart::Run),
            );
        }
        let menu = row(right - 30., y, 30., 31.);
        if self.visible(menu) {
            let hover = self.hit(menu, Act::Smart(Smart::Menu));
            let fill = if running {
                self.p.hover
            } else {
                self.p.accent_fill
            };
            self.fill(menu, RADIUS_ROW, if hover { self.p.selected } else { fill });
            let ink = if running || hover {
                self.p.text
            } else {
                self.p.text_on_accent
            };
            icons::chevron(
                self.f,
                center(menu),
                8.,
                icons::Direction::Down,
                ink,
                self.clip,
            );
        }
    }

    pub(super) fn smart_status(&mut self, x: f32, y: f32, w: f32) -> f32 {
        let k = &self.a.knowledge;
        let p = self.p;
        let running = k.smart.running;
        if k.smart.progress.is_empty() && !running {
            return y;
        }
        let text = if k.smart.progress.is_empty() {
            "正在准备整理任务…"
        } else {
            k.smart.progress.as_str()
        };
        let banner = Rect::new(x, y, w, 42.);
        let action = if running {
            Smart::History
        } else {
            Smart::Audit
        };
        let hover = self.hit(banner, Act::Smart(action));
        self.fill(banner, RADIUS_ROW, if hover { p.hover } else { p.group_bg });
        self.icon(
            x + 17.,
            y + 21.,
            if running { Icon::Clock } else { Icon::History },
            p.accent,
        );
        self.text(x + 34., y + 21., w - 131., text, p.text);
        self.text(
            x + w - 85.,
            y + 21.,
            67.,
            if running {
                "整理历史"
            } else {
                "记忆审核"
            },
            p.accent,
        );
        self.icon(x + w - 15., y + 21., Icon::ChevronRight, p.accent);
        y + 56.
    }

    fn smart_history(&mut self, r: Rect) {
        let k = &self.a.knowledge;
        let p = self.p;
        let x = r.x + 20.;
        let w = r.w - 40.;
        let mut y = self.start(1, r) + 33.;
        self.title(x, y, w - 136., 21., "整理历史");
        self.smart_button(x + w, y);
        y += 47.;
        self.link(row(x, y, 77., 29.), "知识库首页", Act::Browse(0));
        self.btn(
            row(x + w - 190., y, 86., 30.),
            "整理设置",
            false,
            Act::Smart(Smart::Settings),
        );
        self.btn(
            row(x + w - 96., y, 96., 30.),
            "记忆审核",
            true,
            Act::Smart(Smart::Audit),
        );
        y += 30.;
        if !k.smart.progress.is_empty() {
            y = self.paragraph(x, y, w, &k.smart.progress, p.accent) + 14.;
        }
        self.rule(x, y, w);
        y += 16.;
        if k.data.smart_history.is_empty() {
            y = self.paragraph(
                x,
                y,
                w,
                "尚无整理历史。完成一次任务后，可在这里核对处理结果。",
                p.text_muted,
            );
        }
        for item in &k.data.smart_history {
            self.icon(x + 10., y + 11., Icon::History, p.text_muted);
            y = self.paragraph(x + 31., y, w - 36., item, p.text) + 13.;
            self.rule(x + 30., y, w - 30.);
            y += 14.;
        }
        self.finish(1, y + 22.);
    }

    pub(super) fn library(&mut self, r: Rect, pending: &[&Candidate]) {
        let k = &self.a.knowledge;
        if k.browse == 5 {
            self.smart_history(r);
            return;
        }
        let data = &k.data;
        let p = self.p;
        let x = r.x + 20.;
        let w = r.w - 40.;
        let mut y = self.start(1, r) + 34.;
        let name = if !k.tag.is_empty() {
            k.tag.as_str()
        } else if !k.query.is_empty() {
            "搜索结果"
        } else if k.project != 0 && k.browse == 0 {
            project_name(data, k.project)
        } else {
            ["知识库首页", "收藏", "最近阅读", "待整理与复核", "已归档"]
                .get(k.browse)
                .copied()
                .unwrap_or("知识库")
        };
        let stacked = w < 423.;
        let reserved = if stacked { 40. } else { 275. };
        self.title(x, y, w - reserved, 21., name);
        self.tool(x + w - reserved + 22., y, Icon::Search, Act::Search);
        if stacked {
            y += 43.;
        }
        self.btn(
            row(x + w - 232., y, 100., 31.),
            "新建文章",
            false,
            Act::NewArticle,
        );
        self.smart_button(x + w, y);
        if !k.query.is_empty() || !k.tag.is_empty() {
            y += 47.;
            self.text(x, y, w - 87., &format!("{}   {}", k.query, k.tag), p.accent);
            self.link(row(x + w - 83., y, 83., 28.), "清除筛选", Act::Browse(0));
        }
        y += 37.;
        y = self.smart_status(x, y, w);
        let mut articles = if k.browse == 4 {
            data.articles
                .iter()
                .filter(|a| a.archived && (k.project == 0 || k.project == a.project))
                .collect::<Vec<_>>()
        } else {
            data.search_articles(&k.query, k.project, &k.tag)
        };
        match k.browse {
            1 => articles.retain(|a| a.pinned),
            2 => {
                articles.retain(|a| a.read > 0);
                articles.sort_by_key(|a| std::cmp::Reverse(a.read));
            }
            3 => articles.retain(|a| !a.verified || a.stale),
            _ => {}
        }
        if let Some(first) = pending.first() {
            let line = row(x, y + 20., w, 40.);
            self.fill(line, RADIUS_ROW, p.selected_unfocused);
            self.nav(
                line,
                Icon::Compare,
                "记忆审核",
                &pending.len().to_string(),
                false,
                Act::Candidate(first.id),
            );
            y += 60.;
        }
        self.small(
            x,
            y + 13.,
            w,
            &format!("共 {} 篇文章", articles.len()),
            p.text_muted,
        );
        self.rule(x, y + 33., w);
        y += 39.;
        if articles.is_empty() {
            self.tip(
                Rect::new(x, y, w, 240.),
                Icon::FileMarkdown,
                "当前范围还没有文章",
                "新建 Markdown 文章，或切换项目和筛选条件。",
            );
            y += 240.;
        }
        for a in articles {
            self.list_article(
                Rect::new(x - 6., y, w + 12., 65.),
                a,
                project_name(data, a.project),
                k.article == a.id,
            );
            y += 68.;
        }
        self.finish(1, y + 18.);
    }

    pub(super) fn article(&mut self, r: Rect, a: &Article) {
        let p = self.p;
        let x = r.x + 18.;
        let w = r.w - 36.;
        let cy = r.y + 25.;
        self.link(row(x, cy, 63., 29.), "知识库", Act::Page(Page::Library));
        if w > 465. {
            self.icon(x + 68., cy, Icon::ChevronRight, p.text_dim);
            self.text(
                x + 82.,
                cy,
                w - 331.,
                project_name(&self.a.knowledge.data, a.project),
                p.text_muted,
            );
        }
        self.tool(x + w - 16., cy, Icon::Expand, Act::Page(Page::Reader));
        self.btn(
            row(x + w - 118., cy, 79., 29.),
            "编辑",
            false,
            Act::EditArticle(a.id),
        );
        self.btn(
            row(x + w - 207., cy, 81., 29.),
            "源文件",
            false,
            Act::ArticleSource(a.id),
        );
        self.rule(x, cy + 26., w);
        let body = content(r, 54., 60.);
        let mut top = self.start(1, body) + 17.;
        if !a.body.trim_start().starts_with("# ") {
            self.title(x, top + 19., w, 24., &a.title);
            top += 56.;
        }
        let bottom = self
            .markdown(Rect::new(x, top, w, r.h), &a.body, 16., None)
            .0;
        self.finish(1, bottom + 32.);
        let cy = r.bottom() - 29.;
        self.rule(x, cy - 29., w);
        let slim = w < 425.;
        let bw = if slim { (w - 18.) / 4. } else { 85. };
        self.btn(
            row(x, cy, bw, 30.),
            if a.pinned { "取消收藏" } else { "收藏" },
            false,
            Act::Pin(a.id),
        );
        self.btn(
            if slim {
                row(x + bw + 6., cy, bw, 30.)
            } else {
                row(x + 94., cy, 109., 30.)
            },
            if slim { "导入" } else { "导入已保存版" },
            false,
            Act::ImportArticle(a.id),
        );
        let proposal = if slim {
            row(x + w - 2. * bw - 6., cy, bw, 30.)
        } else {
            row(x + w - 201., cy, 90., 30.)
        };
        if a.protected || a.no_ai || a.archived {
            self.unavailable(
                proposal,
                if a.archived {
                    "已归档"
                } else if a.no_ai {
                    "禁用 AI"
                } else {
                    "已保护"
                },
            );
        } else {
            self.btn(
                proposal,
                if slim { "提建议" } else { "提修改建议" },
                false,
                Act::Propose(a.id),
            );
        }
        let attach = if slim {
            row(x + w - bw, cy, bw, 30.)
        } else {
            row(x + w - 103., cy, 103., 30.)
        };
        if a.archived || a.no_ai || a.stale || !a.verified {
            self.unavailable(
                attach,
                if a.archived || a.no_ai {
                    "禁止引用"
                } else {
                    "待验证"
                },
            );
        } else {
            self.btn(
                attach,
                if slim { "引用" } else { "引用到会话" },
                true,
                Act::Attach(a.id),
            );
        }
    }

    pub(super) fn proposal_sources(&mut self, r: Rect, c: &winc_knowledge::Candidate) {
        let data = &self.a.knowledge.data;
        let x = r.x + 16.;
        let w = r.w - 32.;
        let mut y = self.start(2, r) + 26.;
        self.title(x, y, w, 14., "生效范围");
        self.property(
            row(x, y + 37., w, 27.),
            "项目",
            project_name(data, c.project),
            self.p.text,
        );
        self.property(
            row(x, y + 70., w, 27.),
            "分支",
            if c.branch.is_empty() {
                "项目通用"
            } else {
                &c.branch
            },
            self.p.text,
        );
        y += 99.;
        if !c.tags.is_empty() {
            self.property(
                row(x, y + 8., w, 28.),
                "建议专题",
                &c.tags.join("、"),
                self.p.text,
            );
            y += 36.;
        }
        if let Some(a) = data.article(c.article) {
            self.btn(
                row(x, y + 17., w, 31.),
                &format!("查看生效版   v{}", a.version),
                false,
                Act::Article(a.id),
            );
            y += 53.;
        }
        self.rule(x, y + 5., w);
        self.title(x, y + 35., w, 14., "相关记录");
        y += 56.;
        for (&id, &version) in &c.article_versions {
            if let Some(a) = data.article(id) {
                self.nav(
                    row(x, y + 17., w, 32.),
                    Icon::FileMarkdown,
                    &a.title,
                    &format!("v{version}"),
                    false,
                    Act::Article(id),
                );
                y += 37.;
            }
        }
        for &id in &c.sources {
            if let Some(a) = data.activity(id) {
                self.evidence(Rect::new(x, y, w, 57.), a);
                y += 61.;
            }
        }
        self.finish(2, y + 18.);
    }

    pub(super) fn list_article(&mut self, r: Rect, a: &Article, project: &str, current: bool) {
        if !self.visible(r) {
            return;
        }
        let over = self.hit(r, Act::Article(a.id));
        let p = self.p;
        if over || current {
            self.fill(r, RADIUS_TAB, if current { p.selected } else { p.hover });
        }
        let cy = center(r).1;
        let x = r.x + 42.;
        let w = r.w - 52.;
        let (label, color) = status(a, p);
        self.icon(
            r.x + 21.,
            cy - 11.,
            if a.pinned {
                Icon::Star
            } else {
                Icon::FileMarkdown
            },
            if a.pinned { p.warning } else { p.accent },
        );
        self.title(x, cy - 11., w - 76., 15., &a.title);
        self.small(r.right() - 63., cy - 11., 60., label, color);
        let id = format!("#{}", a.id);
        let mut tags = vec![id.as_str(), project];
        if !a.branch.is_empty() {
            tags.push(&a.branch);
        }
        tags.extend(a.tags.iter().map(String::as_str));
        if a.no_ai {
            tags.push("禁止 AI 引用");
        }
        self.small(x, cy + 13., w, &tags.join("  ·  "), p.text_muted);
    }

    pub(super) fn info(&mut self, r: Rect, a: &Article, data: &State) {
        let p = self.p;
        let x = r.x + 17.;
        let w = r.w - 34.;
        let mut y = self.start(2, r) + 26.;
        let (label, color) = status(a, p);
        self.icon(
            x + 8.,
            y,
            if a.verified {
                Icon::ShieldCheck
            } else {
                Icon::Clock
            },
            color,
        );
        self.text(
            x + 26.,
            y,
            w - 26.,
            &format!("#{}   ·   {label}   ·   v{}", a.id, a.version),
            color,
        );
        y += 40.;
        for (name, value) in [
            ("项目", project_name(data, a.project)),
            (
                "分支",
                if a.branch.is_empty() {
                    "项目通用"
                } else {
                    &a.branch
                },
            ),
            (
                "模块",
                if a.module.is_empty() {
                    "全部模块"
                } else {
                    &a.module
                },
            ),
            ("专题", &a.tags.join("、")),
        ] {
            if value.is_empty() {
                continue;
            }
            self.property(row(x, y, w, 28.), name, value, p.text);
            y += 33.;
        }
        self.rule(x, y - 8., w);
        y += 21.;
        self.title(x, y, w, 14., "内容权限");
        for (name, active, action) in [
            ("保护正文", a.protected, Act::Protect(a.id)),
            ("禁止 AI 引用", a.no_ai, Act::NoAi(a.id)),
        ] {
            y += 37.;
            self.toggle(row(x, y, w, 31.), name, active, action);
        }
        y += 32.;
        self.rule(x, y, w);
        y += 30.;
        self.title(x, y, w, 14., "来源与引用");
        y += 18.;
        let mut has_sources = false;
        for record in a.sources.iter().filter_map(|&id| data.activity(id)) {
            self.evidence(Rect::new(x, y, w, 58.), record);
            y += 60.;
            has_sources = true;
        }
        for linked in data.backlinks(a.id) {
            self.nav(
                row(x, y + 19., w, 34.),
                Icon::Link,
                &linked.title,
                "反向",
                false,
                Act::Article(linked.id),
            );
            y += 38.;
            has_sources = true;
        }
        for linked in a.references.iter().filter_map(|&id| data.article(id)) {
            self.nav(
                row(x, y + 19., w, 34.),
                Icon::FileMarkdown,
                &linked.title,
                "引用",
                false,
                Act::Article(linked.id),
            );
            y += 38.;
            has_sources = true;
        }
        if !has_sources {
            self.small(x, y + 17., w, "暂无来源或反向链接", p.text_muted);
            y += 36.;
        }
        self.rule(x, y + 10., w);
        y += 44.;
        if let Some(previous) = data.history.iter().rev().find(|v| v.id == a.id) {
            self.btn(
                row(x, y, w, 30.),
                &format!("回滚至 v{}", previous.version),
                false,
                Act::Rollback(a.id),
            );
            y += 41.;
        }
        self.btn(
            row(x, y, w, 30.),
            if a.archived {
                "恢复文章"
            } else {
                "归档文章"
            },
            false,
            Act::Archive(a.id),
        );
        y += 42.;
        self.btn(
            row(x, y, w, 30.),
            if a.verified && !a.stale {
                "撤销验证"
            } else {
                "标记已验证"
            },
            false,
            Act::Verify(a.id),
        );
        y += 42.;
        self.btn(
            row(x, y, w / 2. - 4., 30.),
            "拆分文章",
            false,
            Act::SplitArticle(a.id),
        );
        self.btn(
            row(x + w / 2. + 4., y, w / 2. - 4., 30.),
            "合并文章",
            false,
            Act::MergeArticle(a.id),
        );
        y += 42.;
        self.btn(
            row(x, y, w, 30.),
            "预览对外摘要",
            false,
            Act::ExportArticle(a.id),
        );
        self.finish(2, y + 34.);
    }

    pub(super) fn compare_proposal(
        &mut self,
        r: Rect,
        candidate: &winc_knowledge::Candidate,
        data: &State,
    ) {
        let p = self.p;
        let x = r.x + 20.;
        let w = r.w - 40.;
        let old = data.article(candidate.article);
        let mut y = self.start(1, Rect::new(r.x, r.y, r.w, (r.h - 68.).max(0.))) + 34.;
        self.title(x, y, w, 22., "记忆审核");
        y += 37.;
        self.rule(x, y, w);
        self.title(x, y + 33., w, 17., &candidate.title);
        y = self.paragraph(x, y + 57., w, &candidate.reason, p.text_muted) + 14.;
        if candidate.key.starts_with("smart/") {
            let mut detail = format!(
                "AI 建议 · {} 条依据 · {} 篇引用",
                candidate.sources.len(),
                candidate.article_versions.len()
            );
            if !candidate.tags.is_empty() {
                detail.push_str(&format!(" · {}", candidate.tags.join("、")));
            }
            y = self.paragraph(x, y, w, &detail, p.accent) + 14.;
            if candidate
                .article_versions
                .iter()
                .any(|(&id, &v)| data.article(id).is_none_or(|a| a.version != v))
            {
                y = self.paragraph(x, y, w, "引用版本已变化，请重新对照文章和依据。", p.warning)
                    + 12.;
            }
        }
        if let Some(current) = old {
            if current.version != candidate.base_version {
                y = self.paragraph(x, y, w, "原文已更新，请核对差异后修改建议。", p.warning) + 10.;
            }
            if current.protected || current.no_ai || current.archived {
                y = self.paragraph(
                    x,
                    y,
                    w,
                    "当前文章已受保护或移出整理范围，无法发布候选。",
                    p.warning,
                ) + 10.;
            }
        }
        y = self.compare(x, y, w, old.map_or("", |v| &v.body), &candidate.body);
        y = self.paragraph(
            x,
            y + 8.,
            w,
            "请确认内容可由关联工作区共享，且不包含客户资料或本地调试参数。",
            p.text_muted,
        );
        self.finish(1, y + 20.);
        let cy = r.bottom() - 34.;
        self.rule(x, cy - 32., w);
        let gap = 6.;
        let bw = ((w - 3. * gap) / 4.).min(112.);
        self.btn(
            row(x, cy, bw, 30.),
            "拒绝",
            false,
            Act::Decide(candidate.id, Decision::Rejected),
        );
        self.btn(
            row(x + bw + gap, cy, bw, 30.),
            "延期",
            false,
            Act::Decide(candidate.id, Decision::Deferred),
        );
        self.btn(
            row(x + w - bw * 2. - gap, cy, bw, 30.),
            "修改建议",
            false,
            Act::EditCandidate(candidate.id),
        );
        let publish = row(x + w - bw, cy, bw, 30.);
        if old.is_some_and(|a| {
            a.protected || a.no_ai || a.archived || a.version != candidate.base_version
        }) {
            self.unavailable(publish, "暂缓发布");
        } else {
            self.btn(
                publish,
                "接受发布",
                true,
                Act::Decide(candidate.id, Decision::Accepted),
            );
        }
    }
}
