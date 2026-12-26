//! Journal actions. A session menu refers to the whole source session, while
//! timeline checkboxes can select individual turns across dates and clones.
use super::*;
use std::collections::BTreeSet;
use std::path::Path;

const MISSING: &str = "找不到工作记录，请刷新后重试";
const CHANGED: &str = "来源已有变化，请重新打开预览核对";

fn record(s: &State, id: Id, revision: u64) -> Result<Activity, String> {
    let a = s.activity(id).ok_or(MISSING)?;
    if a.revision != revision {
        return Err(CHANGED.into());
    }
    Ok(a.clone())
}

fn project_kind(s: &State, project: Id) -> WorkKind {
    s.project(project).map_or(WorkKind::Unknown, |p| p.kind)
}

fn edit_form(s: &State, a: &Activity) -> Form {
    let kind = match a.kind {
        k if project_kind(s, a.project) == k => "跟随项目",
        WorkKind::Unknown => "待确认",
        WorkKind::Personal => "个人研发",
        WorkKind::Company => "公司研发",
    };
    let mut f = Form::new(
        Action::Edit(a.id),
        "编辑工作记录",
        &[
            ("工作内容", &a.text),
            ("实际日期", &a.day),
            ("开始时间", &a.time),
            ("任务号", &a.task),
            ("工作属性", kind),
            ("个人贡献", &a.contribution),
            ("验证结果", &a.result),
            ("后续跟进", &a.follow_up),
            ("补充依据", &a.evidence),
        ],
        Some(0),
    );
    f.project = a.project;
    f.version = a.revision;
    f.hint = "属性可填跟随项目、公司研发、个人研发或待确认。原始记录会保留。".into();
    f
}

fn save_edit(s: &mut State, id: Id, f: &Form) -> Result<(), String> {
    let mut a = record(s, id, f.version)?;
    a.project = f.project;
    a.text = f.text(0).trim().into();
    a.day = f.text(1).trim().into();
    a.time = f.text(2).trim().into();
    a.task = f.text(3).trim().to_ascii_uppercase();
    a.kind = match f.text(4).trim() {
        "跟随项目" => project_kind(s, a.project),
        "公司研发" | "公司" => WorkKind::Company,
        "个人研发" | "个人" => WorkKind::Personal,
        "待确认" | "" => WorkKind::Unknown,
        _ => return Err("工作属性应为跟随项目、公司研发、个人研发或待确认".into()),
    };
    a.contribution = f.text(5).trim().into();
    a.result = f.text(6).trim().into();
    a.follow_up = f.text(7).trim().into();
    a.evidence = f.text(8).trim().into();
    if s.activity(id) != Some(&a) {
        a.reviewed = false;
        s.save_activity(a)?;
    }
    Ok(())
}

fn session_ids(s: &State, id: Id) -> Result<Vec<Id>, String> {
    let session = s.activity(id).ok_or(MISSING)?;
    if session.source != Source::Session || session.session.is_empty() {
        return Ok(vec![id]);
    }
    Ok(s.activities
        .iter()
        .filter(|a| {
            a.source == Source::Session
                && a.workspace == session.workspace
                && a.profile == session.profile
                && a.session == session.session
        })
        .map(|a| a.id)
        .collect())
}

fn ordered<'a>(s: &'a State, ids: &[Id]) -> Result<Vec<&'a Activity>, String> {
    let ids: BTreeSet<_> = ids.iter().copied().collect();
    if ids.is_empty() {
        return Err("请先选择工作记录".into());
    }
    let mut rows: Vec<_> = s
        .activities
        .iter()
        .filter(|a| ids.contains(&a.id))
        .collect();
    if rows.len() != ids.len() {
        return Err(MISSING.into());
    }
    rows.sort_by_key(|a| (&a.day, &a.time, a.id));
    Ok(rows)
}

