use winc_bridge::session::Session;
use winc_protocol::{Frame, Request, Source, State, Status};
fn session() -> Session {
    Session::new("e".into(), "s".into(), "repo".into())
}
fn prompt(id: &str, text: &str) -> Request {
    Request::Send {
        id: id.into(),
        epoch: "e".into(),
        session: "s".into(),
        revision: 0,
        text: text.into(),
    }
}
fn hello(after: u64) -> Request {
    Request::Hello {
        v: 1,
        epoch: Some("e".into()),
        after: Some(after),
    }
}
fn check(frame: Frame, expected: Status) {
    let Frame::Ack { status, .. } = frame else {
        panic!("expected ack")
    };
    assert_eq!(status, expected);
}
#[test]
fn control_is_opt_in_and_deduplicated() {
    let mut s = session();
    check(
        s.handle("a", prompt("0", "中文"), |_| panic!()),
        Status::ReadOnly,
    );
    s.allow_control(true);
    let first = s.handle("a", prompt("1", "中文"), |_| true);
    check(first.clone(), Status::Queued);
    assert_eq!(first, s.handle("a", prompt("1", "中文"), |_| panic!()));
    assert_eq!(
        first,
        s.handle("a", Request::Status { id: "1".into() }, |_| panic!())
    );
    check(
        s.handle("a", prompt("1", "其他"), |_| panic!()),
        Status::Conflict,
    );
    check(
        s.handle("b", prompt("1", "中文"), |_| panic!()),
        Status::Busy,
    );
    s.transition("t1", State::Idle);
    check(
        s.handle("b", prompt("2", "中文"), |_| panic!()),
        Status::Stale,
    );
}
#[test]
fn cancel_cannot_spill_into_next_turn() {
    let mut s = session();
    s.allow_control(true);
    let turn = s.start("local", Source::Desktop);
    let cancel = |id: &str| Request::Cancel {
        id: id.into(),
        epoch: "e".into(),
        session: "s".into(),
        turn: turn.clone(),
    };
    check(s.handle("a", cancel("1"), |_| true), Status::Queued);
    assert_eq!(s.current().1, &State::Stopping);
    check(
        s.handle("a", prompt("2", "busy"), |_| panic!()),
        Status::Busy,
    );
    s.transition(&turn, State::Idle);
    let new = s.start("again", Source::Desktop);
    check(s.handle("a", cancel("3"), |_| panic!()), Status::Stale);
    s.transition(&turn, State::Idle);
    assert_eq!(s.current(), (Some(new.as_str()), &State::Running));
}
#[test]
fn replay_then_live_and_eviction() {
    let mut s = session();
    let turn = s.start("hello", Source::Desktop);
    s.append(&turn, "m", "你");
    let (frames, mut live) = s.subscribe(hello(2)).unwrap();
    assert!(matches!(
        &frames[..],
        [
            Frame::Append { seq: 3, .. },
            Frame::Ready {
                seq: 3,
                snapshot: None,
                ..
            }
        ]
    ));
    s.append(&turn, "m", "好");
    assert!(matches!(live.try_recv(), Ok(Frame::Append { seq: 4, .. })));
    for _ in 0..4096 {
        s.append(&turn, "m", "。")
    }
    assert!(matches!(
        live.try_recv(),
        Err(tokio::sync::broadcast::error::TryRecvError::Lagged(_))
    ));
    let (frames, _) = s.subscribe(hello(3)).unwrap();
    assert!(
        matches!(&frames[..],[Frame::Ready{snapshot:Some(messages),..}] if messages.len()==2 && messages[1].text.starts_with("你好"))
    );
}
#[test]
fn snapshot_and_history_are_disjoint() {
    let mut s = session();
    for _ in 0..51 {
        let turn = s.start("x", Source::Desktop);
        s.transition(&turn, State::Idle)
    }
    let (frames, _) = s.subscribe(hello(999)).unwrap();
    let Frame::Ready {
        snapshot: Some(messages),
        ..
    } = &frames[0]
    else {
        panic!()
    };
    assert_eq!(messages.len(), 50);
    let page = s.handle(
        "a",
        Request::Before {
            id: messages[0].id.clone(),
        },
        |_| panic!(),
    );
    assert!(
        matches!(page,Frame::History{messages,..} if messages.len()==1 && messages[0].turn=="t1")
    );
}

#[test]
fn library_and_create_require_scope_and_reject_old_commands() {
    let mut s = session();
    let create = || Request::Create {
        id: "new".into(),
        epoch: "e".into(),
        session: "s".into(),
        revision: 0,
    };
    assert!(matches!(
        s.handle("phone", Request::Sessions, |_| panic!()),
        Frame::Error { .. }
    ));
    s.allow_control(true);
    check(s.handle("phone", create(), |_| panic!()), Status::ReadOnly);
    s.library = Some(vec![]);
    let (_, mut rx) = s.subscribe(hello(0)).unwrap();
    check(
        s.handle("other", create(), |a| {
            matches!(a, winc_bridge::session::Action::Create)
        }),
        Status::Queued,
    );
    check(s.handle("other", create(), |_| panic!()), Status::Queued);
    check(
        s.handle("other", prompt("race", "x"), |_| panic!()),
        Status::Busy,
    );
    s.bind_new("next".into());
    assert!(
        matches!(rx.try_recv(),Ok(Frame::Ready{session,snapshot:Some(rows),..}) if session=="next" && rows.is_empty())
    );
    check(
        s.handle("other", prompt("old", "x"), |_| panic!()),
        Status::Stale,
    );
    assert!(matches!(
        &s.subscribe(hello(0)).unwrap().0[0],
        Frame::Ready {
            snapshot: Some(_),
            ..
        }
    ));
}
