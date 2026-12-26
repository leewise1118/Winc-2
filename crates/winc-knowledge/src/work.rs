//! 工作事项和证据分开保存。手动归并只改变归属，不抹去日期、原始文本或已登记记录。
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use chrono::{Duration, NaiveDate, NaiveDateTime, NaiveTime};

use crate::{Activity, Id, Source, State, WorkKind, local_at, now};

fn key_valid(key: &str) -> bool {
    let Some((project, number)) = key.split_once('-') else {
        return false;
    };
    project
        .as_bytes()
        .first()
        .is_some_and(u8::is_ascii_alphabetic)
        && project
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        && !number.is_empty()
        && !number.starts_with('0')
        && number.bytes().all(|b| b.is_ascii_digit())
}

/// Only link an unambiguous literal task number. A second key needs a human decision.
pub fn task_key(text: &str) -> String {
    let mut found = String::new();
    for token in text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-')) {
        let key = token.trim_matches('-');
        if !key_valid(key) {
            continue;
        }
        if !found.is_empty() && !found.eq_ignore_ascii_case(key) {
            return String::new();
        }
        found = key.to_ascii_uppercase();
    }
    found
}

/// Recognize written durations in a note, never a timestamp, session length or Git interval.
/// Multiple alternatives such as “15 或 30 分钟” are left for review.
pub fn estimate_minutes(text: &str) -> u32 {
    let text = text.to_ascii_lowercase();
    let mut units = Vec::new();
    let mut rest = text.as_str();
    while let Some(at) = rest.find(|c: char| c.is_ascii_digit()) {
        let start = &rest[at..];
        let n = start
            .find(|c: char| !c.is_ascii_digit() && c != '.')
            .unwrap_or(start.len());
        let digits = &start[..n];
        let prefix = &rest[..at];
        rest = start[n..].trim_start();
        if prefix.ends_with('-')
            || prefix
                .strip_suffix([':', '：'])
                .is_some_and(|s| s.ends_with(|c: char| c.is_ascii_digit()))
        {
            continue;
        }
        if rest.starts_with(['或', '至', '到', '~', '～', '-']) {
            return 0;
        }
        let Some((unit, factor)) = [
            ("小时", 60.),
            ("hours", 60.),
            ("hour", 60.),
            ("hrs", 60.),
            ("hr", 60.),
            ("h", 60.),
            ("分钟", 1.),
            ("minutes", 1.),
            ("minute", 1.),
            ("mins", 1.),
            ("min", 1.),
            ("m", 1.),
        ]
        .into_iter()
        .find(|(unit, _)| {
            rest.strip_prefix(unit)
                .is_some_and(|tail| !tail.as_bytes().first().is_some_and(u8::is_ascii_alphabetic))
        }) else {
            continue;
        };
        let Ok(number) = digits.parse::<f64>() else {
            return 0;
        };
        units.push((factor, number * factor));
        rest = &rest[unit.len()..];
    }
    let value = match units.as_slice() {
        [] if text.contains("半小时") => 30.,
        [(_, a)] => *a,
        [(60., h), (1., m)] if *m < 60. => h + m,
        _ => return 0,
    };
    if (1.0..=1440.0).contains(&value) {
        value.round() as u32
    } else {
        0
    }
}

fn date_time(a: &Activity) -> Option<NaiveDateTime> {
    let day = NaiveDate::parse_from_str(&a.day, "%Y-%m-%d").ok()?;
    let time = NaiveTime::parse_from_str(&a.time, "%H:%M").ok()?;
    Some(day.and_time(time))
}

fn changed(a: &mut Activity) {
    a.revision = a.revision.saturating_add(1);
    a.modified = now();
}

fn short(text: &str, limit: usize) -> String {
    let mut iter = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if let Some((index, _)) = iter.char_indices().nth(limit) {
        iter.truncate(index);
        iter.push('…');
    }
    iter
}

