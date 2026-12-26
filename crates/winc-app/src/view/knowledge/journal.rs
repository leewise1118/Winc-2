use super::*;
use crate::app::knowledge::SmartAction as Smart;

impl Ui<'_, '_> {
    fn empty_timeline(&mut self, area: Rect, mut y: f32) -> f32 {
        let k = &self.a.knowledge;
        let first = k.data.activities.is_empty();
        let x = area.x + 16.;
        let w = area.w - 32.;
        let cx = x + w / 2.;
        let p = self.p;
        if area.h > 170. {
            y += ((area.h - 182.) / 2.).clamp(10., 115.);
            self.fill(
                row(cx - 23., y + 25., 46., 46.),
                RADIUS_ISLAND,
                p.accent.alpha(0.12),
            );
            self.icon(cx, y + 25., Icon::Calendar, p.accent);
            y += 60.;
        }
        self.centered(
            row(x, y + 16., w, 26.),
            if first {
                "记下今天的第一件工作"
            } else {
                "当前日期和筛选范围内没有记录"
            },
            p.text,
        );
        let (label, action) = if first {
            ("扫描本地历史", Act::Import(true))
        } else if !k.task.is_empty() {
            ("清除编号", Act::Task(String::new()))
        } else if k.filter != 0 {
            ("全部工作", Act::Filter(0))
        } else if k.project != 0 {
            ("所有项目", Act::Project(0))
        } else if k.kind.is_some() {
            ("全部属性", Act::Kind(None))
        } else if k.origin.is_some() {
            ("所有来源", Act::Origin(None))
        } else if k.day != winc_knowledge::today() {
            ("回到今天", Act::Day(winc_knowledge::today()))
        } else {
            ("扫描近期记录", Act::Import(false))
        };
        self.btn(row(cx - 119., y + 57., 121., 32.), label, false, action);
        self.btn(
            row(cx + 11., y + 57., 108., 32.),
            "写一条手记",
            true,
            Act::Quick,
        );
        y + 83.
    }

    pub(super) fn journal_help(&mut self, r: Rect) {
        let k = &self.a.knowledge;
        let p = self.p;
        let x = r.x + 17.;
        let w = r.w - 34.;
        let mut y = self.start(2, r) + 27.;
        let project = self
            .a
            .editor
            .root()
            .and_then(|root| k.data.project(k.data.project_for(root)));
        self.title(x, y, w, 16., "整理工作记录");
        y = self.paragraph(
            x,
            y + 24.,
            w,
            "随手记只需一句话，稍后可以补充项目、任务号和时长。",
            p.text_muted,
        ) + 27.;
        self.icon(x + 9., y, Icon::Folders, p.accent);
        self.title(
            x + 29.,
            y,
            w - 29.,
            14.,
            project.map_or("关联一个项目", |v| v.name.as_str()),
        );
        y = self.paragraph(
            x,
            y + 22.,
            w,
            "关联工作区后，会话和提交按项目归类。只有确认过的公司研发记录才会计入 JIRA 草稿。",
            p.text_muted,
        ) + 24.;
        self.btn(
            row(x, y, w, 30.),
            "管理项目关联",
            false,
            Act::Page(Page::Projects),
        );
        self.rule(x, y + 35., w);
        y += 66.;
        self.icon(x + 9., y, Icon::History, p.accent);
        self.title(x + 29., y, w - 29., 14., "导入历史记录");
        y = self.paragraph(
            x,
            y + 22.,
            w,
            "扫描本地会话与本人提交。导入后可以在日历中选择有记录的日期。",
            p.text_muted,
        ) + 24.;
        self.btn(row(x, y, w, 30.), "扫描本地历史", false, Act::Import(true));
        self.finish(2, y + 34.);
    }

