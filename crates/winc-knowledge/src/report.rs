//! Deterministic, local drafts. No Session transcript or unreviewed inference is quoted.
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;

use chrono::NaiveDate;

use crate::{Activity, Id, Source, State, WorkKind};

pub(crate) fn sensitive(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    [
        "http://",
        "https://",
        ":\\",
        "\\\\",
        "/home/",
        "/users/",
        "/mnt/",
        "/tmp/",
        "@",
        "token=",
        "password",
        "api_key",
        "bearer ",
        "客户",
        "机密",
        "密码",
        "密钥",
        "源码",
        "附件",
        "图纸文件",
        "内部地址",
        ".dwg",
        ".dxf",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
        || lower
            .split(|c: char| !c.is_ascii_digit() && c != '.')
            .any(|s| s.trim_matches('.').parse::<std::net::Ipv4Addr>().is_ok() || s.len() >= 11)
}

// Avoid active links, HTML and Markdown images even in user-authored fields.
fn plain(value: &str) -> String {
    if value.trim().is_empty() {
        return "待补充".into();
    }
    if sensitive(value) && !matches!(value.trim(), "客户支持" | "客户服务") {
        return "含需审查的信息，请在日志中核对".into();
    }
    let mut out = String::new();
    for c in value
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
    {
        if matches!(
            c,
            '\\' | '[' | ']' | '*' | '_' | '|' | '<' | '>' | '#' | '!' | '~'
        ) || c == '\u{60}'
        {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

fn clauses(body: &str) -> Vec<String> {
    let lines: Vec<_> = body
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    let mut items: Vec<_> = lines
        .iter()
        .filter_map(|line| {
            let line = line.trim_start_matches(|c: char| c.is_ascii_digit());
            ["- ", "* ", "+ ", ". ", "、", ") "]
                .into_iter()
                .find_map(|mark| line.strip_prefix(mark))
        })
        .collect();
    if items.is_empty() {
        items = lines
            .iter()
            .filter_map(|l| l.strip_prefix("##").map(|s| s.trim_start_matches('#')))
            .collect();
    }
    if items.is_empty() {
        items = lines.into_iter().filter(|s| !s.starts_with('#')).collect();
    }
    items
        .into_iter()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}

fn matches_clause(clause: &str, text: &str) -> bool {
    // Only literal words or task IDs. An ambiguous match stays unassigned.
    clause
        .split(|c: char| !c.is_alphanumeric() && c != '-')
        .any(|word| {
            if word.chars().count() < 2 || matches!(word, "研发" | "工作" | "任务" | "目标")
            {
                return false;
            }
            if word.contains('-') && word.is_ascii() {
                text.split(|ch: char| !ch.is_ascii_alphanumeric() && ch != '-')
                    .any(|token| token.eq_ignore_ascii_case(word))
            } else {
                text.contains(&word.to_lowercase())
            }
        })
}

fn evidence(a: &Activity) -> String {
    let origin = match a.source {
        Source::Session => "会话".to_string(),
        Source::Note => "手记".to_string(),
        Source::Git if !a.oid.is_empty() && a.oid.chars().all(|c| c.is_ascii_hexdigit()) => {
            format!("提交 {}", a.oid.chars().take(12).collect::<String>())
        }
        Source::Git => "提交".to_string(),
    };
    format!("{} {origin} · 日志 #{}", a.day, a.id)
}

fn group_key(a: &Activity) -> (Id, String) {
    let key = if a.group != 0 {
        format!("group:{}", a.group)
    } else if !a.task.trim().is_empty() {
        format!("task:{}", a.task.to_uppercase())
    } else {
        format!("activity:{}", a.id)
    };
    (a.project, key)
}

fn details(items: &[&Activity], field: impl Fn(&Activity) -> &str) -> String {
    let fields: BTreeSet<_> = items
        .iter()
        .map(|a| field(a))
        .filter(|s| !s.trim().is_empty())
        .map(plain)
        .collect();
    if fields.is_empty() {
        "待补充".into()
    } else {
        fields.into_iter().collect::<Vec<_>>().join("，")
    }
}

impl State {
    pub(crate) fn usable_activity(&self, a: &Activity) -> bool {
        !a.stale
            && a.references.iter().all(|&id| {
                self.article(id)
                    .is_some_and(|article| article.project == a.project)
                    && self.allowed(id, &a.workspace, "")
            })
    }

    /// Inclusive date range. Zero selects all eligible projects or no contract.
    pub fn report(
        &self,
        from: &str,
        to: &str,
        project: Id,
        contract: Id,
    ) -> Result<String, String> {
        self.report_with_sources(from, to, project, contract)
            .map(|(body, _)| body)
    }

    /// Source IDs follow the exact filtering, grouping and duplicate handling of the draft.
    pub fn report_with_sources(
        &self,
        from: &str,
        to: &str,
        project: Id,
        contract: Id,
    ) -> Result<(String, Vec<Id>), String> {
        let start = from.parse::<NaiveDate>().map_err(|_| "开始日期无效")?;
        let end = to.parse::<NaiveDate>().map_err(|_| "结束日期无效")?;
        if end < start {
            return Err("结束日期不能早于开始日期".into());
        }
        // An explicitly scoped contract cannot pull another project's records into its draft.
        let project = if project == 0 {
            self.article(contract).map_or(0, |doc| doc.project)
        } else {
            project
        };
        if project != 0 && self.project(project).is_none() {
            return Err("项目不存在".into());
        }
        let mut output = format!(
            "# 研发工作汇报（草稿）\n\n{start} 至 {end} · {}  \n",
            self.project(project)
                .map(|p| plain(&p.name))
                .unwrap_or_else(|| "全部项目".into())
        );
        let objectives = if contract == 0 {
            Vec::new()
        } else {
            let doc = self.article(contract).ok_or("找不到绩效合约")?;
            if doc.archived
                || doc.no_ai
                || doc.stale
                || !doc.branch.is_empty()
                || !doc.module.is_empty()
                || (doc.project != 0
                    && (self
                        .project(doc.project)
                        .is_none_or(|p| p.kind == WorkKind::Personal)
                        || (project != 0 && doc.project != project)))
                || doc.references.iter().any(|&id| {
                    !self
                        .bindings
                        .iter()
                        .any(|(path, &owner)| owner == doc.project && self.allowed(id, path, ""))
                })
                || doc.sources.iter().any(|&id| {
                    self.activity(id).is_none_or(|a| {
                        !a.reviewed
                            || a.kind != WorkKind::Company
                            || a.project != doc.project
                            || !self.usable_activity(a)
                    })
                })
            {
                return Err("合约已归档、禁止引用、待复核或不适用于当前项目".into());
            }
            let _ = writeln!(
                output,
                "合约《{}》 v{} · 文章 #{}  ",
                plain(&doc.title),
                doc.version,
                doc.id
            );
            let list = clauses(&doc.body);
            if list.is_empty() {
                return Err("合约没有可读取的条目，请填写标题、列表或正文".into());
            }
            list
        };
        let mut records = BTreeMap::<(Id, String), Vec<&Activity>>::new();
        let mut minutes = 0u64;
        for a in &self.activities {
            if !a.reviewed
                || a.kind != WorkKind::Company
                || a.project == 0
                || self.project(a.project).is_none()
                || (project != 0 && a.project != project)
                || !self.usable_activity(a)
                || !a
                    .day
                    .parse::<NaiveDate>()
                    .is_ok_and(|d| (start..=end).contains(&d))
            {
                continue;
            }
            // A reviewed secondary record is still valid evidence if its primary has
            // not been reviewed. Only the primary carries time, including registered time.
            if a.duplicate_of == 0 && a.confirmed && a.source != Source::Git {
                minutes += u64::from(a.minutes);
            }
            records.entry(group_key(a)).or_default().push(a);
        }
        let effort = if minutes == 0 {
            "暂无可汇总的已确认时长".to_owned()
        } else {
            format!("已确认投入 {minutes} 分钟（含已登记工时）")
        };
        let _ = writeln!(
            output,
            "仅含已回顾的公司研发工作，共 {} 项。{effort}。\n",
            records.len()
        );
        output.push_str("> 本地整理。请复核合约归属、个人贡献和验收状态。对外使用前检查客户信息、图纸、源码、内部地址、任务号和附件。\n\n");
        let mut sections = vec![String::new(); objectives.len() + 1];
        let mut clients = Vec::new();
        let mut team = Vec::new();
        let mut missing = Vec::new();
        let mut source_ids = Vec::new();
        for ((pid, _), mut all) in records {
            all.sort_by_key(|a| (&a.day, a.duplicate_of != 0, &a.time, a.id));
            source_ids.extend(all.iter().map(|a| a.id));
            let tasks: BTreeSet<_> = all
                .iter()
                .filter(|a| !a.task.is_empty())
                .map(|a| plain(&a.task))
                .collect();
            let title = if tasks.is_empty() {
                format!("日志 #{}", all[0].id)
            } else {
                tasks.into_iter().collect::<Vec<_>>().join("、")
            };
            let name = format!("{} · {}", plain(&self.project(pid).unwrap().name), title);
            let context = all
                .iter()
                .map(|a| format!("{} {} {} {}", a.task, a.text, a.contribution, a.result))
                .collect::<Vec<_>>()
                .join(" ")
                .to_lowercase();
            let matches: Vec<_> = objectives
                .iter()
                .enumerate()
                .filter(|(_, c)| matches_clause(c, &context))
                .map(|(i, _)| i)
                .collect();
            let index = if let [one] = matches.as_slice() {
                *one
            } else {
                objectives.len()
            };
            let section = &mut sections[index];
            let _ = writeln!(section, "### {name}\n");
            if let Some(note) = all.iter().find(|a| {
                a.source == Source::Note
                    && !a.text.trim().is_empty()
                    && !a.text.contains("客户")
                    && !sensitive(&a.text)
            }) {
                let _ = writeln!(section, "- 事项　{}", plain(&note.text));
            }
            let _ = writeln!(
                section,
                "- 个人贡献　{}",
                details(&all, |a| &a.contribution)
            );
            let _ = writeln!(section, "- 记录结果　{}", details(&all, |a| &a.result));
            let _ = writeln!(section, "- 验证数据　{}", details(&all, |a| &a.evidence));
            if all.iter().any(|a| !a.follow_up.is_empty()) {
                let _ = writeln!(section, "- 待跟进　{}", details(&all, |a| &a.follow_up));
            }
            let _ = writeln!(
                section,
                "- 依据　{}",
                all.iter()
                    .map(|a| evidence(a))
                    .collect::<Vec<_>>()
                    .join("，")
            );
            let spans = all
                .iter()
                .filter(|a| a.source != Source::Git && a.duplicate_of == 0)
                .map(|a| {
                    if a.confirmed && a.minutes != 0 {
                        format!("{} {} 分钟", a.day, a.minutes)
                    } else {
                        format!("{} 时长待确认", a.day)
                    }
                })
                .collect::<Vec<_>>();
            if !spans.is_empty() {
                let _ = writeln!(section, "- 投入　{}", spans.join("，"));
            }
            section.push('\n');
            let reference = format!("- {name}（日志 #{}）", all[0].id);
            if context.contains("客户") || context.contains("客诉") {
                clients.push(reference.clone());
            }
            if ["团队", "评审", "同事", "协作", "协助"]
                .iter()
                .any(|s| context.contains(s))
            {
                team.push(reference.clone());
            }
            let mut gaps = Vec::new();
            if all.iter().all(|a| a.contribution.trim().is_empty()) {
                gaps.push("个人贡献");
            }
            if all.iter().all(|a| a.result.trim().is_empty()) {
                gaps.push("结果");
            }
            if all.iter().all(|a| a.evidence.trim().is_empty()) {
                gaps.push("验证数据");
            }
            if !gaps.is_empty() {
                missing.push(format!("{reference}　待补充{}", gaps.join("、")));
            }
        }
        for (i, section) in sections.iter().enumerate() {
            let heading = if let Some(item) = objectives.get(i) {
                format!("合约 {} · {}", i + 1, plain(item))
            } else if objectives.is_empty() {
                "工作事项".into()
            } else {
                "待匹配合约".into()
            };
            let _ = writeln!(output, "## {heading}\n");
            if section.is_empty() {
                output.push_str("暂无已确认的对应记录。\n\n");
            } else {
                output.push_str(section);
            }
        }
        for (name, list) in [
            ("客户支持", clients),
            ("团队协作", team),
            ("待补充资料", missing),
        ] {
            let _ = writeln!(output, "## {name}\n");
            if list.is_empty() {
                output.push_str("暂无对应记录。\n\n");
            } else {
                let _ = writeln!(output, "{}\n", list.join("\n"));
            }
        }
        Ok((output, source_ids))
    }
}
