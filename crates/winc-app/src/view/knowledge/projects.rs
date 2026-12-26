use super::*;
use crate::app::knowledge::SmartAction as Smart;

impl Ui<'_, '_> {
    pub(super) fn overview(&mut self, r: Rect, page: Page) {
        let k = &self.a.knowledge;
        let data = &k.data;
        let p = self.p;
        let x = r.x + 15.;
        let w = r.w - 30.;
        let mut y = self.start(2, r) + 25.;
        if page == Page::Settings && k.smart.settings_open || page == Page::Library && k.browse == 5
        {
            let c = &k.smart.config;
            self.title(x, y, w, 15., "智能整理");
            y += 36.;
            self.property(
                row(x, y, w, 28.),
                "发送授权",
                if c.enabled { "已授权" } else { "未授权" },
                if c.enabled { p.git_added } else { p.text_muted },
            );
            y += 33.;
            let sources = c.sources.iter().filter(|&&on| on).count() + usize::from(c.native);
            self.property(
                row(x, y, w, 28.),
                "已选范围",
                &format!("{} 个项目 · {sources} 个来源", c.projects.len()),
                p.text,
            );
            y += 33.;
            let schedule = if c.scheduled {
                format!(
                    "{} {:02}:{:02}",
                    c.cadence.label(),
                    c.minute / 60,
                    c.minute % 60
                )
            } else {
                "已关闭".to_owned()
            };
            self.property(row(x, y, w, 28.), "定时整理", &schedule, p.text);
            y = self.paragraph(
                x,
                y + 32.,
                w,
                "默认增量整理。可用按钮旁的菜单改为当前项目、选中会话或全部已授权内容。",
                p.text_muted,
            ) + 27.;
            if k.smart.running {
                if !k.smart.progress.is_empty() {
                    y = self.paragraph(x, y, w, &k.smart.progress, p.accent) + 24.;
                }
                self.btn(
                    row(x, y, w, 31.),
                    "停止整理",
                    false,
                    Act::Smart(Smart::Stop),
                );
                y += 42.;
            }
            let (name, target) = if page == Page::Settings {
                ("整理历史", Smart::History)
            } else {
                ("智能整理设置", Smart::Settings)
            };
            self.btn(row(x, y, w, 31.), name, false, Act::Smart(target));
            y += 42.;
            self.btn(
                row(x, y, w, 31.),
                "记忆审核",
                false,
                Act::Smart(Smart::Audit),
            );
            self.finish(2, y + 34.);
            return;
        }
        if page == Page::Settings {
            self.title(x, y, w, 15., "扫描本地历史");
            y = self.paragraph(
                x,
                y + 26.,
                w,
                "扫描本地会话与提交。旧会话可能只有最后活动日期，请核实原文和投入时间。",
                p.text_muted,
            ) + 23.;
            self.btn(row(x, y, w, 31.), "增量扫描", true, Act::Import(false));
            self.btn(
                row(x, y + 42., w, 31.),
                "扫描全部历史",
                false,
                Act::Import(true),
            );
            y += 80.;
            self.rule(x, y, w);
            y = self.paragraph(
                x,
                y + 20.,
                w,
                "本地扫描只更新本机记录和索引。智能整理的模型和发送权限可在智能整理设置中管理。",
                p.text_muted,
            ) + 28.;
            self.btn(row(x, y, w, 31.), "按合约生成汇报", false, Act::Report);
            self.finish(2, y + 34.);
            return;
        }
        if page == Page::Projects && data.projects.is_empty() {
            self.title(x, y, w, 15., "工作属性怎么选");
            y += 36.;
            for (heading, body) in [
                (
                    "公司研发",
                    "用于归集公司项目工作。时长经确认后才会计入工时草稿。",
                ),
                (
                    "个人研发",
                    "保留在自己的工作日志中，排除在公司工时和汇报之外。",
                ),
                ("待确认", "尚未确定归属时暂存，之后可以逐条修改。"),
            ] {
                self.text(x, y, w, heading, p.accent);
                y = self.paragraph(x, y + 20., w, body, p.text_muted) + 27.;
            }
            self.rule(x, y, w);
            y = self.paragraph(
                x,
                y + 20.,
                w,
                "项目可以稍后再建，未归类的手记也会保存在本机。",
                p.text_muted,
            ) + 27.;
            self.btn(row(x, y, w, 31.), "先写一条手记", false, Act::Quick);
            self.finish(2, y + 35.);
            return;
        }
        let active = if k.project != 0 {
            k.project
        } else {
            self.a.editor.root().map_or(0, |s| data.project_for(s))
        };
        self.title(x, y, w, 16., project_name(data, active));
        y += 33.;
        if let Some(proj) = data.project(active) {
            self.property(row(x, y, w, 28.), "工作属性", kind_name(proj.kind), p.text);
            y += 37.;
            let roots = data.bindings.iter().filter(|(_, v)| **v == active);
            self.title(x, y, w, 14., "关联工作区");
            y += 34.;
            for (root, _) in roots {
                self.icon(x + 10., y, Icon::Worktree, p.folder);
                self.small(x + 26., y, w - 26., &root.display().to_string(), p.text);
                y += 31.;
            }
            self.rule(x, y, w);
            y += 19.;
        } else if let Some(root) = self.a.editor.root() {
            for p in k.recommendations.iter().filter_map(|&id| data.project(id)) {
                self.text(x, y, w, "推荐关联", self.p.text_muted);
                self.btn(
                    row(x, y + 33., w, 30.),
                    &p.name,
                    false,
                    Act::Bind(root.to_owned(), p.id),
                );
                y += 72.;
            }
        }
        y = self.paragraph(
            x,
            y,
            w,
            "仅已确认关联的工作区可以引用对应项目知识。分支或模块不匹配时不会引用受限规则。",
            p.text_muted,
        ) + 26.;
        self.btn(
            row(x, y, w, 31.),
            "管理项目关联",
            false,
            Act::Page(Page::Projects),
        );
        self.btn(row(x, y + 41., w, 31.), "按合约汇报", false, Act::Report);
        self.finish(2, y + 78.);
    }

