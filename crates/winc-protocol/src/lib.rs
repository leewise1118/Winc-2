//! Shared Android/desktop wire format. No transport or application dependencies.
use serde::{Deserialize, Serialize};
pub const VERSION: u16 = 1;

macro_rules! wire {
    ($($item:item)*) => {$(
        #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
        $item
    )*};
}
wire! {
    #[serde(deny_unknown_fields)]
    pub struct Pair { pub key:String, pub device:String }
    pub struct Credentials { pub token:String }

    #[serde(tag="type",deny_unknown_fields)]
    pub enum Request {
        #[serde(rename="hello")]
        Hello { v:u16, epoch:Option<String>, after:Option<u64> },
        #[serde(rename="sessions.list")]
        Sessions,
        #[serde(rename="panel.list")]
        PanelList,
        #[serde(rename="panel.open")]
        PanelOpen { id:String,epoch:String,session:String,revision:u64,cwd:String,target:Option<String> },
        #[serde(rename="panel.decide")]
        PanelDecide { id:String,epoch:String,session:String,turn:String,row:usize,allow:bool },
        #[serde(rename="sessions.create")]
        Create { id:String, epoch:String, session:String, revision:u64 },
        #[serde(rename="messages.before")]
        Before { id:String },
        #[serde(rename="command.status")]
        Status { id:String },
        #[serde(rename="prompt.send")]
        Send { id:String, epoch:String, session:String, revision:u64, text:String },
        #[serde(rename="turn.cancel")]
        Cancel { id:String, epoch:String, session:String, turn:String },
        #[serde(rename="git.status")]
        GitStatus,
        #[serde(rename="git.log")]
        GitLog { page:u32 },
        #[serde(rename="diff.get")]
        Diff { id:String, version:String, group:Group, page:u32 },
    }
    #[serde(rename_all="snake_case")]
    pub enum Group { Staged, Unstaged, Untracked }
    #[serde(rename_all="snake_case")]
    pub enum State { Idle, Running, WaitingPermission, Stopping, Failed }
    #[serde(rename_all="snake_case")]
    pub enum Role { User, Assistant, Tool, Permission }
    #[serde(rename_all="snake_case")]
    pub enum Source { Desktop, Mobile, Agent }
    #[serde(rename_all="snake_case")]
    pub enum Status { Queued, Busy, Stale, ReadOnly, Invalid, Unknown, Conflict, Unavailable }

    pub struct Message {
        pub id:String, pub turn:String, pub role:Role, pub source:Source, pub text:String,
    }
    pub struct File {
        pub id:String, pub group:Group, pub name:String, pub change:String, pub image:Option<String>,
    }
    pub struct Commit { pub hash:String, pub subject:String, pub timestamp:i64 }
    pub struct Line { pub old:Option<u32>, pub new:Option<u32>, pub text:String }
    #[serde(tag="type")]
    pub enum Frame {
        #[serde(rename="sessions.list")]
        Sessions { entries: Vec<(String, Vec<(bool,String)>)> },
        #[serde(rename="panel.list")]
        PanelList { roots: Vec<String>, entries: Vec<(String,String,String,Vec<(bool,String)>)> },
        #[serde(rename="panel.permission")]
        PanelPermission {seq:u64,turn:String,row:usize,command:String,directory:String,once:bool},
        #[serde(rename="ready")]
        Ready { epoch:String, session:String, seq:u64, state:State, revision:u64,
            can_control:bool, turn:Option<String>, workspace:Option<String>, snapshot:Option<Vec<Message>> },
        #[serde(rename="ack")]
        Ack { id:String, status:Status, #[serde(skip_serializing_if="Option::is_none")] turn:Option<String> },
        #[serde(rename="message.upsert")]
        Upsert { seq:u64, message:Message },
        #[serde(rename="message.append")]
        Append { seq:u64, id:String, turn:String, role:Role, text:String },
        #[serde(rename="turn.state")]
        Turn { seq:u64, turn:String, state:State, revision:u64 },
        #[serde(rename="messages.page")]
        History { before:String, messages:Vec<Message> },
        #[serde(rename="git.status")]
        GitStatus { branch:String, version:String, files:Vec<File> },
        #[serde(rename="git.log")]
        GitLog { page:u32, commits:Vec<Commit> },
        #[serde(rename="diff.page")]
        Diff { id:String, version:String, page:u32, lines:Vec<Line>, more:bool },
        #[serde(rename="error")]
        Error { code:String },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn spec_vectors() {
        for line in include_str!("../v1.jsonl").lines() {
            let value: serde_json::Value = serde_json::from_str(line).unwrap();
            let result = match serde_json::from_str::<Request>(line) {
                Ok(request) => serde_json::to_value(request).unwrap(),
                Err(_) => {
                    serde_json::to_value(serde_json::from_str::<Frame>(line).unwrap()).unwrap()
                }
            };
            for (key, field) in value.as_object().unwrap() {
                assert_eq!(result.get(key), Some(field));
            }
        }
    }
    #[test]
    fn refuses_path_and_approval() {
        for json in [
            r#"{"type":"diff.get","id":"1","version":"a","group":"staged","page":0,"path":"C:/"}"#,
            r#"{"type":"permission.approve"}"#,
        ] {
            assert!(serde_json::from_str::<Request>(json).is_err());
        }
    }
}
