use super::*;
use crate::app::knowledge::{AssistState, SmartAction as Smart};

const JOB_NAMES: [&str; 4] = [
    "会话空闲后生成摘要",
    "每日回顾",
    "每周五整理记忆",
    "每月末汇总进展",
];

impl Ui<'_, '_> {
    pub(super) fn preferences(&mut self, r: Rect, data: &State) {
        let p = self.p;
        let x = r.x + 20.;
        let w = r.w - 40.;
        let smart = self.a.knowledge.smart.settings_open;
        self.segments(
            row(x, r.y + 26., w.min(322.), 32.),
            [
                ("常规整理", Act::Smart(Smart::General)),
                ("智能整理", Act::Smart(Smart::Settings)),
            ],
            usize::from(smart),
        );
        let r = content(r, 48., 0.);
        if smart {
            self.smart_settings(r);
            return;
        }
        let settings = &data.settings;
        let mut y = self.start(1, r) + 34.;
        self.title(x, y, w, 22., "自动整理");
        y = self.paragraph(
            x,
            y + 26.,
            w,
            "按本机时间运行，关闭 Winc 期间错过的任务将在下次启动后补处理。",
            p.text_muted,
        ) + 22.;
        for (i, title) in JOB_NAMES.into_iter().enumerate() {
            self.fill(Rect::new(x, y, w, 112.), RADIUS_TAB, p.group_bg);
            self.toggle(
                row(x + 13., y + 22., w - 26., 32.),
                title,
                settings.enabled[i],
                Act::ToggleJob(i),
            );
            let t = settings.times[i];
            let time = if i == 0 {
                format!("空闲 {t} 分钟")
            } else {
                format!("{:02}:{:02}", t / 60, t % 60)
            };
            self.text(x + 14., y + 57., w - 190., &time, p.accent);
            self.btn(
                row(x + w - 174., y + 57., 76., 28.),
                "改时间",
                false,
                Act::JobTime(i),
            );
            self.btn(
                row(x + w - 90., y + 57., 77., 28.),
                "立即执行",
                false,
                Act::Run(i),
            );
            let result = &settings.results[i];
            self.small(
                x + 14.,
                y + 90.,
                w - 28.,
                if result.is_empty() {
                    "尚未运行"
                } else {
                    result
                },
                p.text_muted,
            );
            y += 122.;
        }
        y += 12.;
        self.toggle(
            row(x, y, w, 32.),
            "在状态栏提示今日回顾",
            settings.reminder,
            Act::Reminder,
        );
        self.rule(x, y + 32., w);
        self.title(x, y + 65., w, 16., "备份和恢复");
        y = self.paragraph(
            x,
            y + 89.,
            w,
            "日志、文章、依据与版本保存在当前环境。请妥善保管包含原始记录的备份。",
            p.text_muted,
        ) + 23.;
        self.btn(row(x, y, 107., 30.), "创建备份", false, Act::Backup);
        self.btn(row(x + 118., y, 107., 30.), "恢复备份", false, Act::Restore);
        self.rule(x, y + 36., w);
        self.title(x, y + 69., w, 16., "授权协作");
        y = self.paragraph(
            x,
            y + 93.,
            w,
            "默认关闭，每次需在本机人工授权。协作页只显示四项整理任务的状态，不跨网传输。请先确认屏幕可见范围与自动操作权限。",
            p.text_muted,
        ) + 23.;
        self.btn(row(x, y, 140., 30.), "进入授权协作", false, Act::Assist);
        self.finish(1, y + 36.);
    }