    pub(super) fn timeline(&mut self, r: Rect, entries: &[&Activity], active: Id, total: u32) {
        let p = self.p;
        let k = &self.a.knowledge;
        let day = &k.day;
        let selected = &k.selected;
        let period = k.period;
        let x = r.x + 18.;
        let w = r.w - 36.;
        let short = r.h < 347.;
        let stacked = w < 420. && !short;
        let title = if period == 1 {
            let (from, to) = k.interval();
            format!(
                "{} – {}",
                from.get(5..).unwrap_or(&from),
                to.get(5..).unwrap_or(&to)
            )
        } else if let Ok(date) = day.parse::<chrono::NaiveDate>() {
            date.format(if period == 2 {
                "%Y 年 %-m 月"
            } else {
                "%-m 月 %-d 日"
            })
            .to_string()
        } else {
            day.to_string()
        };
        let cy = r.y + if short { 22. } else { 36. };
        let arrows = x + (w - 195.).min(197.);
        self.title(
            x,
            cy,
            arrows - x - 32.,
            if w > 400. { 22. } else { 16. },
            &title,
        );
        self.tool(arrows - 14., cy, Icon::ChevronLeft, Act::Step(-1));
        self.tool(arrows + 15., cy, Icon::ChevronRight, Act::Step(1));
        self.tool(x + w - 141., cy, Icon::Expand, Act::JournalReader);
        self.segments(
            row(x + w - 120., cy, 120., 28.),
            [
                ("日", Act::Period(0)),
                ("周", Act::Period(1)),
                ("月", Act::Period(2)),
            ],
            period,
        );
        if !short {
            let note = row(x, cy + 55., w, 39.);
            let over = self.hit(note, Act::Quick);
            self.fill(
                note,
                RADIUS_ROW,
                if over { p.selected_unfocused } else { p.hover },
            );
            self.icon(x + 19., cy + 55., Icon::Plus, p.accent);
            self.text(x + 41., cy + 55., w - 136., "刚刚做了什么？", p.text_muted);
            let key = winc_keymap::shortcut(Action::QuickNote).unwrap_or_default();
            self.small(x + w - 92., cy + 55., 87., &key, p.text_muted);
        }
        let top = cy + if short { 34. } else { 105. };
        let wide = w >= 520.;
        let compact = w < 390.;
        if !compact {
            self.small(x, top, 58., "时间", p.text_muted);
        }
        self.small(
            x + if compact { 37. } else { 96. },
            top,
            135.,
            "工作事项",
            p.text_muted,
        );
        if wide {
            self.small(x + w - 194., top, 72., "来源", p.text_muted);
        }
        self.small(
            x + w - if compact { 66. } else { 86. },
            top,
            60.,
            "工时",
            p.text_muted,
        );
        self.rule(x, top + 17., w);
        let foot = if short {
            51.
        } else if stacked {
            100.
        } else {
            74.
        };
        let area = Rect::new(
            r.x + 4.,
            top + 19.,
            r.w - 8.,
            (r.bottom() - foot - top - 19.).max(0.),
        );
        let mut y = self.start(1, area) + 4.;
        if entries.is_empty() {
            y = self.empty_timeline(area, y);
        } else if entries.len() > 1 {
            let mark = x + if compact { 10. } else { 71. };
            self.fill(
                Rect::new(mark - 0.5, y + 36., 1., (entries.len() - 1) as f32 * 74.),
                0.,
                p.border,
            );
        }
        for a in entries {
            self.timeline_row(
                Rect::new(x - 9., y + 4., w + 18., 66.),
                a,
                project_name(&k.data, a.project),
                active == a.id,
                selected.contains(&a.id),
                period != 0,
            );
            y += 74.;
        }
        self.finish(1, y + 4.);
        self.rule(x, area.bottom(), w);
        let cy = r.bottom() - if short { 25. } else { 36. };
        if selected.is_empty() {
            let info = if stacked { cy - 39. } else { cy };
            self.small(x, info, 50., "可计入", p.text_muted);
            self.title(
                x + 49.,
                info,
                if stacked { w - 49. } else { w - 274. },
                15.,
                &duration(total),
            );
            self.btn(
                row(x + w - 219., cy, 91., 31.),
                "工作回顾",
                false,
                Act::Page(Page::Review),
            );
            self.btn(
                row(x + w - 119., cy, 119., 31.),
                "JIRA 草稿",
                true,
                Act::Page(Page::Draft),
            );
        } else {
            let info = if stacked { cy - 39. } else { cy };
            let span = if stacked { w } else { w - 85. };
            let b = ((span - 18.) / 4.).clamp(1., 89.);
            let compact = b < 73.;
            self.text(
                x,
                info,
                if stacked { w } else { w - 4. * b - 24. },
                &format!("已选 {} 项", selected.len()),
                p.accent,
            );
            let (smart_title, smart_action) = if k.smart.running {
                (if compact { "停止" } else { "停止整理" }, Smart::Stop)
            } else {
                (if compact { "智能" } else { "智能整理" }, Smart::Selected)
            };
            for (i, (label, act)) in [
                (if compact { "去重" } else { "重复去重" }, Act::Duplicate),
                (if compact { "合并" } else { "合并事项" }, Act::Merge),
                (if compact { "摘要" } else { "合并摘要" }, Act::Summarize),
                (smart_title, Act::Smart(smart_action)),
            ]
            .into_iter()
            .enumerate()
            {
                self.btn(
                    row(x + w - b - (3 - i) as f32 * (b + 6.), cy, b, 31.),
                    label,
                    i == 2,
                    act,
                );
            }
        }
    }

