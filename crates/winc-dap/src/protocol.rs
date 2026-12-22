//! 只借用消息头，传给应用的载荷拥有自己的数据。
use super::Json;
use winc_lsp::wire::Value;

/// 来自适配器或后台传输层的消息。保留未识别字段以支持适配器扩展。
#[derive(Debug, PartialEq)]
pub enum Message {
    /// 与请求对应的成功或失败结果。
    Response {
        /// 客户端的请求序号。
        request_seq: u32,
        /// 原请求名。
        command: String,
        /// 成功时为 body，失败时为错误描述。
        result: Result<Json, String>,
    },
    /// 适配器事件。
    Event {
        /// 事件名。
        event: String,
        /// 事件数据，未给出时为 null。
        body: Json,
    },
    /// 适配器向应用发出的请求。
    Request {
        /// 适配器序号，回复时原样使用。
        seq: u32,
        /// 请求名。
        command: String,
        /// 请求参数。
        arguments: Json,
    },
    /// 适配器自身的诊断输出。
    Stderr(String),
    /// 适配器已经退出或传输失败，这是会话的最后一条消息。
    Closed(String),
}

pub(super) fn decode(bytes: &[u8]) -> Option<Message> {
    let mut kind = None;
    let mut seq = None;
    let mut request_seq = None;
    let mut command = None;
    let mut event = None;
    let mut success = None;
    let mut message = None;
    let mut body = None;
    let mut arguments = None;
    Value::parse_fields(std::str::from_utf8(bytes).ok()?, |key, value| {
        match key.string().as_deref() {
            Some("type") => kind = value.string(),
            Some("seq") => seq = value.number(),
            Some("request_seq") => request_seq = value.number(),
            Some("command") => command = value.text(),
            Some("event") => event = value.text(),
            Some("success") => success = Some(value.0),
            Some("message") => message = value.text(),
            Some("body") => body = Some(value),
            Some("arguments") => arguments = Some(value),
            _ => (),
        }
    })?;
    let owned = |field: Option<Value<'_>>| field.map_or(Some(Json::Null), |v| Json::parse(v.0));
    match kind?.as_ref() {
        "response" => Some(Message::Response {
            request_seq: request_seq?,
            command: command?,
            result: match success? {
                "true" => Ok(owned(body)?),
                "false" => Err(body
                    .and_then(|v| v.field("error")?.field("format")?.text())
                    .or(message)
                    .unwrap_or_else(|| "DAP request failed".into())),
                _ => return None,
            },
        }),
        "request" => Some(Message::Request {
            seq: seq?,
            command: command?,
            arguments: owned(arguments)?,
        }),
        "event" => Some(Message::Event {
            event: event?,
            body: owned(body)?,
        }),
        _ => None,
    }
}

pub(super) fn request(seq: u32, command: String, arguments: Json) -> Json {
    Json::object([
        ("seq", Json::Number(seq.into())),
        ("type", Json::String("request".into())),
        ("command", Json::String(command)),
        ("arguments", arguments),
    ])
}

pub(super) fn reply(
    seq: u32,
    request_seq: u32,
    command: String,
    result: Result<Json, String>,
) -> Json {
    Json::object([
        ("seq", Json::Number(seq.into())),
        ("request_seq", Json::Number(request_seq.into())),
        ("type", Json::String("response".into())),
        ("command", Json::String(command)),
        ("success", Json::Bool(result.is_ok())),
        match result {
            Ok(body) => ("body", body),
            Err(error) => ("message", Json::String(error)),
        },
    ])
}