    pub(super) fn projects(&mut self, r: Rect, data: &State, active: Id) {
        let p = self.p;
        let x = r.x + 21.;
        let w = r.w - 42.;
        let root = self.a.editor.root();
        let bound = root.map_or(0, |root| data.project_for(root));
        let mut y = self.start(1, r) + 34.;
        self.title(x, y, w - 110., 22., "项目关联");
        if !data.projects.is_empty() {
            self.btn(
                row(x + w - 100., y, 100., 30.),
                "新建项目",
                true,
                Act::NewProject,
            );
        }
        y = self.paragraph(
            x,
            y + 31.,
            w,
            "同一项目的工作区共享已审核的知识。会话、构建目录和调试参数保留在各自的工作区。",
            p.text_muted,
        ) + 24.;
        if let Some(path) = root {
            self.fill(Rect::new(x, y, w, 92.), RADIUS_TAB, p.selected_unfocused);
            self.icon(x + 22., y + 25., Icon::FolderOpen, p.accent);
            self.title(x + 44., y + 25., w - 54., 14., &path.display().to_string());
            self.text(
                x + 18.,
                y + 62.,
                w - 135.,
                &format!("当前归属    {}", project_name(data, bound)),
                p.text,
            );
            if bound != 0 {
                self.btn(
                    row(x + w - 106., y + 62., 90., 28.),
                    "预览解绑",
                    false,
                    Act::Bind(path.to_owned(), 0),
                );
            }
            y += 119.;
        } else {
            y = self.paragraph(
                x,
                y,
                w,
                "当前未打开目录。打开工作区后可在这里关联已有项目。",
                p.warning,
            ) + 22.;
        }
        if data.projects.is_empty() {
            self.title(x, y + 21., w, 16., "创建第一个项目");
            y = self.paragraph(
                x,
                y + 46.,
                w,
                "给项目取一个名称并选择工作属性，再将相关工作区关联到它。多个副本只需创建一个项目。没有 Git 仓库也可以手工关联。",
                p.text_muted,
            ) + 34.;
            self.btn(row(x, y, 116., 32.), "新建项目", true, Act::NewProject);
            self.link(
                row(x + 125., y, 106., 32.),
                "先看工作日志",
                Act::Page(Page::Log),
            );
            y += 34.;
        }
        for item in &data.projects {
            let id = item.id;
            let selected = id == active || id == bound;
            let line = row(x, y + 18., w, 35.);
            if self.hit(line, Act::Project(id)) {
                self.fill(line, RADIUS_ROW, p.hover);
            }
            self.icon(
                x + 13.,
                y + 18.,
                if selected {
                    Icon::FolderOpen
                } else {
                    Icon::Folder
                },
                if selected { p.accent } else { p.text_muted },
            );
            self.title(x + 34., y + 18., w - 156., 17., &item.name);
            self.small(
                x + 34.,
                y + 46.,
                w - 150.,
                kind_name(item.kind),
                p.text_muted,
            );
            if let Some(path) = root
                && id != bound
            {
                self.btn(
                    row(x + w - 115., y + 28., 115., 30.),
                    "关联当前目录",
                    false,
                    Act::Bind(path.to_owned(), id),
                );
            } else {
                self.link(
                    row(x + w - 115., y + 28., 115., 30.),
                    "打开知识库",
                    Act::Project(id),
                );
            }
            y += 70.;
            for (path, _) in data.bindings.iter().filter(|(_, project)| **project == id) {
                let is_current = root == Some(path.as_path());
                self.fill(Rect::new(x, y, w, 62.), RADIUS_ROW, p.group_bg);
                self.icon(x + 18., y + 29., Icon::Worktree, p.text_muted);
                self.title(
                    x + 40.,
                    y + 19.,
                    w - 111.,
                    14.,
                    path.file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("工作区"),
                );
                self.small(
                    x + 40.,
                    y + 42.,
                    w - 111.,
                    &path.display().to_string(),
                    p.text_muted,
                );
                if is_current {
                    self.text(x + w - 60., y + 30., 56., "当前", p.git_added);
                } else {
                    self.link(
                        row(x + w - 65., y + 30., 56., 29.),
                        "解绑",
                        Act::Bind(path.clone(), 0),
                    );
                }
                y += 66.;
            }
            y += 18.;
            self.rule(x, y, w);
            y += 19.;
        }
        self.finish(1, y + 20.);
    }
}