/// Extractive and local. A recorded Agent answer is never promoted to a verified outcome.
pub fn summarize(a: &Activity) -> String {
    if a.stale {
        return format!("记录 #{} 的引用已变化，请先复核来源。", a.id);
    }
    let mut lines = vec![format!(
        "### {} {} · {}",
        a.day,
        a.time,
        short(&a.text, 180)
    )];
    if a.source == Source::Session
        && let Some((_, reply)) = a.original.rsplit_once("## Agent\n\n")
        && !reply.trim().is_empty()
    {
        // Select the Agent's own statements, separating claims about testing
        // from next steps and from results entered by the user. Skip code.
        let mut fenced = false;
        let mut excerpts = [None; 3];
        let mut first = None;
        for line in reply.lines().map(str::trim) {
            if line.starts_with("~~~") || line.starts_with("\x60\x60\x60") {
                fenced = !fenced;
                continue;
            }
            if fenced || line.is_empty() || line.starts_with(['#', '|', '>']) {
                continue;
            }
            let line = line.trim_start_matches(['-', ' ', '*']);
            first.get_or_insert(line);
            let section = if ["待", "遗留", "下一步", "仍需", "尚未", "建议", "风险"]
                .iter()
                .any(|key| line.contains(key))
            {
                2
            } else if ["测试", "验证", "复现", "回归", "通过", "失败"]
                .iter()
                .any(|key| line.contains(key))
            {
                1
            } else {
                0
            };
            excerpts[section].get_or_insert(line);
            if excerpts.iter().all(Option::is_some) {
                break;
            }
        }
        if first.is_some() {
            lines.push("- 会话答复摘录（待核实）".into());
            for (label, line) in ["处理", "验证", "后续"].into_iter().zip(excerpts) {
                if let Some(line) = line {
                    lines.push(format!("  - {label}  {}", short(line, 220)));
                }
            }
        }
    }
    for (label, value) in [
        ("任务", &a.task),
        ("个人贡献", &a.contribution),
        ("结果", &a.result),
        ("后续", &a.follow_up),
        ("依据", &a.evidence),
    ] {
        if !value.trim().is_empty() {
            lines.push(format!("- {label}  {}", short(value, 320)));
        }
    }
    if a.result.trim().is_empty() {
        lines.push("- 结果待补充".into());
    }
    lines.push(format!("- 来源  工作日志 #{}", a.id));
    lines.join("\n")
}

impl State {
    /// A retry returns the existing ID, including after a human edit or split.
    pub fn ingest(&mut self, mut a: Activity) -> Result<Id, String> {
        if !a.source_key.is_empty()
            && let Some(old) = self
                .activities
                .iter()
                .find(|v| v.source == a.source && v.source_key == a.source_key)
        {
            return Ok(old.id);
        }
        let project = self.project_for(&a.workspace);
        if a.source == Source::Note {
            a.id = 0;
            if a.project == 0 {
                a.project = project;
            }
            return self.save_activity(a);
        }
        let duplicate = if a.source == Source::Git {
            self.activities
                .iter()
                .position(|v| v.oid == a.oid && same_repo(v, &a.workspace, project))
        } else {
            None
        };
        self.import_row(a, project, duplicate)
    }

    /// A full Git history may contain thousands of commits. Build both lookup
    /// tables once per workspace, including commits seen earlier in this batch.
    /// Called inside the same store transaction as the completion checkpoint.
    pub fn ingest_workspace(&mut self, root: &Path, rows: Vec<Activity>) -> Result<(), String> {
        let project = self.project_for(root);
        let mut keys = BTreeSet::new();
        let mut commits = BTreeMap::new();
        for (i, old) in self.activities.iter().enumerate() {
            keys.insert((old.source as u8, old.source_key.clone()));
            if same_repo(old, root, project) {
                commits.entry(old.oid.clone()).or_insert(i);
            }
        }
        for row in rows {
            if row.workspace != root || row.source == Source::Note {
                return Err("采集批次包含其他工作区或手记".into());
            }
            if !keys.insert((row.source as u8, row.source_key.clone())) {
                continue;
            }
            let duplicate = if row.source == Source::Git {
                let index = self.activities.len();
                let existing = *commits.entry(row.oid.clone()).or_insert(index);
                (existing < index).then_some(existing)
            } else {
                None
            };
            self.import_row(row, project, duplicate)?;
        }
        Ok(())
    }

    fn import_row(
        &mut self,
        mut a: Activity,
        project: Id,
        duplicate: Option<usize>,
    ) -> Result<Id, String> {
        if a.source_key.is_empty() {
            return Err("采集记录缺少来源标识".into());
        }
        if a.source == Source::Git && a.oid.is_empty() {
            return Err("提交缺少标识".into());
        }
        if let Some(index) = duplicate {
            let old = &mut self.activities[index];
            let alias = format!("副本 {}", a.workspace.display());
            if old.workspace != a.workspace && !old.evidence.lines().any(|v| v == alias) {
                old.evidence.push('\n');
                old.evidence.push_str(&alias);
                changed(old);
            }
            return Ok(old.id);
        }
        a.project = project;
        a.kind = self.project(project).map_or(WorkKind::Unknown, |p| p.kind);
        // A source may have been revoked while a background reader was
        // waiting for its transaction. Invalidation also applies to late rows.
        a.stale |= a.references.iter().any(|&id| {
            self.article(id).is_none_or(|article| {
                article.project != project
                    || !self.allowed_in(id, &a.workspace, &article.branch, &article.module)
            })
        });
        a.id = 0;
        a.minutes = 0;
        a.confirmed = false;
        a.registered = false;
        a.reviewed = false;
        self.save_activity(a)
    }

