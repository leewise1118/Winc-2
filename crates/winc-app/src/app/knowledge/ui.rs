//! State shared by the journal renderer and the window's input dispatcher.
use crate::app::conversation::knowledge::SourceState;
use crate::field::TextField;
use cpui_render::Rect;
use std::path::PathBuf;
use winc_knowledge::{Activity, Candidate, Decision, Id, Source, State, WorkKind};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Page {
    Log,
    Review,
    Draft,
    Projects,
    Library,
    Article,
    Audit,
    Settings,
    Reader,
}

/// The action that opened a form also identifies what to save on Submit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    Smart(super::SmartAction),
    Assist,
    AssistRun,
    AssistExit,
    Page(Page),
    Close,
    Navigation,
    Inspector,
    Quick,
    Submit,
    Cancel,
    Focus(usize),
    NoteProject,
    PickKind,
    Choose(usize),
    DismissChoice,
    NoteDay,
    Yesterday,
    Undo,
    Dismiss,
    Day(String),
    Step(i32),
    Period(usize),
    /// Log: 0 all, 1 pending, 2 no task, 3 confirmed.
    Filter(usize),
    Project(Id),
    Kind(Option<WorkKind>),
    Origin(Option<Source>),
    Task(String),
    Locate,
    Activity(Id),
    Select(Id),
    Edit(Id),
    Minutes(Id),
    Split(Id),
    Merge,
    Duplicate,
    Reviewed(Id),
    Registered(Id),
    Source(Id),
    Summary(Id),
    Continue(Id),
    Summarize,
    Supplement(String),
    EditDraft,
    CopyDraft,
    Report,
    ReportAgent,
    PreviewReport,
    Extract(Id),
    NewProject,
    Bind(PathBuf, Id),
    /// Library: 0 all, 1 pinned, 2 recent, 3 unverified or stale, 4 archived.
    Browse(usize),
    Search,
    Tag(String),
    Article(Id),
    NewArticle,
    EditArticle(Id),
    ExportArticle(Id),
    ArticleSource(Id),
    ImportArticle(Id),
    SplitArticle(Id),
    MergeArticle(Id),
    Pin(Id),
    Protect(Id),
    NoAi(Id),
    Verify(Id),
    Archive(Id),
    Rollback(Id),
    Attach(Id),
    Propose(Id),
    Candidate(Id),
    EditCandidate(Id),
    Decide(Id, Decision),
    JournalReader,
    ReaderPage(i32),
    ReaderSize(i32),
    ReaderWidth,
    ReaderTheme,
    ToggleJob(usize),
    JobTime(usize),
    Run(usize),
    Reminder,
    Import(bool),
    Backup,
    Restore,
}

#[derive(Clone, Debug)]
pub(crate) struct Form {
    pub action: Action,
    pub title: String,
    pub labels: Vec<String>,
    pub fields: Vec<TextField>,
    pub focus: usize,
    pub multiline: Option<usize>,
    pub hint: String,
    pub submit: String,
    pub project: Id,
    pub version: u64,
    pub candidate_baseline: Option<Candidate>,
    pub library_versions: Vec<(Id, u64)>,
    pub report_sources: Vec<Id>,
    pub report_references: Vec<Id>,
    /// The generated text stays separate from the editable fields.
    pub report_baseline: Option<(String, String, Id, String)>,
}

