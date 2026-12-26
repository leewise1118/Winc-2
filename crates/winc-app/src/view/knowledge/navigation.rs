use super::*;
use crate::app::knowledge::SmartAction as Smart;
use std::collections::BTreeSet;

impl Ui<'_, '_> {
    pub(super) fn navigation(
        &mut self,
        r: Rect,
        page: Page,
        candidate: Id,
        pending: &[&Candidate],
    ) {
        let k = &self.a.knowledge;
        let data = &k.data;
        let p = self.p;
        let x = r.x + 9.;
        let w = r.w - 18.;
        let cy = r.y + 21.;
        let library = matches!(page, Page::Library | Page::Article | Page::Audit);
        let journal = matches!(page, Page::Log | Page::Review | Page::Draft);
        if self.a.layout.controls_left.w <= 0. {
            self.icon(
                x + 14.,
                cy,
                if library {
                    Icon::FileMarkdown
                } else if journal {
                    Icon::Calendar
                } else {
                    Icon::Folders
                },
                p.accent,
            );
            self.title(
                x + 34.,
                cy,
                w - 78.,
                14.,
                if library {
                    "知识库"
                } else if journal {
                    "工作日志"
                } else {
                    "工作区"
                },
            );
        }
        self.tool(x + w - 15., cy, Icon::Sidebar, Act::Navigation);
        self.tabs(
            row(x, cy + 37., w, 28.),
            if library {
                1
            } else if journal {
                2
            } else {
                0
            },
        );
        self.rule(x, cy + 61., w);
        let mut y = self.start(0, content(r, 87., 52.)) + 6.;
        if journal {
            y = self.calendar(Rect::new(x + 3., y, w - 6., 0.), &k.day, data, Act::Day);
            self.rule(x, y, w);
            y += 26.;
            let rows = k.activities();
            let pending = rows.iter().filter(|a| !a.reviewed).count();
            let no_task = rows.iter().filter(|a| a.task.is_empty()).count();
            let confirmed = rows.iter().filter(|a| a.confirmed).count();
            for (i, (label, icon, count)) in [
                ("全部工作", Icon::List, rows.len()),
                ("待回顾", Icon::Clock, pending),
                ("未关联 JIRA", Icon::Unlink, no_task),
                ("已确认", Icon::Check, confirmed),
            ]
            .into_iter()
            .enumerate()
            {
                self.nav(
                    row(x, y, w, 30.),
                    icon,
                    label,
                    &count.to_string(),
                    k.filter == i && page == Page::Log,
                    Act::Filter(i),
                );
                y += 32.;
            }
            y += 8.;
            self.rule(x, y - 10., w);
            self.title(x + 9., y + 10., w - 18., 13., "工作属性");
            self.segments(
                row(x, y + 41., w, 28.),
                [
                    ("全部", Act::Kind(None)),
                    ("公司", Act::Kind(Some(WorkKind::Company))),
                    ("个人", Act::Kind(Some(WorkKind::Personal))),
                    ("待定", Act::Kind(Some(WorkKind::Unknown))),
                ],
                match k.kind {
                    None => 0,
                    Some(WorkKind::Company) => 1,
                    Some(WorkKind::Personal) => 2,
                    Some(WorkKind::Unknown) => 3,
                },
            );
            self.segments(
                row(x, y + 76., w, 28.),
                [
                    ("所有", Act::Origin(None)),
                    ("会话", Act::Origin(Some(Source::Session))),
                    ("手记", Act::Origin(Some(Source::Note))),
                    ("Git", Act::Origin(Some(Source::Git))),
                ],
                match k.origin {
                    None => 0,
                    Some(Source::Session) => 1,
                    Some(Source::Note) => 2,
                    Some(Source::Git) => 3,
                },
            );
            y += 111.;
        } else if library {
            let search = row(x, y + 17., w, 32.);
            let hover = self.hit(search, Act::Search);
            self.fill(
                search,
                RADIUS_ROW,
                if hover { p.selected_unfocused } else { p.hover },
            );
            self.icon(x + 16., y + 17., Icon::Search, p.text_muted);
            self.text(
                x + 33.,
                y + 17.,
                w - 39.,
                if k.query.is_empty() {
                    "搜索文章、正文或任务号"
                } else {
                    &k.query
                },
                p.text_muted,
            );
            y += 59.;
            for (i, (label, icon)) in [
                ("知识库首页", Icon::Home),
                ("收藏", Icon::Star),
                ("最近阅读", Icon::History),
                ("待整理与复核", Icon::Inbox),
                ("归档", Icon::Archive),
            ]
            .into_iter()
            .enumerate()
            {
                self.nav(
                    row(x, y, w, 31.),
                    icon,
                    label,
                    "",
                    page == Page::Library && k.browse == i && k.tag.is_empty(),
                    Act::Browse(i),
                );
                y += 34.;
            }
            self.nav(
                row(x, y, w, 32.),
                Icon::Compare,
                "记忆审核",
                &pending.len().to_string(),
                page == Page::Audit,
                Act::Page(Page::Audit),
            );
            y += 35.;
            if page == Page::Audit {
                for item in pending {
                    self.nav(
                        row(x + 14., y, w - 14., 30.),
                        Icon::FileDiff,
                        &item.title,
                        if item.decision == Decision::Deferred {
                            "延期"
                        } else {
                            ""
                        },
                        item.id == candidate,
                        Act::Candidate(item.id),
                    );
                    y += 33.;
                }
            }
            self.nav(
                row(x, y, w, 32.),
                Icon::Clock,
                "整理历史",
                if k.smart.running { "进行中" } else { "" },
                page == Page::Library && k.browse == 5,
                Act::Smart(Smart::History),
            );
            y += 47.;
        } else {
            for (label, icon, target) in [
                ("项目关联", Icon::Folders, Page::Projects),
                ("自动整理", Icon::Gear, Page::Settings),
            ] {
                self.nav(
                    row(x, y + 17., w, 32.),
                    icon,
                    label,
                    "",
                    page == target,
                    Act::Page(target),
                );
                y += 36.;
            }
            y += 25.;
        }
        self.rule(x, y - 7., w);
        self.title(x + 9., y + 16., w - 52., 13., "项目");
        self.tool(x + w - 15., y + 16., Icon::Plus, Act::NewProject);
        y += 49.;
        self.nav(
            row(x, y, w, 30.),
            Icon::Folders,
            "所有项目",
            "",
            k.project == 0,
            Act::Project(0),
        );
        y += 32.;
        for project in &data.projects {
            let active = project.id == k.project;
            self.nav(
                row(x, y, w, 30.),
                if active {
                    Icon::FolderOpen
                } else {
                    Icon::Folder
                },
                &project.name,
                "",
                active,
                Act::Project(project.id),
            );
            y += 32.;
            if active && library {
                for article in data
                    .articles
                    .iter()
                    .filter(|a| !a.archived && a.project == project.id)
                    .take(8)
                {
                    self.nav(
                        row(x + 14., y, w - 14., 29.),
                        Icon::FileMarkdown,
                        &article.title,
                        "",
                        page == Page::Article && k.article == article.id,
                        Act::Article(article.id),
                    );
                    y += 31.;
                }
            }
        }
        if library {
            let topics = data
                .articles
                .iter()
                .filter(|a| !a.archived)
                .flat_map(|a| a.tags.iter())
                .collect::<BTreeSet<_>>();
            if !topics.is_empty() {
                self.rule(x, y + 4., w);
                self.title(x + 9., y + 26., w - 16., 13., "跨项目专题");
                y += 60.;
                for topic in topics {
                    self.nav(
                        row(x, y, w, 30.),
                        Icon::Tag,
                        topic,
                        "",
                        topic == &k.tag,
                        Act::Tag(if topic == &k.tag {
                            String::new()
                        } else {
                            topic.to_string()
                        }),
                    );
                    y += 32.;
                }
            }
        } else if journal {
            self.rule(x, y + 5., w);
            y += 31.;
            self.nav(
                row(x, y, w, 30.),
                Icon::Search,
                "查找任务或日志编号",
                "",
                false,
                Act::Locate,
            );
            y += 32.;
            if !k.task.is_empty() {
                self.nav(
                    row(x, y, w, 30.),
                    Icon::Close,
                    &k.task,
                    "清除",
                    true,
                    Act::Task(String::new()),
                );
                y += 32.;
            }
            let keys = k
                .activities()
                .into_iter()
                .map(|a| &a.task)
                .filter(|t| !t.is_empty())
                .collect::<BTreeSet<_>>();
            for task in keys {
                self.nav(
                    row(x, y, w, 30.),
                    Icon::Link,
                    task,
                    "",
                    task == &k.task,
                    Act::Task(task.to_string()),
                );
                y += 32.;
            }
            self.nav(
                row(x, y, w, 30.),
                Icon::FileText,
                "按合约汇报",
                "",
                false,
                Act::Report,
            );
            y += 34.;
        }
        self.finish(0, y + 10.);
        self.side_footer(r);
    }
}