    /// A new manual note is valid without a project, a model, an estimate or a task.
    /// Existing records are updated optimistically and retain their original source.
    pub fn save_activity(&mut self, mut a: Activity) -> Result<Id, String> {
        let fresh = a.id == 0;
        if a.text.trim().is_empty() {
            return Err("请输入工作内容".into());
        }
        if a.project != 0 && self.project(a.project).is_none() {
            return Err("项目不存在".into());
        }
        if fresh {
            if a.recorded <= 0 {
                a.recorded = now();
            }
            let (day, time) = local_at(a.recorded);
            if a.day.trim().is_empty() {
                a.day = day;
            }
            if a.time.trim().is_empty() {
                a.time = time;
            }
            if a.original.is_empty() {
                a.original = a.text.clone();
            }
            if a.task.trim().is_empty() {
                a.task = task_key(&a.original);
            }
            if a.source == Source::Note {
                if a.minutes == 0 && !a.confirmed {
                    a.minutes = estimate_minutes(&a.text);
                }
                if a.follow_up.is_empty() {
                    a.follow_up = a
                        .text
                        .split(['，', '。', '；', ',', ';', '\n'])
                        .map(str::trim)
                        .find(|s| {
                            [
                                "等待",
                                "等客户",
                                "等对方",
                                "待验证",
                                "待回复",
                                "待确认",
                                "待复测",
                                "待跟进",
                                "待回归",
                            ]
                            .iter()
                            .any(|prefix| s.starts_with(prefix))
                        })
                        .unwrap_or_default()
                        .to_owned();
                }
            }
            if a.kind == WorkKind::Unknown {
                a.kind = self
                    .project(a.project)
                    .map_or(WorkKind::Unknown, |p| p.kind);
            }
            a.revision = 0;
        }
        let Some(stamp) = date_time(&a) else {
            return Err("请核对实际日期和时间".into());
        };
        a.day = stamp.format("%Y-%m-%d").to_string();
        a.time = stamp.format("%H:%M").to_string();
        a.task = a.task.trim().to_ascii_uppercase();
        if !a.task.is_empty() && !key_valid(&a.task) {
            return Err("任务号格式应为 CAD-1842".into());
        }
        if a.minutes > 1440 || (a.confirmed && a.minutes == 0) {
            return Err("确认时长应为 1 至 1440 分钟".into());
        }
        if a.source == Source::Git && (a.minutes > 0 || a.confirmed) {
            return Err("提交仅作依据，请在对应的工作记录中登记时长".into());
        }
        if fresh {
            a.id = self.alloc();
            let id = a.id;
            if a.source_key.is_empty() {
                a.source_key = format!("note:{id}");
            }
            changed(&mut a);
            self.activities.push(a);
            return Ok(id);
        }
        let old = self
            .activities
            .iter_mut()
            .find(|v| v.id == a.id)
            .ok_or("工作记录不存在")?;
        if old.revision != a.revision {
            return Err("记录已更改，请刷新后再编辑".into());
        }
        if old.source != a.source {
            return Err("记录来源不可更改".into());
        }
        let moved = old.day != a.day
            || old.project != a.project
            || old.kind != a.kind
            || old.task != a.task;
        if old.registered && a.registered && (moved || old.minutes != a.minutes) {
            return Err("请先核对 JIRA 并取消已登记标记，再修改工时归属".into());
        }
        let detach = moved && old.group != 0;
        let group = old.group;
        a.group = if detach { 0 } else { group };
        a.duplicate_of = if detach { 0 } else { old.duplicate_of };
        if detach && old.duplicate_of != 0 && !a.registered {
            // A duplicate's old duration cannot become billable by editing a label.
            a.confirmed = false;
        }
        a.original.clone_from(&old.original);
        a.recorded = old.recorded;
        a.source_key.clone_from(&old.source_key);
        a.import_scope.clone_from(&old.import_scope);
        a.workspace.clone_from(&old.workspace);
        a.session.clone_from(&old.session);
        a.profile.clone_from(&old.profile);
        a.oid.clone_from(&old.oid);
        a.references.clone_from(&old.references);
        a.stale |= old.stale;
        if (a.text != old.text
            || a.result != old.result
            || a.task != old.task
            || a.contribution != old.contribution
            || a.evidence != old.evidence
            || a.follow_up != old.follow_up
            || a.day != old.day
            || a.time != old.time
            || a.kind != old.kind
            || a.project != old.project)
            && a.summary == old.summary
        {
            a.summary.clear();
        }
        changed(&mut a);
        *old = a;
        let id = old.id;
        if detach {
            self.repair_group(group, id);
        }
        Ok(id)
    }

