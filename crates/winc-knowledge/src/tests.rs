use super::*;
use std::{fs, path::Path};

#[test]
fn draft_writes_preserve_other_windows_and_business_records() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().into()).unwrap();
    let (state, project, id) = fixture();
    store
        .update(|s| {
            *s = state;
            s.checkpoints.insert("job/1/activity/7".into(), "r3".into());
            Ok(())
        })
        .unwrap();
    let draft = Draft {
        text: "跨天补记".into(),
        project,
        ..Default::default()
    };
    store.save_draft("a", Some(draft.clone())).unwrap();
    let second = Store::open(dir.path().into()).unwrap();
    second.save_draft("b", Some(draft.clone())).unwrap();
    store.save_draft("a", None).unwrap();
    assert_eq!(store.revision().unwrap(), 4);
    let loaded = second.load().unwrap();
    assert_eq!(loaded.drafts.len(), 1);
    assert_eq!(loaded.drafts["b"], draft);
    assert_eq!(loaded.checkpoints["job/1/activity/7"], "r3");
    assert_eq!(loaded.article(id).unwrap().version, 1);
}

#[test]
fn separate_connections_recheck_snapshot_before_writing_changed_rows() {
    let dir = tempfile::tempdir().unwrap();
    let first = Store::open(dir.path().into()).unwrap();
    let second = Store::open(dir.path().into()).unwrap();
    let (initial, project, id) = fixture();
    first
        .update(|s| {
            *s = initial;
            Ok(())
        })
        .unwrap();
    let old = second.load().unwrap().article(id).unwrap().clone();
    assert_eq!(old.version, 1);
    first
        .update(|s| {
            let mut a = s.article(id).unwrap().clone();
            a.no_ai = true;
            s.save_article(a, 1)?;
            s.checkpoints
                .insert("job/2/through".into(), "2026-12-25".into());
            Ok(())
        })
        .unwrap();
    assert!(second.update(|s| s.save_article(old, 1)).is_err());
    second
        .update(|s| {
            s.save_activity(Activity {
                text: "补记".into(),
                project,
                ..Default::default()
            })
        })
        .unwrap();
    assert!(!first.load().unwrap().allowed(id, Path::new("release"), ""));
    let third = Store::open(dir.path().into()).unwrap();
    let restored = third.load().unwrap();
    assert_eq!(restored, first.load().unwrap());
    assert_eq!(restored, second.load().unwrap());
    assert_eq!(restored.checkpoints["job/2/through"], "2026-12-25");
    assert_eq!(restored.activities[0].text, "补记");
    assert_eq!(restored.history.len(), 1);
}

#[test]
fn revocation_through_intermediate_journal_rows_blocks_stale_window_edits() {
    let (mut s, project, id) = fixture();
    let row_id = s.alloc();
    s.activities.push(Activity {
        id: row_id,
        project,
        workspace: "debug".into(),
        references: vec![id],
        revision: 3,
        ..Default::default()
    });
    let second = s
        .save_article(
            Article {
                title: "来源仅存在于日志".into(),
                project,
                verified: true,
                sources: vec![row_id],
                ..Default::default()
            },
            0,
        )
        .unwrap();
    let third = s
        .save_article(
            Article {
                title: "二次摘要".into(),
                project,
                verified: true,
                references: vec![second],
                ..Default::default()
            },
            0,
        )
        .unwrap();
    let release = Path::new("release");
    assert!(s.allowed(third, release, ""));
    let snapshot = s.article(third).unwrap().clone();
    let mut source = s.article(id).unwrap().clone();
    source.no_ai = true;
    s.save_article(source, 1).unwrap();
    assert!(s.activity(row_id).unwrap().stale);
    assert_eq!(s.activity(row_id).unwrap().revision, 4);
    assert!(s.article(second).unwrap().stale);
    assert!(s.article(third).unwrap().stale);
    assert!(!s.allowed(third, release, ""));
    assert!(s.save_article(snapshot, 1).is_err());
}

#[test]
fn merging_articles_with_reverse_links_preserves_restrictions_and_versions() {
    let (mut s, project, id) = fixture();
    let second = s
        .save_article(
            Article {
                title: "附录".into(),
                project,
                protected: true,
                no_ai: true,
                references: vec![id],
                ..Default::default()
            },
            0,
        )
        .unwrap();
    s.merge_articles(id, second).unwrap();
    assert!(s.article(second).unwrap().archived);
    assert!(s.article(id).unwrap().no_ai);
    assert!(s.article(id).unwrap().protected);
    assert!(!s.article(id).unwrap().references.contains(&id));
}