    fn smart_settings(&mut self, r: Rect) {
        let k = &self.a.knowledge;
        let c = &k.smart.config;
        let p = self.p;
        let x = r.x + 20.;
        let w = r.w - 40.;
        let right = x + w;
        let mut y = self.start(1, r) + 29.;
        self.title(x, y, w - 130., 21., "智能整理");
        self.smart_button(right, y);
        y = self.smart_status(x, y + 29., w);
        y = self.paragraph(
            x, y, w,
            if c.enabled {
                "已授权发送。更换模型、来源或项目会暂停发送和定时整理，请重新核对范围。"
            } else {
                "尚未授权发送。先配置模型、选择来源和项目，再核对发送范围。整理建议经记忆审核确认后生效。"
            },
            p.text_muted,
        ) + 30.;
        self.title(x, y, w - 105., 16., "1　模型与提示词");
        self.btn(
            row(right - 96., y, 96., 29.),
            "配置模型",
            false,
            Act::Smart(Smart::Model),
        );
        y += 36.;
        self.property(
            row(x, y, w, 28.),
            "模型名称",
            if c.model.is_empty() {
                "未配置"
            } else {
                &c.model
            },
            p.text,
        );
        y += 34.;
        self.property(
            row(x, y, w - 105., 28.),
            "提示词",
            if c.prompt.is_empty() {
                "内置"
            } else {
                "自定义"
            },
            p.text,
        );
        self.btn(
            row(right - 96., y, 96., 29.),
            "编辑提示词",
            false,
            Act::Smart(Smart::Prompt),
        );

        self.rule(x, y + 31., w);
        y += 63.;
        self.title(x, y, w, 16., "2　允许读取的来源");
        y += 38.;
        self.toggle(
            row(x, y, w, 32.),
            "Winc 工作日志",
            c.native,
            Act::Smart(Smart::Native),
        );
        self.small(x, y + 23., w, "含本地会话和本人提交", p.text_muted);
        y += 48.;
        for (i, name) in Smart::SOURCES.into_iter().enumerate() {
            let path = &c.source_paths[i];
            let explicit = i == 4 && path.is_empty();
            let desc = if explicit {
                "请指定导出的 conversations.json"
            } else if path.is_empty() {
                "自动发现本机路径"
            } else {
                path
            };
            self.fill(Rect::new(x, y, w, 66.), RADIUS_TAB, p.group_bg);
            self.toggle(
                row(x + 12., y + 21., w - 111., 32.),
                name,
                c.sources[i],
                Act::Smart(Smart::Source(i)),
            );
            self.btn(
                row(right - 90., y + 21., 78., 28.),
                "设路径",
                false,
                Act::Smart(Smart::Path(i)),
            );
            self.small(
                x + 12.,
                y + 48.,
                w - 24.,
                desc,
                if explicit && c.sources[i] {
                    p.warning
                } else {
                    p.text_muted
                },
            );
            y += 74.;
        }

        y += 24.;
        self.title(x, y, w - 103., 16., "3　授权项目");
        self.link(
            row(right - 92., y, 92., 29.),
            "项目关联",
            Act::Page(Page::Projects),
        );
        y = self.paragraph(
            x,
            y + 19.,
            w,
            "可选择多个项目。仅处理所选项目范围内的资料，未归类的工作日志会跳过。",
            p.text_muted,
        ) + 20.;
        if k.data.projects.is_empty() {
            self.btn(row(x, y, 108., 30.), "新建项目", false, Act::NewProject);
            y += 38.;
        }
        for project in k.data.projects.iter().filter(|p| p.id != 0) {
            self.toggle(
                row(x, y, w, 32.),
                &project.name,
                c.projects.contains(&project.id),
                Act::Smart(Smart::ProjectAccess(project.id)),
            );
            y += 36.;
        }
        y += 6.;
        self.text(x, y, w, "无工作区路径的资料", p.text);
        y += 33.;
        let select = row(x, y, w, 32.);
        let over = self.hit(select, Act::Smart(Smart::Unbound));
        self.fill(select, RADIUS_ROW, if over { p.hover } else { p.group_bg });
        let name = if c.unbound_project == 0 {
            "跳过，不发送"
        } else {
            project_name(&k.data, c.unbound_project)
        };
        self.text(x + 12., y, w - 42., name, p.text);
        icons::chevron(
            self.f,
            (right - 17., y),
            8.,
            icons::Direction::Down,
            p.text,
            self.clip,
        );
        y = self.paragraph(
            x,
            y + 25.,
            w,
            "ChatGPT 导出必须指定项目。仅当所有无路径资料都属于同一个已选项目时，才指定归属。",
            if c.sources[4] && c.unbound_project == 0 {
                p.warning
            } else {
                p.text_muted
            },
        ) + 18.;

        self.rule(x, y, w);
        y += 32.;
        self.title(x, y, w, 16., "4　发送授权与计划");
        y = self.paragraph(
            x, y + 22., w,
            "模型接口会收到所选工作记录、会话内容和同项目内符合条件的知识文章。请确认具备处理权限。关闭授权会同时关闭定时整理。",
            p.text_muted,
        ) + 24.;
        self.btn(
            row(x, y, 114., 31.),
            if c.enabled {
                "关闭授权"
            } else {
                "核对并授权"
            },
            !c.enabled,
            Act::Smart(Smart::Authorize),
        );
        self.text(
            x + 128.,
            y,
            w - 128.,
            if c.enabled {
                "已允许发送"
            } else {
                "尚未授权"
            },
            if c.enabled { p.git_added } else { p.text_muted },
        );
        y += 47.;
        self.toggle(
            row(x, y, w, 32.),
            "定时增量整理",
            c.scheduled,
            Act::Smart(Smart::Schedule),
        );
        y += 37.;
        use winc_knowledge::SmartCadence;
        self.segments(
            row(x, y, w.min(300.), 32.),
            [
                SmartCadence::Daily,
                SmartCadence::Friday,
                SmartCadence::MonthEnd,
            ]
            .map(|v| (v.label(), Act::Smart(Smart::Cadence(v)))),
            c.cadence as usize,
        );
        y += 40.;
        let time = format!("{:02}:{:02}", c.minute / 60, c.minute % 60);
        self.property(row(x, y, w - 94., 29.), "本机时间", &time, p.text);
        self.btn(
            row(right - 86., y, 86., 29.),
            "改时间",
            false,
            Act::Smart(Smart::Clock),
        );
        self.rule(x, y + 32., w);
        y += 66.;
        self.btn(
            row(x, y, 98., 31.),
            "整理历史",
            false,
            Act::Smart(Smart::History),
        );
        self.smart_button(right, y);
        self.finish(1, y + 36.);
    }