    /// A moved row can be either a day's primary or an alias. Keep the rest
    /// linked without introducing a second billable amount for the old day.
    fn repair_group(&mut self, group: Id, removed: Id) {
        let mut remaining = self.activities.iter().filter(|a| a.group == group);
        let Some(first) = remaining.next() else {
            return;
        };
        let next_group = if remaining.next().is_none() {
            0
        } else if group == removed {
            first.id
        } else {
            group
        };
        let replacement = self
            .activities
            .iter()
            .filter(|a| a.group == group && a.duplicate_of == removed)
            .max_by_key(|a| (a.registered, a.source != Source::Git, a.minutes > 0))
            .map_or(0, |a| a.id);
        for a in self.activities.iter_mut().filter(|a| a.group == group) {
            if a.duplicate_of != removed && a.group == next_group {
                continue;
            }
            a.group = next_group;
            if a.duplicate_of == removed {
                a.duplicate_of = if a.id == replacement { 0 } else { replacement };
                if !a.registered {
                    a.confirmed = false;
                }
            }
            changed(a);
        }
    }

    /// Explicitly combine sources for one work item. Each calendar day retains
    /// its own effort. Ambiguous amounts require a decision before any mutation.
    pub fn merge(&mut self, ids: &[Id]) -> Result<(), String> {
        let chosen: BTreeSet<_> = ids.iter().copied().collect();
        if chosen.len() < 2 {
            return Err("请至少选择两条工作记录".into());
        }
        let mut groups = BTreeSet::new();
        for &id in &chosen {
            let group = self.activity(id).ok_or("部分工作记录已不存在")?.group;
            if group != 0 {
                groups.insert(group);
            }
        }
        let group = groups.first().copied().unwrap_or(ids[0]);
        let primary = self.activity(ids[0]).ok_or("找不到原事项")?;
        let mut task = String::new();
        let mut days: BTreeMap<&str, Vec<&Activity>> = BTreeMap::new();
        for a in self
            .activities
            .iter()
            .filter(|a| chosen.contains(&a.id) || groups.contains(&a.group))
        {
            if a.project != primary.project
                || a.kind != primary.kind
                || (a.project == 0 && a.workspace != primary.workspace)
            {
                return Err("请先核对项目和工作属性，避免跨项目或跨属性合并".into());
            }
            if !a.task.is_empty() {
                if !task.is_empty() && task != a.task {
                    return Err("任务号不一致，请先修正关联".into());
                }
                task.clone_from(&a.task);
            }
            days.entry(&a.day).or_default().push(a);
        }
        let mut aliases = BTreeMap::new();
        for records in days.into_values() {
            let confirmed: BTreeSet<_> = records
                .iter()
                .filter(|a| a.confirmed)
                .map(|a| a.minutes)
                .collect();
            if confirmed.len() > 1 {
                return Err("同日有不同的已确认时长，请核对后再合并".into());
            }
            let Some(main) = records.iter().max_by_key(|a| {
                (
                    a.registered,
                    a.confirmed,
                    a.minutes != 0,
                    a.source != Source::Git,
                    a.source == Source::Note,
                    a.duplicate_of == 0,
                    a.id == ids[0],
                )
            }) else {
                continue;
            };
            for a in &records {
                aliases.insert(a.id, if a.id == main.id { 0 } else { main.id });
            }
        }
        for a in &mut self.activities {
            if let Some(&alias) = aliases.get(&a.id) {
                a.group = group;
                a.duplicate_of = alias;
                if a.task.is_empty() && !task.is_empty() {
                    a.task.clone_from(&task);
                    a.summary.clear();
                }
                changed(a);
            }
        }
        Ok(())
    }