    pub(super) fn activity_info(&mut self, r: Rect, data: &State, a: &Activity) {
        let x = r.x + 17.;
        let w = r.w - 34.;
        let p = self.p;
        let mut y = self.start(2, r) + 25.;
        let (icon, label, c) = source(a.source, p);
        self.icon(x + 8., y, icon, c);
        self.text(
            x + 28.,
            y,
            w - 29.,
            &format!("{label}  ·  {}   {}", a.day, a.time),
            p.text_muted,
        );
        self.title(x, y + 38., w, 17., &a.text);
        y += 66.;
        if !a.original.is_empty() {
            let excerpt: String = a.original.chars().take(136).collect();
            let bottom = self.paragraph(x + 14., y, w - 14., &excerpt, p.text);
            self.fill(
                Rect::new(x, y + 2., 3., (bottom - y - 4.).max(4.)),
                1.5,
                p.accent,
            );
            y = bottom + 15.;
        }
        for (name, s, tint) in [
            ("跟进", a.follow_up.as_str(), p.warning),
            ("项目", project_name(data, a.project), p.text),
            ("属性", kind_name(a.kind), p.text),
            (
                "任务",
                if a.task.is_empty() {
                    "未关联 JIRA"
                } else {
                    &a.task
                },
                p.accent,
            ),
            ("结果", a.result.as_str(), p.text),
            ("依据", a.evidence.as_str(), p.text_muted),
        ] {
            if s.is_empty() {
                continue;
            }
            self.property(row(x, y + 15., w, 30.), name, s, tint);
            y += 33.;
        }
        self.rule(x, y + 10., w);
        y += 39.;
        self.title(x, y, w - 80., 14., "本次工时");
        let tracked = if a.registered {
            "已登记"
        } else if a.confirmed {
            "已确认"
        } else if a.minutes != 0 {
            "估计值"
        } else {
            "待补充"
        };
        self.text(
            x + w - 57.,
            y,
            57.,
            tracked,
            if a.confirmed { p.git_added } else { p.warning },
        );
        y += 41.;
        if a.source != Source::Git {
            self.text(
                x,
                y,
                w / 2.,
                if a.minutes == 0 {
                    "—".into()
                } else {
                    duration(a.minutes)
                }
                .as_str(),
                p.text,
            );
            self.btn(
                row(x + w / 2., y, w / 2., 30.),
                if a.confirmed {
                    "修改时长"
                } else {
                    "确认时长"
                },
                !a.confirmed,
                Act::Minutes(a.id),
            );
            y += 40.;
        }
        self.small(
            x,
            y,
            w,
            if a.source == Source::Git {
                "提交只作依据，不推算时长。"
            } else {
                "仅统计已确认的公司研发工时。"
            },
            p.text_muted,
        );
        y += 42.;
        self.btn(
            row(x, y, w / 2. - 4., 30.),
            "查看原文",
            false,
            Act::Source(a.id),
        );
        self.btn(
            row(x + w / 2. + 4., y, w / 2. - 4., 30.),
            "编辑记录",
            false,
            Act::Edit(a.id),
        );
        y += 40.;
        self.btn(row(x, y, w / 2. - 4., 30.), "拆分", false, Act::Split(a.id));
        self.btn(
            row(x + w / 2. + 4., y, w / 2. - 4., 30.),
            "多选",
            false,
            Act::Select(a.id),
        );
        y += 39.;
        if a.source == Source::Session {
            self.btn(
                row(x, y, w / 2. - 4., 30.),
                "生成摘要",
                false,
                Act::Summary(a.id),
            );
            self.btn(
                row(x + w / 2. + 4., y, w / 2. - 4., 30.),
                "从摘要继续",
                false,
                Act::Continue(a.id),
            );
            y += 38.;
        }
        if !a.summary.is_empty() {
            y = self.paragraph(x, y, w, &a.summary, p.text_muted) + 15.;
        }
        self.btn(
            row(x, y, w, 30.),
            "提炼为规则候选",
            false,
            Act::Extract(a.id),
        );
        y += 36.;
        self.rule(x, y, w);
        self.title(x, y + 31., w, 14., "关联依据");
        y += 50.;
        for other in data.activities.iter().filter(|b| {
            b.id != a.id
                && b.project == a.project
                && ((b.group != 0 && b.group == a.group)
                    || (!a.task.is_empty() && a.task == b.task))
        }) {
            self.evidence(Rect::new(x, y, w, 55.), other);
            y += 58.;
        }
        self.finish(2, y + 18.);
    }

