use super::*;

impl Ui<'_, '_> {
    pub(super) fn review(&mut self, r: Rect, entries: &[&Activity], total: u32) {
        let p = self.p;
        let x = r.x + 19.;
        let w = r.w - 38.;
        let mut y = self.start(1, content(r, 0., 65.)) + 34.;
        self.title(x, y, w - 118., 22., "工作回顾");
        self.btn(
            row(x + w - 103., y, 103., 30.),
            "返回日志",
            false,
            Act::Page(Page::Log),
        );
        self.text(x, y + 41., w, "还有哪些工作需要补记？", p.text_muted);
        y += 81.;
        let mut next = x;
        for label in ["客户沟通", "同事支持", "会议", "评审", "手动调试", "验证"]
        {
            let bw = self.f.measure(Font::ui(self.a.fonts.ui), label) + 28.;
            if next + bw > x + w {
                next = x;
                y += 37.;
            }
            self.btn(
                row(next, y, bw, 29.),
                label,
                false,
                Act::Supplement(label.to_owned()),
            );
            next += bw + 7.;
        }
        y += 37.;
        self.rule(x, y, w);
        y += 33.;
        let count = entries.iter().filter(|a| !a.reviewed).count();
        self.title(x, y, w, 16., &format!("待回顾   {count}"));
        y += 22.;
        for a in entries.iter().filter(|a| !a.reviewed) {
            let compact = w < 480.;
            let h = if compact { 111. } else { 75. };
            let row = Rect::new(x, y, w, h - 5.);
            self.fill(row, RADIUS_TAB, p.group_bg);
            let text_w = if compact { w - 27. } else { w - 245. };
            self.title(x + 13., y + 20., text_w, 14., &a.text);
            let state = if a.source == Source::Git {
                "仅作依据".into()
            } else if a.minutes == 0 {
                "缺少时长".into()
            } else if !a.confirmed {
                format!("约 {} 分", a.minutes)
            } else {
                duration(a.minutes)
            };
            self.small(
                x + 13.,
                y + 47.,
                text_w,
                &format!(
                    "{}   ·   {}   ·   {}",
                    a.time,
                    if a.task.is_empty() {
                        "未关联 JIRA"
                    } else {
                        &a.task
                    },
                    state
                ),
                p.text_muted,
            );
            let cy = y + if compact { 81. } else { 35. };
            if a.source != Source::Git {
                self.btn(
                    super::row(x + w - 224., cy, 76., 28.),
                    if a.confirmed {
                        "改时长"
                    } else {
                        "确认时长"
                    },
                    !a.confirmed,
                    Act::Minutes(a.id),
                );
            }
            self.btn(
                super::row(x + w - 140., cy, 57., 28.),
                "编辑",
                false,
                Act::Edit(a.id),
            );
            self.link(
                super::row(x + w - 78., cy, 72., 28.),
                "完成回顾",
                Act::Reviewed(a.id),
            );
            y += h;
        }
        if count == 0 {
            self.text(x, y + 19., w, "没有待回顾的记录。", p.text_muted);
            y += 47.;
        }
        self.title(x, y + 27., w, 16., "已回顾");
        y += 48.;
        for a in entries.iter().filter(|a| a.reviewed) {
            self.evidence(Rect::new(x, y, w - 82., 56.), a);
            self.link(
                row(x + w - 78., y + 27., 77., 28.),
                "重新回顾",
                Act::Reviewed(a.id),
            );
            y += 59.;
        }
        self.finish(1, y + 17.);
        let cy = r.bottom() - 32.;
        self.rule(x, cy - 32., w);
        self.title(
            x,
            cy,
            w - 214.,
            15.,
            &format!("可计入  {}", duration(total)),
        );
        self.btn(
            row(x + w - 214., cy, 92., 31.),
            "稍后继续",
            false,
            Act::Page(Page::Log),
        );
        self.btn(
            row(x + w - 113., cy, 113., 31.),
            "预览草稿",
            true,
            Act::Page(Page::Draft),
        );
    }

    pub(super) fn draft(&mut self, r: Rect, ids: &[Id], total: u32, col: usize) {
        let k = &self.a.knowledge;
        let p = self.p;
        let x = r.x + 17.;
        let w = r.w - 34.;
        let mut y = self.start(col, content(r, 0., 65.)) + 32.;
        if col == 1 {
            self.title(x, y, w - 110., 21., "JIRA 工时草稿");
            self.btn(
                row(x + w - 100., y, 100., 30.),
                "返回回顾",
                false,
                Act::Page(Page::Review),
            );
            y += 48.;
        }
        self.title(x, y, w, 21., &duration(total));
        y = self.paragraph(
            x,
            y + 24.,
            w,
            "仅合计已确认且未登记的公司研发工时。复制后仍需自行登记。",
            p.text_muted,
        ) + 18.;
        self.rule(x, y, w);
        y += 19.;
        let text = if k.draft.is_empty() {
            k.data.jira(ids)
        } else {
            k.draft.clone()
        };
        if col == 1 {
            let body = text.strip_prefix("# JIRA 工时草稿").unwrap_or(&text);
            y = self.markdown(Rect::new(x, y, w, r.h), body, 14., None).0 + 18.;
        } else {
            for line in text.lines().filter(|line| {
                !line.trim().is_empty()
                    && !line.starts_with("# ")
                    && !line.starts_with("| ---")
                    && !line.starts_with("| 日期")
            }) {
                let label = line.trim_matches(['|', ' ']).replace(" | ", "  ·  ");
                y = self.paragraph(
                    x,
                    y,
                    w,
                    label.trim_start_matches("## "),
                    if line.starts_with("##") {
                        p.warning
                    } else {
                        p.text
                    },
                ) + 11.;
            }
        }
        self.rule(x, y + 8., w);
        y = self.paragraph(
            x,
            y + 25.,
            w,
            "复制前请检查客户信息、图纸、源码、内部地址、任务号和附件。",
            p.text_muted,
        );
        self.finish(col, y + 23.);
        let cy = r.bottom() - 32.;
        self.rule(x, cy - 32., w);
        self.btn(
            row(x + w - 210., cy, 96., 30.),
            "编辑草稿",
            false,
            Act::EditDraft,
        );
        self.btn(
            row(x + w - 106., cy, 106., 30.),
            "复制草稿",
            true,
            Act::CopyDraft,
        );
    }

    pub(super) fn registration(&mut self, r: Rect, entries: &[&Activity]) {
        let x = r.x + 14.;
        let w = r.w - 28.;
        let p = self.p;
        let mut y = self.start(2, r) + 14.;
        y = self.paragraph(
            x,
            y,
            w,
            "仅在 JIRA 实际登记成功后勾选相应记录。",
            p.text_muted,
        ) + 16.;
        for a in entries {
            if a.source == Source::Git
                || a.kind != WorkKind::Company
                || a.project == 0
                || a.duplicate_of != 0
            {
                continue;
            }
            self.rule(x, y, w);
            self.text(
                x,
                y + 22.,
                w,
                &format!("{}  ·  {}", a.time, a.task),
                p.accent,
            );
            self.toggle(
                row(x, y + 52., w, 32.),
                &a.text,
                a.registered,
                Act::Registered(a.id),
            );
            self.link(row(x, y + 84., 85., 27.), "核对记录", Act::Edit(a.id));
            y += 104.;
        }
        self.finish(2, y + 13.);
    }
}