/// Include every existing group member affected by the merge, even if the
/// user can currently only see one date or one source in the timeline.
fn merge_range(s: &State, ids: &[Id], duplicate: bool) -> Result<String, String> {
    let mut rows = ordered(s, ids)?;
    if rows.len() < 2 {
        return Err("请至少选择两条记录".into());
    }
    let groups: BTreeSet<_> = rows.iter().map(|a| a.group).filter(|&g| g != 0).collect();
    if !groups.is_empty() {
        rows.extend(
            s.activities
                .iter()
                .filter(|a| groups.contains(&a.group) && !ids.contains(&a.id)),
        );
        rows.sort_by_key(|a| (&a.day, &a.time, a.id));
    }
    if duplicate && rows.iter().any(|a| a.day != rows[0].day) {
        return Err("跨日投入不能标为重复，请改用合并事项".into());
    }
    Ok(rows
        .into_iter()
        .map(|a| {
            let status = if a.registered {
                "已登记"
            } else if a.confirmed {
                "已确认"
            } else if a.minutes > 0 {
                "估算"
            } else {
                "未填"
            };
            format!(
                "#{} · {} {} · {} · {} 分钟（{}）\n{}  {}",
                a.id,
                a.day,
                a.time,
                a.task,
                a.minutes,
                status,
                a.workspace.display(),
                a.text
            )
        })
        .collect::<Vec<_>>()
        .join("\n\n"))
}

/// Permission checks run again at confirmation against the current store.
/// Returning to the Agent also requires that the target checkout belongs to
/// this project, or is the original checkout of an unbound conversation.
fn summary_range(
    s: &State,
    ids: &[Id],
    root: Option<&Path>,
    branch: &str,
    continuing: bool,
) -> Result<(String, Vec<Id>), String> {
    let rows = ordered(s, ids)?;
    let first = rows[0];
    let mut refs = BTreeSet::new();
    let mut blocks = Vec::new();
    for a in rows {
        if a.project != first.project
            || a.kind != first.kind
            || (a.project == 0 && a.workspace != first.workspace)
        {
            return Err("请只选取同一项目和工作属性的记录，跨副本前请确认项目绑定".into());
        }
        if continuing {
            let target = root.ok_or("请先打开原工作区或同项目的一个副本")?;
            if (a.project == 0 && a.workspace != target)
                || (a.project != 0 && s.project_for(target) != a.project)
            {
                return Err("当前工作区不在所选项目中，请先切换工作区".into());
            }
        }
        if a.stale
            || a.references.iter().any(|&id| {
                root.is_none_or(|path| !s.allowed(id, path, branch))
                    || s.article(id).is_none_or(|doc| doc.project != a.project)
            })
        {
            return Err(format!(
                "记录 #{} 的知识引用已失效或无权用于当前分支，请先核对来源",
                a.id
            ));
        }
        refs.extend(a.references.iter().copied());
        blocks.push(if a.summary.trim().is_empty() {
            summarize(a)
        } else {
            a.summary.clone()
        });
    }
    Ok((blocks.join("\n\n"), refs.into_iter().collect()))
}

fn draft(hub: &Hub) -> String {
    if hub.draft.is_empty() {
        hub.data.jira(&hub.ids())
    } else {
        hub.draft.clone()
    }
}