    fn timeline_row(
        &mut self,
        r: Rect,
        item: &Activity,
        project: &str,
        current: bool,
        checked: bool,
        date: bool,
    ) {
        if !self.visible(r) {
            return;
        }
        let p = self.p;
        let wide = r.w - 18. >= 520.;
        let compact = r.w - 18. < 390.;
        let x = r.x + 9.;
        let y = center(r).1;
        let over = self.hit(r, Act::Activity(item.id));
        if current || over || checked {
            self.fill(
                r,
                RADIUS_TAB,
                if current {
                    p.selected
                } else if checked {
                    p.selected_unfocused
                } else {
                    p.hover
                },
            );
        }
        let (icon, label, color) = source(item.source, p);
        let mark = x + if compact { 10. } else { 71. };
        let begin = mark + 26.;
        let end = r.right()
            - if wide {
                214.
            } else if compact {
                82.
            } else {
                116.
            };
        let m = row(mark - 14., y, 28., 28.);
        self.fill(m, 8., p.editor_bg);
        let check = self.hit(m, Act::Select(item.id));
        if checked || check {
            icons::checkbox(
                self.f,
                (mark, y),
                checked.then_some(true),
                p.accent,
                p.text_muted,
                p.text_on_accent,
                self.clip,
            );
        } else {
            self.fill(m, 8., color.alpha(0.12));
            self.icon(mark, y, icon, color);
        }
        if !compact {
            if date {
                let day = item.day.get(5..).unwrap_or(&item.day);
                self.small(x, y - 11., 52., day, p.text);
            }
            self.text(
                x,
                y + if date { 11. } else { 0. },
                52.,
                &item.time,
                p.text_muted,
            );
        }
        self.title(begin, y - 11., end - begin, 14., &item.text);
        let mut parts = Vec::new();
        if compact {
            if date {
                parts.push(item.day.as_str());
            }
            parts.push(item.time.as_str());
        }
        if !item.task.is_empty() {
            parts.push(item.task.as_str());
        }
        parts.push(project);
        if item.duplicate_of != 0 {
            parts.push("已去重");
        } else if item.registered {
            parts.push("已登记");
        } else if !item.follow_up.is_empty() {
            parts.push(&item.follow_up);
        } else if !item.result.is_empty() {
            parts.push(&item.result);
        } else if item.source == Source::Git {
            parts.push("仅作依据");
        } else {
            parts.push(kind_name(item.kind));
        }
        self.small(
            begin,
            y + 13.,
            end - begin,
            &parts.join("  ·  "),
            if current { p.text } else { p.text_muted },
        );
        if wide {
            self.text(
                end + 12.,
                y,
                65.,
                label,
                if current { p.text } else { p.text_muted },
            );
        }
        let time_left = r.right() - if compact { 74. } else { 94. };
        let estimate = !item.confirmed && item.minutes != 0;
        let value = match (item.minutes, estimate) {
            (0, _) => "—".into(),
            (m, true) => format!("约 {}", duration(m)),
            (m, false) => duration(m),
        };
        if !compact && item.minutes != 0 {
            let (ic, tint) = if estimate {
                (Icon::Clock, p.warning)
            } else {
                (Icon::Check, p.git_added)
            };
            self.icon(time_left - 17., y, ic, tint);
        }
        self.text(
            time_left,
            y,
            r.right() - time_left - 4.,
            &value,
            if estimate { p.warning } else { p.text },
        );
    }

    pub(super) fn evidence(&mut self, r: Rect, item: &Activity) {
        if !self.visible(r) {
            return;
        }
        let p = self.p;
        let (icon, name, tint) = source(item.source, p);
        if self.hit(r, Act::Source(item.id)) {
            self.fill(r, RADIUS_ROW, p.hover);
        }
        let cy = center(r).1;
        self.icon(r.x + 11., cy - 10., icon, tint);
        self.icon(r.right() - 12., cy - 10., Icon::ArrowUpRight, p.text_muted);
        self.text(r.x + 30., cy - 10., r.w - 56., &item.text, p.text);
        self.small(
            r.x + 30.,
            cy + 11.,
            r.w - 38.,
            &format!("{}  ·  {} {}  ·  {}", name, item.day, item.time, item.task),
            p.text_muted,
        );
    }
}