    /// Split off an independent manual activity. Neither time nor a verified
    /// conclusion may be copied from the parent to the new row.
    pub fn split(&mut self, id: Id, second: &str) -> Result<Id, String> {
        let old = self.activity(id).ok_or("工作记录不存在")?;
        let second = second.trim();
        if second.is_empty() || second == old.text.trim() {
            return Err("请单独填写拆出的工作内容".into());
        }
        let first = old
            .text
            .strip_suffix(second)
            .map(|s| s.trim_end_matches(['，', '；', '。', ',', ';', '\n', ' ']))
            .unwrap_or(&old.text)
            .to_owned();
        if first.trim().is_empty() {
            return Err("原记录需保留工作内容".into());
        }
        let mut new = Activity {
            source: Source::Note,
            workspace: old.workspace.clone(),
            project: old.project,
            kind: old.kind,
            day: old.day.clone(),
            time: old.time.clone(),
            text: second.to_owned(),
            evidence: format!("拆自工作日志 #{id}"),
            references: old.references.clone(),
            stale: old.stale,
            ..Default::default()
        };
        if task_key(second).is_empty() {
            new.task.clone_from(&old.task);
        }
        let next = self.save_activity(new)?;
        if let Some(old) = self.activities.iter_mut().find(|a| a.id == id) {
            old.text = first;
            old.summary.clear();
            old.reviewed = false;
            changed(old);
        }
        Ok(next)
    }

    fn jira_rows(&self, ids: &[Id]) -> Vec<&Activity> {
        let ids: BTreeSet<_> = ids.iter().copied().collect();
        let mut rows: Vec<_> = self
            .activities
            .iter()
            .filter(|a| {
                ids.contains(&a.id)
                    && a.kind == WorkKind::Company
                    && a.project != 0
                    && self.project(a.project).is_some()
                    && a.duplicate_of == 0
                    && a.source != Source::Git
                    && !a.registered
                    && !a.stale
            })
            .collect();
        rows.sort_by_key(|a| (&a.day, &a.time, a.id));
        rows
    }

    pub fn jira_minutes(&self, ids: &[Id]) -> u32 {
        self.jira_rows(ids)
            .into_iter()
            .filter(|a| billable(a))
            .fold(0u32, |sum, a| sum.saturating_add(a.minutes))
    }

    /// Reviewable text only. Copying the draft does not mark anything as registered.
    pub fn jira(&self, ids: &[Id]) -> String {
        let mut buckets: BTreeMap<(&str, &str), (u32, Vec<String>)> = BTreeMap::new();
        let mut warnings = Vec::new();
        let mut latest: Option<(NaiveDateTime, Id)> = None;
        for a in self.jira_rows(ids) {
            let mut notes = Vec::new();
            if !key_valid(&a.task) {
                notes.push("未关联 JIRA".to_owned());
            }
            if a.minutes == 0 {
                notes.push("缺少时长".into());
            } else if !a.confirmed {
                notes.push(format!("估算 {} 分钟，待确认", a.minutes));
            }
            if let Some(start) = date_time(a) {
                if a.minutes > 0 && a.minutes <= 1440 {
                    let end = start
                        .checked_add_signed(Duration::minutes(i64::from(a.minutes)))
                        .unwrap_or(NaiveDateTime::MAX);
                    if let Some((until, id)) = latest
                        && until > start
                    {
                        notes.push(format!("与 #{id} 时间重叠，请核对"));
                    }
                    if latest.is_none_or(|(until, _)| until < end) {
                        latest = Some((end, a.id));
                    }
                }
            } else {
                notes.push("日期或时间无效".into());
            }
            if !notes.is_empty() {
                warnings.push(format!(
                    "- {} {} · #{} · {}",
                    a.day,
                    a.time,
                    a.id,
                    notes.join("，")
                ));
            }
            if !billable(a) {
                continue;
            }
            let entry = buckets.entry((&a.day, &a.task)).or_default();
            entry.0 = entry.0.saturating_add(a.minutes);
            let title = short(&a.text, 140).replace('|', "\\|");
            entry.1.push(format!("{title} (#{})", a.id));
        }
        let mut lines = vec![
            "# JIRA 工时草稿".to_string(),
            String::new(),
            "| 日期 | 任务 | 时长 | 工作说明 |".into(),
            "| --- | --- | --- | --- |".into(),
        ];
        for ((day, key), (minutes, details)) in buckets {
            lines.push(format!(
                "| {day} | {key} | {minutes}m | {} |",
                details.join("；")
            ));
        }
        lines.push(format!(
            "\n已确认待登记合计 {} 分钟",
            self.jira_minutes(ids)
        ));
        if !warnings.is_empty() {
            lines.push("\n## 待核对\n".into());
            lines.extend(warnings);
        }
        lines.join("\n")
    }
}

fn billable(a: &Activity) -> bool {
    a.confirmed && (1..=1440).contains(&a.minutes) && key_valid(&a.task) && date_time(a).is_some()
}

