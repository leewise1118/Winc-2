//! Local, restartable jobs. Work is keyed by source revision and stage rather than timers.
use crate::{Activity, Candidate, Id, Source, State, WorkKind, report::sensitive, summarize};
use chrono::{DateTime, Datelike, Days, Local, NaiveDate, Timelike, Utc};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;

pub fn now() -> i64 {
    Utc::now().timestamp()
}
pub fn today() -> String {
    local_at(now()).0
}
fn at(unix: i64) -> Option<DateTime<Local>> {
    DateTime::from_timestamp(unix, 0).map(|dt| dt.with_timezone(&Local))
}
pub fn local_at(unix: i64) -> (String, String) {
    let Some(dt) = at(unix) else {
        return Default::default();
    };
    (
        dt.format("%Y-%m-%d").to_string(),
        dt.format("%H:%M").to_string(),
    )
}
pub fn offset_day(day: &str, delta: i64) -> String {
    day.parse::<NaiveDate>()
        .ok()
        .and_then(|d| {
            if delta >= 0 {
                d.checked_add_days(Days::new(delta as u64))
            } else {
                d.checked_sub_days(Days::new(delta.unsigned_abs()))
            }
        })
        .map_or_else(|| day.to_owned(), |d| d.to_string())
}

// The latest elapsed boundary includes every older missed interval, including dates
// filled in retroactively after that interval had already been processed.
fn cutoff(dt: DateTime<Local>, job: usize, time: u16, force: bool) -> Option<NaiveDate> {
    let mut d = dt.date_naive();
    if force || job == 0 {
        return Some(d);
    }
    if dt.hour() * 60 + dt.minute() < u32::from(time) {
        d = d.pred_opt()?;
    }
    match job {
        1 => Some(d),
        2 => d.checked_sub_days(Days::new(u64::from(
            (d.weekday().num_days_from_monday() + 3) % 7,
        ))),
        3 => {
            if d.succ_opt()?.month() != d.month() {
                Some(d)
            } else {
                d.with_day(1)?.pred_opt()
            }
        }
        _ => None,
    }
}

pub(crate) fn smart_cutoff(unix: i64, settings: &crate::SmartSettings) -> Option<String> {
    let job = match settings.cadence {
        crate::SmartCadence::Daily => 1,
        crate::SmartCadence::Friday => 2,
        crate::SmartCadence::MonthEnd => 3,
    };
    cutoff(at(unix)?, job, settings.minute, false).map(|d| d.to_string())
}

fn key(job: usize, id: Id) -> String {
    format!("job/{job}/activity/{id}")
}
fn stamp(a: &Activity) -> String {
    format!(
        "{}:{}:{}:{}:{}",
        a.revision, a.modified, a.project, a.reviewed, a.stale
    )
}

fn merge_evidence(c: &mut Candidate, a: &Activity) {
    let result = a.result.trim();
    if !c.body.split("\n\n").any(|s| s == result) {
        c.reason = "同一事项出现多条结论，请核对适用范围和验证依据".into();
        let _ = write!(c.body, "\n\n### 另一项结论\n\n{result}");
    }
    let _ = write!(
        c.body,
        "\n\n{} · 日志 #{}\n\n{}",
        a.day,
        a.id,
        a.evidence.trim()
    );
    c.sources.push(a.id);
    let _ = write!(c.key, "/{}/{}", a.id, stamp(a));
}

impl State {
    fn pending(&self, job: usize, a: &Activity, end: NaiveDate, unix: i64, force: bool) -> bool {
        if job == 0
            && (a.source != Source::Session
                || (!force
                    && unix.saturating_sub(a.modified.max(a.recorded))
                        < i64::from(self.settings.times[0]) * 60))
        {
            return false;
        }
        if !a.day.parse::<NaiveDate>().is_ok_and(|d| d <= end) {
            return false;
        }
        force || self.checkpoints.get(&key(job, a.id)) != Some(&stamp(a))
    }

    /// Cheap check before opening a write transaction on an idle timer.
    pub fn jobs_due(&self, unix: i64) -> bool {
        let Some(dt) = at(unix) else { return false };
        (0..4).any(|job| {
            if !self.settings.enabled[job] {
                return false;
            }
            let Some(end) = cutoff(dt, job, self.settings.times[job], false) else {
                return false;
            };
            (job != 0
                && self.checkpoints.get(&format!("job/{job}/through")) != Some(&end.to_string()))
                || self
                    .activities
                    .iter()
                    .any(|a| self.pending(job, a, end, unix, false))
        })
    }

    /// Return stable groups for review only. A shared task number is never a reason to
    /// silently remove an activity, merge it, or change a confirmed duration.
    pub fn daily_groups(&self, day: &str) -> Vec<Vec<Id>> {
        self.groups_for_days(|d| day == d)
    }