#[test]
fn revoking_a_source_blocks_reuse_through_a_summary() {
    let (mut state, project, id) = fixture();
    let aid = state.alloc();
    state.activities.push(Activity {
        id: aid,
        project,
        workspace: "debug".into(),
        references: vec![id],
        ..Default::default()
    });
    let c = state
        .propose(Candidate {
            title: "回归建议".into(),
            body: "参考性能回归".into(),
            project,
            sources: vec![aid],
            key: "record-1".into(),
            ..Default::default()
        })
        .unwrap();
    let derived = state.accept(c).unwrap();
    assert!(state.allowed(derived, Path::new("2027"), ""));
    let mut source = state.article(id).unwrap().clone();
    source.no_ai = true;
    state.save_article(source, 1).unwrap();
    assert!(!state.allowed(derived, Path::new("2027"), ""));
    assert!(state.article(derived).unwrap().stale);
    assert!(state.activity(aid).unwrap().stale);
}

fn fixture() -> (State, Id, Id) {
    let mut state = State::default();
    let id = state.add_project("CAD", WorkKind::Company).unwrap();
    for path in ["debug", "2027", "release"] {
        state.bind(Path::new(path), id, vec![]).unwrap();
    }
    let article = state
        .save_article(
            Article {
                project: id,
                title: "性能回归".into(),
                body: "缩放测试固定图纸和视口".into(),
                verified: true,
                ..Default::default()
            },
            0,
        )
        .unwrap();
    (state, id, article)
}

#[test]
fn remotes_are_suggestions_and_do_not_keep_credentials() {
    let https = "https://alice:secret@Git.Example:443/Team/cad.git?token=secret#test";
    let ssh = "git@git.example:Team/cad.git";
    assert_eq!(normalize_remote(https), normalize_remote(ssh));
    assert_eq!(
        normalize_remote(ssh).as_deref(),
        Some("git://git.example/Team/cad")
    );
    assert_eq!(normalize_remote("cad"), None);
    assert_eq!(normalize_remote("D:/cad"), None);
    assert_eq!(normalize_remote("https://name:secret@host"), None);
    let (mut s, p, _) = fixture();
    let q = s.add_project("工具", WorkKind::Personal).unwrap();
    s.bind(Path::new("debug"), p, vec![https.into()]).unwrap();
    s.bind(Path::new("tools"), q, vec![ssh.into()]).unwrap();
    assert_eq!(s.recommend(&[ssh.to_owned()]), vec![p, q]);
    assert_eq!(s.project_for(Path::new("cad")), 0);
    assert!(!serde_json::to_string(&s).unwrap().contains("secret"));
}

#[test]
fn linked_worktrees_share_a_git_identity_and_all_fetch_remotes_are_considered() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("checkout");
    let sibling = temp.path().join("different-name");
    let common = root.join(".git");
    let tree = common.join("worktrees/different-name");
    fs::create_dir_all(&tree).unwrap();
    fs::create_dir(&sibling).unwrap();
    fs::write(
        sibling.join(".git"),
        "gitdir: ../checkout/.git/worktrees/different-name\n",
    )
    .unwrap();
    fs::write(tree.join("commondir"), "../..\n").unwrap();
    fs::write(tree.join("HEAD"), "ref: refs/heads/2027\n").unwrap();
    fs::write(common.join("HEAD"), "ref: refs/heads/main\n").unwrap();
    fs::write(
        common.join("config"),
        "[remote \"origin\"]\n\turl = https://user:password@example.invalid/Team/CAD.git\n\
         [remote \"upstream\"]\n\turl = git@mirror.invalid:Team/CAD.git\n",
    )
    .unwrap();
    let keys = git_aliases(&root);
    assert_eq!(keys, git_aliases(&sibling));
    assert!(keys.iter().any(|k| k.starts_with("worktree:")));
    assert!(keys.contains(&"git://example.invalid/Team/CAD".to_string()));
    assert!(keys.contains(&"git://mirror.invalid/Team/CAD".to_string()));
    assert!(keys.iter().all(|k| !k.contains("password")));
}