fn same_repo(old: &Activity, workspace: &Path, project: Id) -> bool {
    old.source == Source::Git
        && ((project != 0 && old.project == project) || old.workspace == workspace)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Store;
    use std::path::Path;

    fn note(project: Id, text: &str) -> Activity {
        Activity {
            project,
            text: text.into(),
            day: "2026-12-24".into(),
            time: "10:00".into(),
            ..Default::default()
        }
    }

    #[test]
    fn raw_note_survives_restart_guesses_and_edits() {
        let tmp = tempfile::tempdir().unwrap();
        let raw = "  回复客户 CAD-1842 图纸问题，约 15 分钟，等对方复测  ";
        let store = Store::open(tmp.path().to_owned()).unwrap();
        let id = store.update(|s| s.save_activity(note(0, raw))).unwrap();
        let store = Store::open(tmp.path().to_owned()).unwrap();
        let original = store.load().unwrap().activity(id).unwrap().clone();
        assert_eq!(original.original, raw);
        assert_eq!(original.day, "2026-12-24");
        assert!(original.recorded > 0);
        assert_eq!(original.minutes, 15);
        assert_eq!(original.task, "CAD-1842");
        assert_eq!(original.follow_up, "等对方复测");
        assert!(!original.confirmed && !original.reviewed && original.result.is_empty());
        let mut edited = original.clone();
        edited.text = "已回复，等待客户复测".into();
        edited.task.clear();
        edited.minutes = 0;
        edited.original = "incorrect".into();
        store.update(|s| s.save_activity(edited)).unwrap();
        assert!(store.update(|s| s.save_activity(original.clone())).is_err());
        let updated = store.load().unwrap().activity(id).unwrap().clone();
        assert_eq!(updated.original, raw);
        assert_eq!(updated.recorded, original.recorded);
        assert_eq!(updated.minutes, 0);
        assert!(updated.task.is_empty());
    }

    #[test]
    fn estimates_require_explicit_units_and_task_is_unambiguous() {
        assert_eq!(estimate_minutes("09:00 评审至 09:30"), 0);
        assert_eq!(estimate_minutes("CAD-1842 验证 1 小时 20 分钟"), 80);
        assert_eq!(estimate_minutes("耗时 1.5h"), 90);
        assert_eq!(estimate_minutes("耗时：15 分钟"), 15);
        assert_eq!(estimate_minutes("耗时约 15 min"), 15);
        assert_eq!(estimate_minutes("15 或 30 分钟"), 0);
        assert_eq!(estimate_minutes("30 分钟，另 20 分钟"), 0);
        assert_eq!(task_key("处理cad-1842，复查 CAD-1842"), "CAD-1842");
        assert_eq!(task_key("CAD-1842 和 TOOLS-15"), "");
        assert_eq!(task_key("2026-12-25，约15分钟"), "");
    }

    #[test]
    fn summary_keeps_validation_claims_separate_from_human_results() {
        let a = Activity {
            source: Source::Session,
            original: "## 用户\n\n缩放卡顿\n\n## Agent\n\n调整缓存。\n~~~\n内部源码\n~~~\n测试已通过。\n等待客户复测。".into(),
            ..note(0, "缩放卡顿")
        };
        let body = summarize(&a);
        assert!(body.contains("验证  测试已通过"));
        assert!(body.contains("后续  等待客户复测"));
        assert!(body.contains("结果待补充"));
        assert!(!body.contains("内部源码"));
        assert!(!summarize(&Activity { stale: true, ..a }).contains("测试已通过"));
    }

    #[test]
    fn cloned_commits_are_one_source_only_for_confirmed_project() {
        let mut s = State::default();
        let project = s.add_project("CAD", WorkKind::Company).unwrap();
        for root in ["debug", "release"] {
            s.bind(Path::new(root), project, vec![]).unwrap();
        }
        let commit = |root: &str| Activity {
            source: Source::Git,
            source_key: format!("git:{root}:abc"),
            workspace: root.into(),
            oid: "abc".into(),
            confirmed: true,
            minutes: 90,
            ..note(0, "CAD-1842 缩放")
        };
        let id = s.ingest(commit("debug")).unwrap();
        assert_eq!(id, s.ingest(commit("release")).unwrap());
        let before = s.clone();
        assert_eq!(id, s.ingest(commit("release")).unwrap());
        assert_eq!(s, before);
        let a = s.activity(id).unwrap();
        assert_eq!(a.minutes, 0);
        assert_eq!(a.kind, WorkKind::Company);
        assert!(a.evidence.contains("release"));
        assert_eq!(a.task, "CAD-1842");
        assert_ne!(id, s.ingest(commit("other")).unwrap());
        assert_eq!(s.jira_minutes(&[id]), 0);
    }

    #[test]
    fn workspace_retry_and_keyed_manual_notes_survive_imports() {
        let mut s = State::default();
        let project = s.add_project("CAD", WorkKind::Company).unwrap();
        for root in ["debug", "release"] {
            s.bind(Path::new(root), project, vec![]).unwrap();
        }
        let manual = Activity {
            workspace: "debug".into(),
            source_key: "manual:1".into(),
            ..note(0, "客户复测")
        };
        let id = s.ingest(manual.clone()).unwrap();
        assert_eq!(s.ingest(manual).unwrap(), id);
        assert_eq!(s.activity(id).unwrap().project, project);
        for root in ["debug", "release", "debug"] {
            let make = |hash: &str, key: &str| Activity {
                workspace: root.into(),
                source: Source::Git,
                oid: hash.into(),
                source_key: format!("{root}:{key}"),
                ..note(0, "修复")
            };
            let rows = vec![make("abc", "one"), make("abc", "two"), make("def", "three")];
            s.ingest_workspace(Path::new(root), rows).unwrap();
        }
        assert_eq!(s.activities.len(), 3);
        for git in &s.activities[1..] {
            assert_eq!(git.evidence.matches("副本 release").count(), 1);
        }
    }

    #[test]
    fn merge_preserves_dates_sources_and_worklog_confirmation() {
        let mut s = State::default();
        let project = s.add_project("CAD", WorkKind::Company).unwrap();
        s.bind(Path::new("repo"), project, vec![]).unwrap();
        let first = s
            .save_activity(Activity {
                confirmed: true,
                minutes: 15,
                ..note(project, "CAD-1842 客户回复")
            })
            .unwrap();
        let session = s
            .ingest(Activity {
                source: Source::Session,
                source_key: "session:first".into(),
                workspace: "repo".into(),
                original: "## 用户\n\nCAD-1842\n\n## Agent\n\n等待复测".into(),
                ..note(project, "缩放卡顿")
            })
            .unwrap();
        let commit = s
            .ingest(Activity {
                source: Source::Git,
                source_key: "git:repo:abc".into(),
                oid: "abc".into(),
                workspace: "repo".into(),
                ..note(project, "CAD-1842 修正")
            })
            .unwrap();
        let next = s
            .save_activity(Activity {
                day: "2026-12-25".into(),
                confirmed: true,
                minutes: 25,
                ..note(project, "CAD-1842 次日验证")
            })
            .unwrap();
        let ids = [session, first, next, commit];
        s.merge(&ids).unwrap();
        assert_eq!(s.activities.len(), 4);
        assert_eq!(s.activity(first).unwrap().duplicate_of, 0);
        assert_eq!(s.activity(next).unwrap().duplicate_of, 0);
        assert_eq!(s.activity(session).unwrap().duplicate_of, first);
        assert_eq!(s.activity(commit).unwrap().duplicate_of, first);
        assert_eq!(s.jira_minutes(&ids), 40);
        let draft = s.jira(&ids);
        assert!(draft.contains("2026-12-24 | CAD-1842 | 15m"));
        assert!(draft.contains("2026-12-25 | CAD-1842 | 25m"));
        let summary = summarize(s.activity(session).unwrap());
        assert!(summary.contains("等待复测") && summary.contains("待核实"));
        let part = s.split(first, "电话跟进").unwrap();
        assert_eq!(s.activity(part).unwrap().minutes, 0);
        assert_eq!(s.activity(first).unwrap().original, "CAD-1842 客户回复");
        assert_eq!(s.jira_minutes(&[first, part]), 15);
    }

    #[test]
    fn draft_filters_private_work_and_reports_missing_or_overlapping_inputs() {
        let mut s = State::default();
        let project = s.add_project("CAD", WorkKind::Company).unwrap();
        let a = Activity {
            minutes: 15,
            confirmed: true,
            ..note(project, "CAD-1842 支持")
        };
        let mut ids = Vec::new();
        for item in [
            a.clone(),
            Activity {
                time: "10:05".into(),
                ..a.clone()
            },
            Activity {
                text: "未关联".into(),
                ..a.clone()
            },
            Activity {
                confirmed: false,
                ..a.clone()
            },
            note(project, "CAD-1842 待回顾"),
            Activity {
                registered: true,
                text: "已登记".into(),
                ..a.clone()
            },
            Activity {
                kind: WorkKind::Personal,
                text: "个人机密".into(),
                ..a.clone()
            },
            Activity {
                project: 0,
                text: "未确认归属".into(),
                ..a.clone()
            },
        ] {
            ids.push(s.save_activity(item).unwrap());
        }
        let draft = s.jira(&ids);
        for warning in ["估算", "未关联 JIRA", "缺少时长", "时间重叠"] {
            assert!(draft.contains(warning), "{draft}");
        }
        assert!(draft.contains("CAD-1842 | 30m"));
        for secret in ["已登记", "个人机密", "未确认归属"] {
            assert!(!draft.contains(secret));
        }
        assert_eq!(s.jira_minutes(&ids), 30);
        assert_eq!(s.jira_minutes(&[]), 0);
        assert_eq!(s.jira_minutes(&[ids[0], ids[0]]), 15);
    }

    #[test]
    fn conflicting_effort_does_not_partially_mutate_an_existing_group() {
        let mut s = State::default();
        let a = s
            .save_activity(Activity {
                minutes: 25,
                confirmed: true,
                ..note(0, "CAD-111 分析")
            })
            .unwrap();
        let b = s
            .save_activity(Activity {
                minutes: 30,
                confirmed: true,
                ..note(0, "CAD-111 验证")
            })
            .unwrap();
        let snapshot = s.clone();
        assert!(s.merge(&[a, b]).is_err());
        assert_eq!(s, snapshot);
        assert!(s.split(a, "").is_err());
        assert_eq!(s, snapshot);
    }

    #[test]
    fn retagging_a_primary_never_reactivates_a_duplicate_duration() {
        let mut s = State::default();
        let project = s.add_project("CAD", WorkKind::Company).unwrap();
        let row = Activity {
            confirmed: true,
            minutes: 15,
            ..note(project, "CAD-12 复测")
        };
        let a = s.save_activity(row.clone()).unwrap();
        let b = s.save_activity(row).unwrap();
        s.merge(&[a, b]).unwrap();
        let mut moved = s.activity(a).unwrap().clone();
        moved.task = "CAD-13".into();
        s.save_activity(moved).unwrap();
        assert_eq!(s.jira_minutes(&[a, b]), 15);
        let other = s.activity(b).unwrap();
        assert_eq!((other.group, other.duplicate_of), (0, 0));
        assert!(!other.confirmed);
    }

    #[test]
    fn concurrent_scan_and_live_turn_observe_revocation_and_deduplicate_per_project() {
        let tmp = tempfile::tempdir().unwrap();
        let store = Store::open(tmp.path().join("knowledge")).unwrap();
        let article = store
            .update(|s| {
                let project = s.add_project("CAD", WorkKind::Company)?;
                for root in ["debug", "release"] {
                    s.bind(Path::new(root), project, vec![])?;
                }
                s.save_article(
                    crate::Article {
                        project,
                        title: "性能测试".into(),
                        body: "固定图纸".into(),
                        verified: true,
                        ..Default::default()
                    },
                    0,
                )
            })
            .unwrap();
        let turn = Activity {
            source_key: "session:debug:1".into(),
            source: Source::Session,
            workspace: "debug".into(),
            references: vec![article],
            ..note(0, "CAD-123 分析")
        };
        // The worker has read the old history but the permission changes
        // before it can acquire the SQLite write transaction.
        store
            .update(|s| {
                let mut doc = s.article(article).unwrap().clone();
                doc.no_ai = true;
                let v = doc.version;
                s.save_article(doc, v)
            })
            .unwrap();
        let start = std::sync::Barrier::new(3);
        std::thread::scope(|scope| {
            for root in ["debug", "release"] {
                let mut rows = vec![Activity {
                    source_key: format!("git:{root}:abc"),
                    source: Source::Git,
                    workspace: root.into(),
                    oid: "abc".into(),
                    ..note(0, "CAD-123 修复")
                }];
                if root == "debug" {
                    rows.push(turn.clone());
                }
                let store = store.clone();
                let start = &start;
                scope.spawn(move || {
                    start.wait();
                    store
                        .update(|s| s.ingest_workspace(Path::new(root), rows))
                        .unwrap();
                });
            }
            start.wait();
            store.update(|s| s.ingest(turn)).unwrap();
        });
        let mut s = store.load().unwrap();
        assert_eq!(s.activities.len(), 2);
        let commit = s
            .activities
            .iter()
            .find(|a| a.source == Source::Git)
            .unwrap();
        assert_eq!(commit.evidence.matches("副本").count(), 1);
        let mut session = s
            .activities
            .iter()
            .find(|a| a.source == Source::Session)
            .unwrap()
            .clone();
        assert!(session.stale);
        session.stale = false;
        session.minutes = 25;
        session.confirmed = true;
        let id = s.save_activity(session).unwrap();
        assert!(s.activity(id).unwrap().stale);
        assert_eq!(s.jira_minutes(&[id]), 0);
    }
}
