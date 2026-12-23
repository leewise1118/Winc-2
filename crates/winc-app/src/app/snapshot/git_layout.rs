//! Git 更改列表的跨平台显示模式测试，不依赖外部 Git 进程。

use super::*;
use winc_editor::git::{Change, Entry, Status};

#[test]
fn commit_keeps_excluded_files_and_remaining_hunks_unchecked() {
    let folder = sample_folder("git-remaining-changes");
    let mut app = app_with(&folder, false);
    let mut status = Status {
        entries: ["whole.rs", "partial.rs", "excluded.rs"]
            .map(|file| Entry {
                path: folder.join(file),
                from: None,
                staged: None,
                unstaged: Some(Change::Modified),
                is_dir: false,
            })
            .into(),
        ..Status::default()
    };
    app.git.root = Some(folder.clone());
    app.git.status = Some(status.clone());
    app.set_commit_checked(&[folder.join("excluded.rs")], false);
    app.git
        .commit
        .toggle_hunk(&status.entries[1], 0, &[(1, 0..1), (2, 5..6)]);
    assert!(app.commit_scope().is_some());
    app.git.commit.finish_commit_checks();
    status.entries.remove(0);
    status.oid = Some("new-head".into());
    app.git.commit.refresh_checks(&status);
    app.git.status = Some(status.clone());
    assert!(app.commit_scope().is_none());
    app.set_commit_checked(&[folder.join("partial.rs")], true);
    assert!(app.commit_scope().is_some());
    app.git.commit.refresh_checks(&Status::default());
    assert!(app.git.commit.checked(&status.entries[1]));
}

/// 暂存区视图按暂存区和工作区分组；切换视图只改变分组，不改变仓库状态。
#[test]
fn staging_groups_partition_index_and_worktree_changes() {
    use crate::app::CommitGroup::{Changes, Conflicts, Staged, Untracked};

    let folder = sample_folder("git-staging-groups");
    let mut app = app_with(&folder, false);
    let root = app.editor.root().unwrap().to_path_buf();
    let status = Status {
        entries: [
            ("src/added.rs", Some(Change::Added), None),
            ("src/modified.rs", None, Some(Change::Modified)),
            (
                "src/partial.rs",
                Some(Change::Modified),
                Some(Change::Modified),
            ),
            ("src/untracked.rs", None, Some(Change::Untracked)),
            ("src/conflict.rs", None, Some(Change::Conflicted)),
        ]
        .into_iter()
        .map(|(path, staged, unstaged)| Entry {
            path: root.join(path),
            from: None,
            staged,
            unstaged,
            is_dir: false,
        })
        .collect(),
        ..Status::default()
    };
    app.git.root = Some(root);
    app.git.status = Some(status.clone());
    app.settings_toggle(Setting::GitStagingArea);

    let rows = app.commit_rows();
    assert_eq!(rows.group(Staged), [0, 2]);
    assert_eq!(rows.group(Changes), [1, 2, 3]);
    assert_eq!(rows.group(Conflicts), [4]);
    assert!(rows.group(Untracked).is_empty());

    // 显式切回勾选式会重新分组，但不能改动暂存区或工作区的状态。
    app.settings_toggle(Setting::GitStagingArea);
    let rows = app.commit_rows();
    assert!(rows.group(Staged).is_empty());
    assert_eq!(rows.group(Changes), [0, 1, 2]);
    assert_eq!(rows.group(Untracked), [3]);
    assert_eq!(app.git.status.as_ref(), Some(&status));

    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn agent_opens_combined_git_preview() {
    use crate::keymap::Action;
    let folder = sample_folder("agent-combined-preview");
    let mut app = app_with(&folder, false);
    let root = app.editor.root().unwrap().to_path_buf();
    app.git.status = Some(Status {
        entries: vec![Entry {
            path: root.join("short.rs"),
            from: None,
            staged: None,
            unstaged: Some(Change::Modified),
            is_dir: false,
        }],
        ..Status::default()
    });
    app.git.root = Some(root);
    app.run_action(Action::ToggleAgent);
    paint(&mut app);
    let (_, git) = App::agent_navigation(app.agent_header(false).0);
    click(&mut app, (git.x + 12., git.y + 12.));
    paint(&mut app);
    assert!(!app.combined_tab().unwrap().sections.is_empty());
    let id = app.editor.active().unwrap().id;
    click(&mut app, (git.x + 12., git.y + 12.));
    assert_eq!(app.editor.active().unwrap().id, id);
}
