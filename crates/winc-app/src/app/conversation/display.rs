use super::*;
use winc_i18n::t;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) enum Detail {
    #[default]
    Compact,
    Standard,
    Full,
}
impl Detail {
    pub(super) fn key(self) -> &'static str {
        match self {
            Self::Compact => "compact",
            Self::Standard => "standard",
            Self::Full => "full",
        }
    }
    pub(super) fn parse(s: Option<&str>) -> Self {
        match s {
            Some("standard") => Self::Standard,
            Some("full") => Self::Full,
            _ => Self::Compact,
        }
    }
}

#[derive(Default, PartialEq)]
pub(crate) struct ActivityRow {
    pub group: Option<String>,
    pub title: Option<String>,
    pub open: bool,
    pub failed: bool,
    pub reasoning: bool,
}
impl ActivityRow {
    pub(crate) fn height(&self) -> f32 {
        24. * (usize::from(self.group.is_some()) + usize::from(self.title.is_some())) as f32
    }
}
impl Tool {
    fn failed(&self) -> bool {
        matches!(self.status.as_str(), "failed" | "cancelled" | "interrupted")
            || self.exit.is_some_and(|e| e != 0)
    }
    fn running(&self) -> bool {
        matches!(
            self.status.as_str(),
            "pending" | "running" | "in_progress" | "requires_action"
        ) && self.exit.is_none()
    }
    fn line(&self, open: bool) -> String {
        let marker = if open { "▾" } else { "▸" };
        let mut text = if self.reasoning {
            format!("{}  {}", self.title, self.status)
        } else {
            let title = self
                .title
                .lines()
                .next()
                .unwrap_or_default()
                .chars()
                .take(240)
                .collect::<String>();
            let mut s = if self.diffs.is_empty() {
                format!("{}  {title}", self.label())
            } else {
                format!(
                    "{}  {}  +{} −{}",
                    self.label(),
                    self.diffs[0].path,
                    self.diffs.iter().map(|d| d.added).sum::<usize>(),
                    self.diffs.iter().map(|d| d.removed).sum::<usize>()
                )
            };
            if self.failed() {
                s = format!("{} · {s}", t!("workspace-agent-failed"));
            } else if self.running() {
                s = format!("{} · {s}", t!("workspace-agent-running"));
            }
            s
        };
        if let Some(code) = self.exit.filter(|n| *n != 0) {
            text.push_str(&format!(" · {} {code}", t!("workspace-agent-exit")));
        }
        format!("{marker}  {text}")
    }
}
impl Conversation {
    pub(super) fn finish_activity(&mut self, completed: bool) {
        for tool in self
            .tools
            .values_mut()
            .filter(|tool| tool.running() && !tool.recorded)
        {
            tool.status = if completed { "idle" } else { "interrupted" }.into();
            tool.updated = Some(std::time::Instant::now());
            self.transcript.blocks.truncate(tool.row);
        }
    }
    pub(crate) fn activity_rows(&self, mode: Detail) -> BTreeMap<usize, ActivityRow> {
        let mut tools: Vec<_> = self.tools.values().collect();
        tools.sort_unstable_by_key(|t| t.row);
        let mut rows = BTreeMap::new();
        let mut rest = tools.as_slice();
        while let Some(&first) = rest.first() {
            let grouped = mode == Detail::Compact && !first.reasoning;
            let mut n = 1;
            while grouped && n < rest.len() && !rest[n].reasoning && rest[n].row == first.row + n {
                n += 1;
            }
            let (group, next) = rest.split_at(n);
            rest = next;
            let expanded = !grouped || self.open_groups.contains(&first.row);
            for &tool in group {
                let open = expanded
                    && if tool.reasoning || tool.toggled {
                        tool.open
                    } else {
                        mode == Detail::Full
                    };
                rows.insert(
                    tool.row,
                    ActivityRow {
                        title: expanded.then(|| tool.line(open)),
                        failed: tool.failed(),
                        reasoning: tool.reasoning,
                        open,
                        group: None,
                    },
                );
            }
            if grouped {
                let row = rows.get_mut(&first.row).unwrap();
                let active = group.iter().rev().find(|t| t.running());
                let running = active.is_some();
                let state = if running {
                    t!("workspace-agent-running")
                } else {
                    t!("workspace-agent-done")
                };
                let marker = if expanded { "▾" } else { "▸" };
                let mut label = format!(
                    "{marker}  {state} · {}",
                    t!("workspace-agent-operations", count = n)
                );
                if let Some(tool) = active {
                    label.push_str(&format!(" \u{b7} {}", tool.label()));
                }
                let files = group
                    .iter()
                    .flat_map(|t| t.diffs.iter().map(|d| &d.path))
                    .collect::<std::collections::BTreeSet<_>>()
                    .len();
                if files > 0 {
                    label.push_str(&format!(
                        " · {}",
                        t!("workspace-agent-changed-files", count = files)
                    ));
                }
                if let (Some(start), Some(end)) =
                    (first.started, group.iter().filter_map(|t| t.updated).max())
                    && end.duration_since(start).as_millis() >= 100
                    && !running
                {
                    label.push_str(&format!(
                        " · {:.1}s",
                        end.saturating_duration_since(start).as_secs_f32()
                    ));
                }
                row.group = Some(label);
            }
        }
        rows
    }
    pub(crate) fn activity_detail(&self, row: usize) -> String {
        let Some(tool) = self.tools.values().find(|t| t.row == row) else {
            return String::new();
        };
        let body = if tool.recorded {
            self.messages[row].1.clone()
        } else {
            tool.render_body(true)
        };
        let detail = body.split_once("\n\n").map_or("", |(_, s)| s);
        if !tool.recorded
            && (tool.kind == "execute" || !tool.terminal.is_empty())
            && tool.title.chars().count() <= 70
            && !tool.title.contains('\n')
        {
            format!("    {}\n\n{detail}", tool.title)
        } else if detail.is_empty() {
            format!("    {}", tool.title)
        } else {
            detail.to_owned()
        }
    }
}