    fn groups_for_days(&self, include: impl Fn(&str) -> bool) -> Vec<Vec<Id>> {
        let mut grouped = BTreeMap::new();
        for a in &self.activities {
            if include(&a.day)
                && a.project != 0
                && a.duplicate_of == 0
                && a.group == 0
                && !a.task.is_empty()
            {
                grouped
                    .entry((&a.day, a.project, a.kind as u8, a.task.to_ascii_uppercase()))
                    .or_insert_with(Vec::new)
                    .push(a.id);
            }
        }
        grouped
            .into_values()
            .filter(|items| items.len() > 1)
            .collect()
    }

    /// None honors the local schedule and pauses. Some runs only the requested job now.
    pub fn run_jobs(&mut self, unix: i64, force: Option<usize>) -> Result<(), String> {
        let dt = at(unix).ok_or("无效的本地时间")?;
        if force.is_some_and(|i| i >= 4) {
            return Err("任务不存在".into());
        }
        for job in 0..4 {
            if !force.map_or(self.settings.enabled[job], |index| index == job) {
                continue;
            }
            let end =
                cutoff(dt, job, self.settings.times[job], force.is_some()).ok_or("定时边界无效")?;
            let through = format!("job/{job}/through");
            let indices: Vec<_> = self
                .activities
                .iter()
                .enumerate()
                .filter(|(_, a)| self.pending(job, a, end, unix, force.is_some()))
                .map(|(i, _)| i)
                .collect();
            if force.is_none()
                && indices.is_empty()
                && (job == 0 || self.checkpoints.get(&through) == Some(&end.to_string()))
            {
                continue;
            }
            let mut months = BTreeMap::new();
            let mut weekly = BTreeSet::new();
            let mut count = 0;
            let mut held = 0;
            let mut dates = BTreeSet::new();
            let before = self.candidates.len();
            for index in indices {
                let a = &self.activities[index];
                let mut blocked = false;
                dates.insert(a.day.clone());
                match job {
                    0 => {
                        if !self.usable_activity(a) {
                            blocked = true;
                        } else if a.summary.is_empty() {
                            let text = summarize(a);
                            self.activities[index].summary = text;
                            count += 1;
                        }
                    }
                    1 => {
                        if !a.reviewed && a.duplicate_of == 0 {
                            count += 1;
                        }
                    }
                    2 => {
                        if self.eligible(a) {
                            weekly.insert((a.project, self.weekly_title(a)));
                        } else {
                            blocked = a.duplicate_of == 0;
                        }
                    }
                    3 => {
                        if self.eligible(a) {
                            if let Some(month) = a.day.get(..7) {
                                months
                                    .entry((a.project, a.kind as u8, month.to_owned()))
                                    .or_insert_with(Vec::new);
                            }
                        } else {
                            blocked = a.duplicate_of == 0;
                        }
                    }
                    _ => unreachable!(),
                }
                held += usize::from(blocked);
                let a = &self.activities[index];
                self.checkpoints.insert(key(job, a.id), stamp(a));
            }
            if !weekly.is_empty() {
                // Rebuild each affected task in a stable order, including earlier sources
                // when a late or revised activity reopens it.
                let mut drafts = BTreeMap::<(Id, String), Candidate>::new();
                for a in &self.activities {
                    let key = (a.project, self.weekly_title(a));
                    if weekly.contains(&key)
                        && a.day.parse::<NaiveDate>().is_ok_and(|d| d <= end)
                        && self.eligible(a)
                        && let Some(c) = self.weekly_candidate(a)
                    {
                        drafts
                            .entry(key)
                            .and_modify(|draft| merge_evidence(draft, a))
                            .or_insert(c);
                    }
                }
                for candidate in drafts.into_values() {
                    self.propose(candidate)?;
                }
            }
            if !months.is_empty() {
                for a in &self.activities {
                    if let Some(month) = a.day.get(..7)
                        && let Some(rows) =
                            months.get_mut(&(a.project, a.kind as u8, month.to_owned()))
                        && a.day.parse::<NaiveDate>().is_ok_and(|d| d <= end)
                        && self.eligible(a)
                    {
                        rows.push(a);
                    }
                }
                let drafts: Vec<_> = months
                    .into_iter()
                    .filter_map(|((project, kind, month), rows)| {
                        self.monthly_candidate(project, kind, &month, rows)
                    })
                    .collect();
                for candidate in drafts {
                    self.propose(candidate)?;
                }
            }
            let result = match job {
                0 => format!("本地摘要 {count} 条"),
                1 => {
                    let groups = self.groups_for_days(|day| dates.contains(day)).len();
                    format!("待回顾 {count} 条，建议归并 {groups} 组")
                }
                2 => format!("新增待审核记忆 {} 条", self.candidates.len() - before),
                _ => format!("新增月度草稿 {} 份", self.candidates.len() - before),
            };
            let range = match (dates.first(), dates.last()) {
                (Some(a), Some(b)) if a != b => format!("{a} 至 {b}"),
                (Some(a), _) => a.clone(),
                _ => format!("截至 {end}"),
            };
            let blocked = if held == 0 {
                String::new()
            } else {
                format!("，{held} 条待核实归属或依据")
            };
            self.settings.results[job] =
                format!("{} · {result}{blocked} · {range}", dt.format("%m-%d %H:%M"));
            if force.is_none() {
                self.checkpoints.insert(through, end.to_string());
            }
        }
        Ok(())
    }