#[test]
fn scopes_are_checked_before_reusing_an_article() {
    let (mut s, _, id) = fixture();
    let other = s.add_project("other", WorkKind::Personal).unwrap();
    s.bind(Path::new("tool"), other, vec![]).unwrap();
    assert!(!s.allowed(id, Path::new("tool"), "2027"));
    let root = Path::new("2027");
    assert!(s.allowed(id, root, ""));
    let mut a = s.article(id).unwrap().clone();
    a.branch = "2027".into();
    a.module = "display".into();
    s.save_article(a, 1).unwrap();
    assert!(!s.allowed(id, root, "2027"));
    assert!(!s.allowed_in(id, root, "", "display"));
    assert!(!s.allowed_in(id, root, "2026", "display"));
    assert!(s.allowed_in(id, root, "2027", "display"));
    s.bind(root, 0, vec![]).unwrap();
    assert!(!s.allowed_in(id, root, "2027", "display"));
}

#[test]
fn removing_a_binding_marks_derived_text_without_reassigning_history() {
    let (mut s, p, id) = fixture();
    let aid = s.alloc();
    s.activities.push(Activity {
        id: aid,
        workspace: "debug".into(),
        project: p,
        task: "CAD-1842".into(),
        references: vec![id],
        ..Default::default()
    });
    s.articles[0].sources = vec![aid];
    let second = s
        .save_article(
            Article {
                title: "复盘".into(),
                project: p,
                references: vec![id],
                verified: true,
                ..Default::default()
            },
            0,
        )
        .unwrap();
    let root = Path::new("debug");
    assert_eq!(s.binding_impact(root), vec![id, second]);
    assert!(s.allowed(second, Path::new("release"), ""));
    s.bind(root, 0, vec![]).unwrap();
    assert_eq!(s.activity(aid).unwrap().project, p);
    assert!(s.activity(aid).unwrap().stale);
    assert!(!s.allowed(second, Path::new("release"), ""));
    assert!(s.article(id).unwrap().stale);
    assert_eq!(s.search_articles("cad-1842", p, "")[0].id, id);
}

#[test]
fn proposals_do_not_write_until_approval_and_cannot_replace_manual_edits() {
    let (mut s, p, id) = fixture();
    let old = s.article(id).unwrap().clone();
    let mut c = Candidate {
        article: id,
        project: p,
        title: old.title.clone(),
        body: "固定视口，再跑三轮".into(),
        base_version: 1,
        key: "source:v1".into(),
        ..Default::default()
    };
    let candidate = s.propose(c.clone()).unwrap();
    assert_eq!(s.article(id), Some(&old));
    s.candidates[0].decision = Decision::Rejected;
    assert_eq!(s.propose(c.clone()).unwrap(), candidate);
    assert!(s.accept(candidate).is_err());
    c.key = "source:v2".into();
    let second = s.propose(c.clone()).unwrap();
    s.accept(second).unwrap();
    assert_eq!(s.article(id).unwrap().body, c.body);
    assert_eq!(s.history[0], old);
    s.rollback(id).unwrap();
    assert_eq!(s.article(id).unwrap().body, old.body);
    assert_eq!(s.article(id).unwrap().version, 3);
    c.base_version = 3;
    c.key = "source:v3".into();
    let third = s.propose(c.clone()).unwrap();
    let mut manual = old;
    manual.body = "人工记录".into();
    s.save_article(manual, 3).unwrap();
    assert!(s.accept(third).is_err());
    assert_eq!(s.article(id).unwrap().body, "人工记录");
    s.articles[0].protected = true;
    c.base_version = 4;
    c.key = "source:v4".into();
    let fourth = s.propose(c).unwrap();
    assert!(s.accept(fourth).is_err());
    assert!(s.allowed(id, Path::new("debug"), ""));
}