impl App {
    pub(super) fn journal_action(&mut self, action: Action) -> Result<(), String> {
        let k = &self.knowledge;
        match action {
            Action::Activity(id) => {
                k.data.activity(id).ok_or(MISSING)?;
                self.knowledge.activity = id;
                self.knowledge.scroll[2] = 0.;
                self.knowledge.hide_inspector = false;
            }
            Action::Select(id) => {
                let whole = k.sources.selecting_session;
                let a = k.data.activity(id).ok_or(MISSING)?;
                let ids = if whole {
                    session_ids(&k.data, id)?
                } else {
                    vec![id]
                };
                if whole {
                    let (day, project) = (a.day.clone(), a.project);
                    self.k_page(Page::Log);
                    let k = &mut self.knowledge;
                    k.day = day;
                    k.project = project;
                    k.filter = 0;
                    k.kind = None;
                    k.origin = None;
                    k.task.clear();
                    k.draft.clear();
                }
                let k = &mut self.knowledge;
                k.activity = id;
                if ids.iter().all(|id| k.selected.contains(id)) {
                    k.selected.retain(|i| !ids.contains(i));
                } else {
                    for i in ids {
                        if !k.selected.contains(&i) {
                            k.selected.push(i);
                        }
                    }
                }
                let n = k.selected.len();
                self.k_message(format!("已选 {n} 条记录，可跨日期选择后预览"));
            }
            Action::Edit(id) => {
                self.k_form(edit_form(&k.data, k.data.activity(id).ok_or(MISSING)?))
            }
            Action::Minutes(id) => {
                let a = k.data.activity(id).ok_or(MISSING)?;
                if a.source == Source::Git {
                    return Err("Git 提交只作依据".into());
                }
                if a.registered {
                    return Err("请先核对 JIRA 登记状态".into());
                }
                if a.duplicate_of != 0 {
                    return Err(format!("请在主记录 #{} 上确认工时", a.duplicate_of));
                }
                let amount = if a.minutes == 0 {
                    String::new()
                } else {
                    a.minutes.to_string()
                };
                let mut f = Form::new(
                    action,
                    "确认实际投入",
                    &[("分钟", &amount), ("任务号", &a.task)],
                    None,
                );
                f.version = a.revision;
                f.submit = "确认时长".into();
                f.hint = "按实际工作填写 1 至 1440 分钟。清空时长可撤销确认。".into();
                self.k_form(f);
            }
            Action::Split(id) => {
                let a = k.data.activity(id).ok_or(MISSING)?;
                let mut f = Form::new(action, "拆分工作记录", &[("拆出的内容", "")], Some(0));
                f.version = a.revision;
                f.submit = "拆分".into();
                f.hint = "拆出末尾原文时会同步缩短原记录。新记录的时长需单独确认。".into();
                self.k_form(f);
            }
            Action::Merge | Action::Duplicate => {
                let duplicate = action == Action::Duplicate;
                let range = merge_range(&k.data, &k.selected, duplicate)?;
                let title = if duplicate {
                    "核对同日重复记录"
                } else {
                    "核对合并范围"
                };
                let mut f = Form::new(action, title, &[("", &range)], Some(0));
                f.version = k.data.revision;
                f.submit = if duplicate {
                    "确认去重"
                } else {
                    "确认合并"
                }
                .into();
                f.hint =
                    "保留所有原文，每天只计一条投入。若是同日独立工作，请取消并重新选择。".into();
                self.k_form(f);
            }
            Action::Reviewed(id) | Action::Registered(id) => {
                let revision = k.data.activity(id).ok_or(MISSING)?.revision;
                self.k_journal_change(|s| {
                    let mut a = record(s, id, revision)?;
                    if matches!(action, Action::Registered(_)) {
                        if !a.registered && s.jira_minutes(&[id]) == 0 {
                            return Err("请先核对项目、任务号并确认工时，再标为已登记".into());
                        }
                        a.registered = !a.registered;
                    } else {
                        a.reviewed = !a.reviewed;
                    }
                    s.save_activity(a)
                })?;
            }
            Action::Source(id) => {
                let a = k.data.activity(id).ok_or(MISSING)?.clone();
                self.k_close();
                self.knowledge_source(&a);
            }
            Action::Summary(_) | Action::Continue(_) | Action::Summarize => {
                let ids = match action {
                    Action::Summary(id) | Action::Continue(id) => session_ids(&k.data, id)?,
                    _ => k.selected.clone(),
                };
                let continuing = matches!(action, Action::Continue(_));
                let (body, _) = summary_range(
                    &k.data,
                    &ids,
                    self.editor.root(),
                    &self.knowledge_branch(),
                    continuing,
                )?;
                let mut f = Form::new(
                    action,
                    format!("摘要预览 · {} 条来源", ids.len()),
                    &[("", &body)],
                    Some(0),
                );
                f.version = k.data.revision;
                if continuing {
                    f.submit = "带入新会话".into();
                    f.hint = "请核对原文和敏感信息。只写入新会话的输入框，需手动发送。".into();
                } else {
                    f.submit = "复制摘要".into();
                    f.hint =
                        "按来源在本地摘录。复制前请核对结论、客户资料、源码、内部地址和任务号。"
                            .into();
                }
                self.k_form(f);
            }
            Action::EditDraft => {
                let mut f = Form::new(action, "编辑 JIRA 工时草稿", &[("", &draft(k))], Some(0));
                f.version = k.data.revision;
                f.hint = "只修改本次草稿。修改日志或切换范围后将重新汇总。".into();
                self.k_form(f);
            }
            Action::CopyDraft => {
                if self.knowledge_store()?.revision()? != k.data.revision {
                    self.knowledge_refresh();
                    return Err(CHANGED.into());
                }
                self.set_clipboard(draft(k), false);
                self.k_message("已复制 JIRA 工时草稿，登记成功后再勾选对应记录");
            }
            _ => return Err("此操作不适用于工作日志".into()),
        }
        Ok(())
    }