    fn eligible(&self, a: &Activity) -> bool {
        a.reviewed
            && a.project != 0
            && self.project(a.project).is_some()
            && a.duplicate_of == 0
            && a.kind != WorkKind::Unknown
            && self.usable_activity(a)
            && (a.workspace.as_os_str().is_empty() || self.project_for(&a.workspace) == a.project)
    }

    fn weekly_title(&self, a: &Activity) -> String {
        let scope = if self
            .project(a.project)
            .is_some_and(|p| p.kind == WorkKind::Unknown)
        {
            if a.kind == WorkKind::Company {
                "公司研发 · "
            } else {
                "个人研发 · "
            }
        } else {
            ""
        };
        if a.task.is_empty() {
            format!("排查经验 · {scope}日志 #{}", a.id)
        } else {
            format!("排查经验 · {scope}{}", a.task)
        }
    }

    fn weekly_candidate(&self, a: &Activity) -> Option<Candidate> {
        let result = a.result.trim();
        if result.is_empty()
            || self
                .project(a.project)
                .is_some_and(|p| p.kind != WorkKind::Unknown && a.kind != p.kind)
            || a.evidence.trim().is_empty()
            || !a.follow_up.trim().is_empty()
            || sensitive(result)
            || sensitive(&a.task)
            || sensitive(&a.evidence)
            || a.text.contains("客户")
            || result.contains("客户")
            || ["未验证", "待验证", "待复测", "推测", "尚未"]
                .iter()
                .any(|s| result.contains(s))
        {
            return None;
        }
        let title = self.weekly_title(a);
        let current = self
            .articles
            .iter()
            .find(|doc| doc.project == a.project && doc.title == title);
        if current.is_some_and(|doc| {
            doc.archived
                || doc.no_ai
                || doc.protected
                || doc.body.contains(result)
                || !doc.branch.is_empty()
                || !doc.module.is_empty()
        }) {
            return None;
        }
        let body = format!(
            "# {title}\n\n{result}\n\n## 依据\n\n{} · 日志 #{}\n\n{}",
            a.day,
            a.id,
            a.evidence.trim()
        );
        Some(Candidate {
            article: current.map_or(0, |doc| doc.id),
            project: a.project,
            title,
            body,
            base_version: current.map_or(0, |doc| doc.version),
            reason: if current.is_some() {
                "同一事项出现不同结论，请核对原有规则和新依据"
            } else {
                "已回顾的结果和验证依据，请确认可复用范围"
            }
            .into(),
            sources: vec![a.id],
            key: format!("weekly/{}/{}", a.id, stamp(a)),
            ..Default::default()
        })
    }

    fn monthly_candidate(
        &self,
        project: Id,
        kind: u8,
        month: &str,
        mut selected: Vec<&Activity>,
    ) -> Option<Candidate> {
        selected.sort_by_key(|a| (&a.day, &a.time, a.id));
        let scope = if selected.first()?.kind == WorkKind::Company {
            "公司研发"
        } else {
            "个人研发"
        };
        let title = format!("{month} 项目进展 · {scope}");
        let current = self
            .articles
            .iter()
            .find(|doc| doc.project == project && doc.title == title);
        if current.is_some_and(|doc| {
            doc.archived
                || doc.no_ai
                || doc.protected
                || !doc.branch.is_empty()
                || !doc.module.is_empty()
        }) {
            return None;
        }
        let mut body = format!("# {title}\n\n");
        let mut key = format!("month/{month}/{project}/{kind}");
        let mut sources = Vec::new();
        for a in selected {
            let _ = write!(key, "/{}/{}", a.id, stamp(a));
            sources.push(a.id);
            let _ = writeln!(
                body,
                "## {} · {} · 日志 #{}\n",
                a.day,
                if a.task.is_empty() || sensitive(&a.task) {
                    "未关联任务"
                } else {
                    &a.task
                },
                a.id
            );
            for (name, value) in [
                ("个人贡献", &a.contribution),
                ("结果", &a.result),
                ("待跟进", &a.follow_up),
            ] {
                if name == "待跟进" && value.trim().is_empty() {
                    continue;
                }
                let text = if sensitive(value) || value.contains("客户") {
                    "请回原日志核实"
                } else if value.trim().is_empty() {
                    "待补充"
                } else {
                    value.trim()
                };
                let _ = writeln!(body, "- {name}　{text}");
            }
            body.push('\n');
        }
        if current.is_some_and(|a| a.body == body) {
            return None;
        }
        Some(Candidate {
            article: current.map_or(0, |doc| doc.id),
            project,
            title,
            body,
            base_version: current.map_or(0, |doc| doc.version),
            reason: "月度进展草稿，请核对后保存".into(),
            key,
            sources,
            ..Default::default()
        })
    }
}