impl Form {
    /// Quick uses title, date, time fields in that order. Other forms use the
    /// supplied labels, with an optional larger multiline field.
    pub fn new(
        action: Action,
        title: impl Into<String>,
        rows: &[(&str, &str)],
        multiline: Option<usize>,
    ) -> Self {
        let fields = rows
            .iter()
            .enumerate()
            .map(|(i, (_, s))| {
                let mut f = if Some(i) == multiline {
                    TextField::multiline()
                } else {
                    TextField::default()
                };
                f.set_text(s);
                f
            })
            .collect();
        Self {
            action,
            title: title.into(),
            labels: rows.iter().map(|r| r.0.to_owned()).collect(),
            fields,
            focus: 0,
            multiline,
            hint: String::new(),
            submit: "保存".into(),
            project: 0,
            version: 0,
            candidate_baseline: None,
            library_versions: Vec::new(),
            report_sources: Vec::new(),
            report_references: Vec::new(),
            report_baseline: None,
        }
    }
    pub fn text(&self, index: usize) -> &str {
        self.fields.get(index).map_or("", TextField::text)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AssistState {
    Ready,
    Running,
    Done,
    Stopped,
    Failed,
}

#[derive(Clone, Debug)]
pub(crate) struct Assist {
    pub state: AssistState,
    pub previous: [bool; 4],
}

#[derive(Debug)]
pub(crate) struct Choices {
    pub title: String,
    pub options: Vec<String>,
    pub cursor: usize,
    // Project IDs are fixed for the lifetime of the menu, even after a sync.
    pub(super) projects: Option<Vec<Id>>,
}

#[derive(Default, Debug)]
pub(crate) struct SmartPanel {
    pub config: winc_knowledge::SmartSettings,
    pub running: bool,
    pub progress: String,
    pub settings_open: bool,
    pub settings_scroll: f32,
}

#[derive(Default, Debug)]
pub(crate) struct Hub {
    pub smart: SmartPanel,
    pub choices: Option<Choices>,
    pub assist: Option<Assist>,
    pub runtime: super::Runtime,
    pub data: State,
    pub sources: SourceState,
    pub hits: Vec<(Rect, Action)>,
    pub page: Option<Page>,
    pub form: Option<Form>,
    pub form_focus: Option<usize>,
    pub areas: [Rect; 3],
    /// Preferred widths survive page changes. The renderer publishes the actual
    /// widths and bounds after accounting for hidden panes and window size.
    pub pane_widths: [f32; 2],
    pub pane_sizes: [f32; 2],
    pub pane_dividers: [Rect; 2],
    pub pane_limits: [(f32, f32); 2],
    pub pane_drag: Option<usize>,
    pub scroll: [f32; 3],
    pub max_scroll: [f32; 3],
    pub hide_nav: bool,
    pub hide_inspector: bool,
    pub day: String,
    pub period: usize,
    pub project: Id,
    pub activity: Id,
    pub selected: Vec<Id>,
    pub filter: usize,
    pub kind: Option<WorkKind>,
    pub origin: Option<Source>,
    pub task: String,
    pub draft: String,
    pub article: Id,
    pub opened_versions: std::collections::BTreeMap<Id, u64>,
    pub candidate: Id,
    pub browse: usize,
    pub query: String,
    pub tag: String,
    pub reader_journal: bool,
    pub reader_page: usize,
    pub reader_count: usize,
    pub reader_size: i32,
    pub reader_width: usize,
    pub reader_light: bool,
    pub reader_cache: std::cell::RefCell<Option<crate::view::ReaderCache>>,
    pub reminder: bool,
    pub message: String,
    pub recommendations: Vec<Id>,
}

impl Hub {
    pub fn interval(&self) -> (String, String) {
        use chrono::{Datelike, Days, NaiveDate};
        let day = self
            .day
            .parse::<NaiveDate>()
            .unwrap_or_else(|_| chrono::Local::now().date_naive());
        let (start, end) = match self.period {
            1 => {
                let monday = day
                    .checked_sub_days(Days::new(day.weekday().num_days_from_monday().into()))
                    .unwrap_or(day);
                (monday, monday.checked_add_days(Days::new(6)).unwrap_or(day))
            }
            2 => {
                let first = day.with_day(1).unwrap();
                let next = first.checked_add_months(chrono::Months::new(1));
                (first, next.and_then(|d| d.pred_opt()).unwrap_or(day))
            }
            _ => (day, day),
        };
        (start.to_string(), end.to_string())
    }

    /// The draft covers the whole selected interval. The pending and missing
    /// task filters affect the visible rows only, never the confirmed total.
    pub fn activities(&self) -> Vec<&Activity> {
        if let Some(id) = self
            .task
            .trim()
            .strip_prefix('#')
            .and_then(|s| s.parse::<Id>().ok())
        {
            return self.data.activity(id).into_iter().collect();
        }
        let (start, end) = self.interval();
        let mut rows: Vec<_> = self
            .data
            .activities
            .iter()
            .filter(|a| {
                a.day >= start
                    && a.day <= end
                    && (self.project == 0 || a.project == self.project)
                    && self.origin.is_none_or(|o| a.source == o)
                    && self.kind.is_none_or(|k| a.kind == k)
                    && (self.task.is_empty() || a.task.eq_ignore_ascii_case(self.task.trim()))
            })
            .collect();
        rows.sort_by(|a, b| (&a.day, &a.time, a.id).cmp(&(&b.day, &b.time, b.id)));
        rows
    }

    pub fn ids(&self) -> Vec<Id> {
        self.activities().iter().map(|a| a.id).collect()
    }

    pub fn matches_filter(&self, a: &Activity) -> bool {
        match self.filter {
            1 => !a.reviewed,
            2 => a.task.is_empty(),
            3 => a.confirmed,
            _ => true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn monday_week_across_year_end_and_explicit_id_navigation() {
        let mut hub = Hub {
            day: "2027-01-01".into(),
            period: 1,
            ..Hub::default()
        };
        for (index, date) in ["2026-12-27", "2026-12-28", "2027-01-03", "2027-01-04"]
            .iter()
            .enumerate()
        {
            hub.data.activities.push(Activity {
                id: index as Id + 1,
                day: date.to_string(),
                ..Default::default()
            });
        }
        assert_eq!(hub.ids(), [2, 3]);
        hub.period = 2;
        assert_eq!(hub.ids(), [3, 4]);
        hub.task = "#1".into();
        assert_eq!(hub.ids(), [1]);
    }

    #[test]
    fn presentation_filters_do_not_change_the_draft_scope() {
        let mut hub = Hub {
            day: "2026-12-25".into(),
            filter: 1,
            ..Hub::default()
        };
        for id in 1..=3 {
            hub.data.activities.push(Activity {
                id,
                project: if id == 3 { 2 } else { 1 },
                day: hub.day.clone(),
                reviewed: id == 1,
                task: "CAD-51".into(),
                ..Default::default()
            });
        }
        hub.project = 1;
        hub.task = "cad-51".into();
        assert_eq!(hub.ids(), [1, 2]);
        hub.origin = Some(Source::Git);
        assert!(hub.ids().is_empty());
    }
}