    pub(super) fn journal_submit(&mut self, f: &Form) -> Result<(), String> {
        match f.action {
            Action::Edit(id) => self.k_journal_change(|s| save_edit(s, id, f))?,
            Action::Minutes(id) => {
                let input = f.text(0).trim();
                let amount = if input.is_empty() {
                    0
                } else {
                    input
                        .parse::<u32>()
                        .ok()
                        .filter(|n| (1..=1440).contains(n))
                        .ok_or("请填写 1 至 1440 的整数分钟")?
                };
                self.k_journal_change(|s| {
                    let mut a = record(s, id, f.version)?;
                    if a.duplicate_of != 0 || a.registered {
                        return Err(CHANGED.into());
                    }
                    a.minutes = amount;
                    a.confirmed = amount != 0;
                    a.task = f.text(1).trim().to_ascii_uppercase();
                    s.save_activity(a)
                })?;
            }
            Action::Split(id) => {
                let next = self.k_journal_change(|s| {
                    record(s, id, f.version)?;
                    s.split(id, f.text(0))
                })?;
                self.knowledge.activity = next;
                self.k_message("已拆分，原记录的工时请重新核对");
            }
            Action::Merge | Action::Duplicate => {
                let ids = self.knowledge.selected.clone();
                let duplicate = f.action == Action::Duplicate;
                self.k_journal_change(|s| {
                    if s.revision != f.version {
                        return Err(CHANGED.into());
                    }
                    if merge_range(s, &ids, duplicate)? != f.text(0) {
                        return Err("请取消预览后在日志中调整勾选范围".into());
                    }
                    s.merge(&ids)
                })?;
                self.knowledge.selected.clear();
                self.k_message("已归并，所有来源保留在工作日志中");
            }
            Action::Summary(_) | Action::Continue(_) | Action::Summarize => {
                if f.text(0).trim().is_empty() {
                    return Err("请填写摘要".into());
                }
                let s = self.knowledge_store()?.load()?;
                if s.revision != f.version {
                    return Err(CHANGED.into());
                }
                let ids = match f.action {
                    Action::Summary(id) | Action::Continue(id) => session_ids(&s, id)?,
                    _ => self.knowledge.selected.clone(),
                };
                let continuing = matches!(f.action, Action::Continue(_));
                let (_, refs) = summary_range(
                    &s,
                    &ids,
                    self.editor.root(),
                    &self.knowledge_branch(),
                    continuing,
                )?;
                if continuing {
                    self.knowledge_continue_checked(f.text(0).to_owned(), refs)?;
                    self.k_close();
                } else {
                    self.set_clipboard(f.text(0).to_owned(), false);
                    self.k_message("已复制摘要，原会话保持不变");
                }
            }
            Action::EditDraft => {
                if f.text(0).trim().is_empty() {
                    return Err("工时草稿不能为空".into());
                }
                if self.knowledge_store()?.revision()? != f.version {
                    return Err(CHANGED.into());
                }
                self.knowledge.draft = f.text(0).into();
                self.k_message("本次草稿已更新，工作记录未修改");
            }
            _ => return Err("此表单不适用于工作日志".into()),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn turn(workspace: &str, key: &str) -> Activity {
        Activity {
            source: Source::Session,
            source_key: key.into(),
            session: "session".into(),
            profile: "profile".into(),
            workspace: workspace.into(),
            day: "2026-12-20".into(),
            time: "12:00".into(),
            text: key.into(),
            ..Default::default()
        }
    }

    #[test]
    fn whole_session_and_cross_clone_summary_keep_separate_scopes() {
        let mut s = State::default();
        let project = s.add_project("CAD", WorkKind::Company).unwrap();
        for root in ["debug", "release"] {
            s.bind(Path::new(root), project, vec![]).unwrap();
        }
        let a = s.ingest(turn("debug", "首次分析")).unwrap();
        let b = s.ingest(turn("debug", "结论待核实")).unwrap();
        let c = s.ingest(turn("release", "正式版对照")).unwrap();
        let d = s.ingest(turn("unbound", "个人工作")).unwrap();
        s.ingest(Activity {
            profile: "other".into(),
            ..turn("debug", "同名会话")
        })
        .unwrap();
        assert_eq!(session_ids(&s, b).unwrap(), [a, b]);
        let target = Some(Path::new("release"));
        let (summary, _) = summary_range(&s, &[a, c, b, c], target, "", true).unwrap();
        assert!(summary.contains("首次分析"));
        assert_eq!(summary.matches("正式版对照").count(), 1);
        assert!(!summary.contains("同名会话"));
        assert!(summary_range(&s, &[a, d], target, "", false).is_err());
        assert!(summary_range(&s, &[a], Some(Path::new("other")), "", true).is_err());
        assert!(summary_range(&s, &[d], Some(Path::new("unbound")), "", true).is_ok());
    }

    #[test]
    fn stale_or_denied_sources_never_enter_a_summary_preview() {
        let mut s = State::default();
        let target = Path::new("repo");
        let project = s.add_project("CAD", WorkKind::Company).unwrap();
        s.bind(target, project, vec![]).unwrap();
        let doc = s
            .save_article(
                Article {
                    project,
                    title: "引用".into(),
                    body: "分支知识".into(),
                    verified: true,
                    branch: "v26".into(),
                    ..Default::default()
                },
                0,
            )
            .unwrap();
        let id = s
            .ingest(Activity {
                references: vec![doc],
                ..turn("repo", "排查")
            })
            .unwrap();
        let preview = |s: &State, branch| summary_range(s, &[id], Some(target), branch, false);
        assert_eq!(preview(&s, "v26").unwrap().1, [doc]);
        assert!(preview(&s, "v27").is_err());
        s.articles[0].no_ai = true;
        assert!(preview(&s, "v26").is_err());
        s.articles[0].no_ai = false;
        s.activities[0].stale = true;
        assert!(preview(&s, "v26").is_err());
    }

    #[test]
    fn merge_preview_includes_hidden_group_members_and_rejects_cross_day_duplicates() {
        let mut s = State::default();
        let a = s.ingest(turn("one", "首轮分析")).unwrap();
        let b = s
            .ingest(Activity {
                day: "2026-12-21".into(),
                ..turn("one", "次日验证")
            })
            .unwrap();
        let c = s.ingest(turn("one", "补充证据")).unwrap();
        s.merge(&[a, b]).unwrap();
        assert!(
            merge_range(&s, &[a, c], false)
                .unwrap()
                .contains("次日验证")
        );
        assert!(merge_range(&s, &[a, c], true).is_err());
        let form = edit_form(&s, s.activity(a).unwrap());
        let mut row = s.activity(a).unwrap().clone();
        row.result = "已复测".into();
        s.save_activity(row).unwrap();
        assert!(save_edit(&mut s, a, &form).is_err());
        assert_eq!(s.activity(a).unwrap().result, "已复测");
    }
}
