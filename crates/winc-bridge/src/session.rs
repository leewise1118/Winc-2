//! Owned by the event loop. Subscribe and snapshot on the same tick.
use super::{Hash, digest};
use std::collections::{HashMap, VecDeque};
use tokio::sync::broadcast;
use winc_protocol::{Frame, Message, Request, Role, Source, State, Status, VERSION};

pub enum Action<'a> {
    Send(&'a str),
    Cancel,
}

pub struct Session {
    epoch: String,
    id: String,
    workspace: String,
    control: bool,
    revision: u64,
    seq: u64,
    state: State,
    turn: Option<String>,
    messages: Vec<Message>,
    log: VecDeque<(usize, Frame)>,
    bytes: usize,
    results: HashMap<(String, String), (Hash, Frame)>,
    events: broadcast::Sender<Frame>,
}

impl Session {
    pub fn new(epoch: String, id: String, workspace: String) -> Self {
        Self {
            epoch,
            id,
            workspace,
            control: false,
            revision: 0,
            seq: 0,
            state: State::Idle,
            turn: None,
            messages: vec![],
            log: VecDeque::new(),
            bytes: 0,
            results: HashMap::new(),
            events: broadcast::channel(128).0,
        }
    }
    pub fn allow_control(&mut self, enabled: bool) {
        self.control = enabled;
    }
    pub fn subscribe(&self, hello: Request) -> Option<(Vec<Frame>, broadcast::Receiver<Frame>)> {
        let Request::Hello {
            v: VERSION,
            epoch,
            after,
        } = hello
        else {
            return None;
        };
        let mut frames = vec![];
        let snapshot = match after {
            Some(n)
                if epoch.as_ref() == Some(&self.epoch)
                    && (self.seq - self.log.len() as u64..=self.seq).contains(&n) =>
            {
                frames.extend(
                    self.log
                        .iter()
                        .skip(self.log.len() - (self.seq - n) as usize)
                        .map(|(_, f)| f.clone()),
                );
                None
            }
            _ => Some(self.messages[self.messages.len().saturating_sub(50)..].to_vec()),
        };
        frames.push(Frame::Ready {
            epoch: self.epoch.clone(),
            session: self.id.clone(),
            seq: self.seq,
            state: self.state.clone(),
            revision: self.revision,
            can_control: self.control,
            turn: self.turn.clone(),
            workspace: Some(self.workspace.clone()),
            snapshot,
        });
        Some((frames, self.events.subscribe()))
    }
    fn publish(&mut self, make: impl FnOnce(u64) -> Frame) {
        self.seq += 1;
        let frame = make(self.seq);
        let size = serde_json::to_vec(&frame).unwrap().len();
        self.bytes += size;
        self.log.push_back((size, frame.clone()));
        while self.bytes > 4 * 1024 * 1024 || self.log.len() > 4096 {
            self.bytes -= self.log.pop_front().unwrap().0;
        }
        let _ = self.events.send(frame);
    }
    pub fn upsert(&mut self, message: Message) {
        if let Some(m) = self.messages.iter_mut().find(|m| m.id == message.id) {
            *m = message.clone()
        } else {
            self.messages.push(message.clone())
        }
        self.publish(|seq| Frame::Upsert { seq, message });
    }
    pub fn append(&mut self, turn: &str, id: &str, text: &str) {
        if self.turn.as_deref() != Some(turn) || text.is_empty() {
            return;
        }
        if let Some(m) = self.messages.iter_mut().find(|m| m.id == id) {
            if m.turn != turn || m.role != Role::Assistant {
                return;
            }
            m.text.push_str(text);
        } else {
            self.messages.push(Message {
                id: id.into(),
                turn: turn.into(),
                role: Role::Assistant,
                source: Source::Agent,
                text: text.into(),
            });
        }
        self.publish(|seq| Frame::Append {
            seq,
            id: id.into(),
            turn: turn.into(),
            role: Role::Assistant,
            text: text.into(),
        });
    }
    pub fn transition(&mut self, turn: &str, state: State) {
        if self.turn.as_deref() != Some(turn) {
            return;
        }
        self.state = state.clone();
        if matches!(state, State::Idle | State::Failed) {
            self.turn = None
        }
        let revision = self.revision;
        self.publish(|seq| Frame::Turn {
            seq,
            turn: turn.into(),
            state,
            revision,
        });
    }
    pub fn start(&mut self, text: &str, source: Source) -> String {
        self.revision += 1;
        let turn = format!("t{}", self.revision);
        self.turn = Some(turn.clone());
        self.upsert(Message {
            id: format!("{turn}-user"),
            turn: turn.clone(),
            role: Role::User,
            source,
            text: text.into(),
        });
        self.transition(&turn, State::Running);
        turn
    }
    pub fn current(&self) -> (Option<&str>, &State) {
        (self.turn.as_deref(), &self.state)
    }
    // Caller rechecks the device capability immediately before dispatch.
    pub fn handle(
        &mut self,
        device: &str,
        req: Request,
        dispatch: impl FnOnce(Action<'_>) -> bool,
    ) -> Frame {
        let (id, epoch, session) = match &req {
            Request::Before { id } => {
                let Some(pos) = self.messages.iter().position(|m| m.id == *id) else {
                    return Frame::Error {
                        code: "expired".into(),
                    };
                };
                return Frame::History {
                    before: id.clone(),
                    messages: self.messages[pos.saturating_sub(50)..pos].to_vec(),
                };
            }
            Request::Status { id } => {
                return self
                    .results
                    .get(&(device.into(), id.clone()))
                    .map(|(_, f)| f.clone())
                    .unwrap_or(Frame::Ack {
                        id: id.clone(),
                        status: Status::Unknown,
                        turn: None,
                    });
            }
            Request::Send {
                id, epoch, session, ..
            }
            | Request::Cancel {
                id, epoch, session, ..
            } => (id, epoch, session),
            _ => {
                return Frame::Error {
                    code: "unsupported".into(),
                };
            }
        };
        let ack = |status, turn| Frame::Ack {
            id: id.clone(),
            status,
            turn,
        };
        if epoch != &self.epoch || session != &self.id {
            return ack(Status::Stale, None);
        }
        if id.is_empty() || id.len() > 128 {
            return ack(Status::Invalid, None);
        }
        let key = (device.to_owned(), id.clone());
        let hash = digest(&serde_json::to_string(&req).unwrap());
        if let Some((old, result)) = self.results.get(&key) {
            return if old == &hash {
                result.clone()
            } else {
                ack(Status::Conflict, None)
            };
        }
        if self.results.len() >= 16384 {
            return ack(Status::Unavailable, None);
        }
        let result = match &req {
            _ if !self.control => ack(Status::ReadOnly, None),
            Request::Send { text, .. } if text.trim().is_empty() || text.len() > 32768 => {
                ack(Status::Invalid, None)
            }
            Request::Send { .. } if self.turn.is_some() => ack(Status::Busy, None),
            Request::Send { revision, .. } if self.revision != *revision => {
                ack(Status::Stale, None)
            }
            Request::Send { text, .. } => {
                if dispatch(Action::Send(text)) {
                    ack(Status::Queued, Some(self.start(text, Source::Mobile)))
                } else {
                    ack(Status::Unavailable, None)
                }
            }
            Request::Cancel { turn, .. } if self.turn.as_ref() != Some(turn) => {
                ack(Status::Stale, None)
            }
            Request::Cancel { .. } if self.state == State::Stopping => ack(Status::Busy, None),
            Request::Cancel { turn, .. } => {
                if dispatch(Action::Cancel) {
                    self.transition(turn, State::Stopping);
                    ack(Status::Queued, Some(turn.clone()))
                } else {
                    ack(Status::Unavailable, None)
                }
            }
            _ => ack(Status::Invalid, None),
        };
        self.results.insert(key, (hash, result.clone()));
        result
    }
}
