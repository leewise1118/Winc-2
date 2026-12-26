use super::*;
use crate::app::knowledge::AssistState;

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