#[test]
fn manual_chinese_search_and_tags_survive_revoking_ai_use() {
    let (mut s, p, id) = fixture();
    let q = s.add_project("other", WorkKind::Unknown).unwrap();
    let tag = "性能";
    let mut a = s.article(id).unwrap().clone();
    a.tags = vec![tag.into()];
    a.no_ai = true;
    let second = s
        .save_article(
            Article {
                title: "跨项目目录".into(),
                project: q,
                tags: vec![tag.into()],
                references: vec![id],
                verified: true,
                ..Default::default()
            },
            0,
        )
        .unwrap();
    s.save_article(a, 1).unwrap();
    assert!(!s.allowed(id, Path::new("debug"), ""));
    assert_eq!(s.search_articles("固定图纸", p, tag)[0].id, id);
    assert_eq!(s.search_articles("", 0, tag).len(), 2);
    assert_eq!(s.backlinks(id)[0].id, second);
    assert!(s.article(second).unwrap().stale);
    let split = s
        .split_article(id, 2, "缩放测试".len(), "测试步骤")
        .unwrap();
    assert!(s.article(split).unwrap().no_ai);
    assert_eq!(s.article(split).unwrap().body, "固定图纸和视口");
    s.merge_articles(id, split).unwrap();
    assert!(s.article(split).unwrap().archived);
    assert!(s.article(id).unwrap().body.contains("固定图纸"));
}

#[test]
fn sqlite_survives_reopen_and_serializes_competing_windows() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().into()).unwrap();
    let workers: Vec<_> = (0..6)
        .map(|i| {
            let clone = store.clone();
            std::thread::spawn(move || {
                clone
                    .update(|s| s.add_project(&format!("project {i}"), WorkKind::Company))
                    .unwrap()
            })
        })
        .collect();
    for t in workers {
        t.join().unwrap();
    }
    assert!(
        store
            .update::<()>(|s| {
                s.projects.clear();
                Err("cancel".into())
            })
            .is_err()
    );
    let loaded = Store::open(dir.path().into()).unwrap().load().unwrap();
    assert_eq!(loaded.projects.len(), 6);
    assert_eq!(loaded.revision, 6);
    assert_eq!(loaded.sequence, 6);
}

#[test]
fn mirror_conflicts_preserve_unsynced_edits() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().into()).unwrap();
    let (state, _, id) = fixture();
    store
        .update(|s| {
            *s = state;
            Ok(())
        })
        .unwrap();
    let path = store.article_path(id);
    assert_eq!(fs::read_to_string(&path).unwrap(), "缩放测试固定图纸和视口");
    fs::write(&path, "人工记录").unwrap();
    assert!(
        store
            .update(|s| {
                let mut article = s.article(id).unwrap().clone();
                article.body = "后台建议".into();
                s.save_article(article, 1)
            })
            .is_err()
    );
    assert_eq!(store.load().unwrap().article(id).unwrap().version, 1);
    assert!(store.import_article(id, 0).is_err());
    store.import_article(id, 1).unwrap();
    let reopened = Store::open(dir.path().into()).unwrap();
    assert_eq!(
        reopened.load().unwrap().article(id).unwrap().body,
        "人工记录"
    );
    fs::remove_file(&path).unwrap();
    Store::open(dir.path().into()).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), "人工记录");
}

#[test]
fn verified_backup_restores_attachments_drafts_and_markdown() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().into()).unwrap();
    let (state, p, id) = fixture();
    let asset = dir.path().join("attachments").join("test.bin");
    fs::write(&asset, [0, 21, 255]).unwrap();
    store
        .update(|s| {
            *s = state;
            s.drafts.insert(
                "draft".into(),
                Draft {
                    text: "待补充".into(),
                    project: p,
                    ..Default::default()
                },
            );
            Ok(())
        })
        .unwrap();
    let file = store.backup().unwrap();
    fs::write(&asset, [0]).unwrap();
    fs::write(store.article_path(id), "later").unwrap();
    store.import_article(id, 1).unwrap();
    store
        .update(|s| {
            s.drafts.clear();
            Ok(())
        })
        .unwrap();
    assert!(store.restore(&asset).is_err());
    assert!(store.load().unwrap().drafts.is_empty());
    store.restore(&file).unwrap();
    let restored = store.load().unwrap();
    assert_eq!(restored.drafts["draft"].text, "待补充");
    assert_eq!(restored.article(id).unwrap().version, 1);
    assert_eq!(
        fs::read_to_string(store.article_path(id)).unwrap(),
        "缩放测试固定图纸和视口"
    );
    assert_eq!(fs::read(asset).unwrap(), [0, 21, 255]);
    assert!(restored.revision > 3);
}