    /// This surface may be visible to a collaborator. Never render user-supplied
    /// strings, job results, notifications, paths or error details here.
    pub(super) fn assist(&mut self) {
        let p = self.p;
        let screen = self.a.layout.window;
        self.fill(
            screen,
            0.,
            Color::hex(if p.dark { 0x000000 } else { 0xFFFFFF }),
        );
        self.fill(screen, 0., p.editor_bg);
        let Some(assist) = &self.a.knowledge.assist else {
            return;
        };
        let enabled = self.a.knowledge.data.settings.enabled;
        let (state, tint) = match assist.state {
            AssistState::Ready => ("等待开始", p.accent),
            AssistState::Running => ("正在整理", p.accent),
            AssistState::Done => ("整理完成", p.git_added),
            AssistState::Stopped => ("已停止", p.warning),
            AssistState::Failed => ("整理失败", p.error),
        };
        let compact = screen.h < 465.;
        let narrow = screen.w < 510.;
        let width = (screen.w - if narrow { 24. } else { 72. }).clamp(1., 620.);
        let height = (screen.h - if compact { 12. } else { 60. }).clamp(1., 485.);
        let left = (screen.w - width) * 0.5;
        let right = left + width;
        let top = (screen.h - height) * 0.5;
        let bottom = top + height;
        let title_y = top + if compact { 16. } else { 27. };
        self.icon(left + 11., title_y, Icon::ShieldCheck, p.accent);
        self.title(
            left + 31.,
            title_y,
            width - 152.,
            if compact { 17. } else { 22. },
            "授权协作",
        );
        let badge = row(right - 104., title_y, 104., 25.);
        self.fill(badge, 12., tint.alpha(0.12));
        self.centered(badge, state, tint);

        let col = (width * 0.25).min(130.);
        let first = width - 2. * col;
        let top = top + if compact { 36. } else { 66. };
        let foot = bottom - if compact { 19. } else { 26. };
        let warning = foot - if compact { 33. } else { 48. };
        let note = warning - if compact { 21. } else { 26. };
        let table_bottom = note - if compact { 14. } else { 27. };
        let table_top = top + if compact { 24. } else { 36. };
        let header = (top + table_top) / 2.;
        self.small(left + 10., header, first - 14., "本地任务", p.text_muted);
        self.centered(
            row(right - col * 2., header, col, 22.),
            "运行状态",
            p.text_muted,
        );
        self.centered(row(right - col, header, col, 22.), "执行权限", p.text_muted);
        let line = ((table_bottom - table_top) / 4.).max(0.);
        self.rule(left, table_top, width);
        for (index, label) in JOB_NAMES.into_iter().enumerate() {
            let y = table_top + (index as f32 + 0.5) * line;
            self.text(left + 10., y, first - 14., label, p.text);
            let ran = assist.previous[index];
            self.centered(
                row(right - 2. * col, y, col, 23.),
                if ran { "已运行" } else { "未运行" },
                if ran { p.text } else { p.text_muted },
            );
            self.centered(
                row(right - col, y, col, 23.),
                if enabled[index] {
                    "允许"
                } else {
                    "不允许"
                },
                if enabled[index] {
                    p.git_added
                } else {
                    p.text_muted
                },
            );
            self.rule(left, y + line / 2., width);
        }
        self.small(
            left,
            note,
            width,
            "仅执行已到期的本地任务。完成后立即停止自动操作。",
            p.text_muted,
        );
        self.small(
            left,
            warning,
            width,
            "返回设置会显示私有资料，请先结束屏幕共享。",
            p.warning,
        );
        let button = (width / 2. - 5.).clamp(1., 116.);
        self.btn(
            row(right - 2. * button - 10., foot, button, 32.),
            "返回设置",
            false,
            Act::AssistExit,
        );
        let run = row(right - button, foot, button, 32.);
        if matches!(assist.state, AssistState::Ready) {
            self.btn(run, "开始整理", true, Act::AssistRun);
        } else {
            self.unavailable(run, "开始整理");
        }
    }
}
