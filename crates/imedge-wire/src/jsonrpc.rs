//! The JSON-RPC 2.0 messages of the PHP nodes: a request, a notification, and a response with a
//! result or an error, each a JSON object with `"jsonrpc": "2.0"`. A message may carry members
//! beyond those of JSON-RPC, its extra properties; `target` is the one the nodes act on.

use std::fmt;

use serde_json::{Map, Value};

/// The version every message names.
pub const VERSION: &str = "2.0";

/// The members JSON-RPC defines, which no extra property may take.
pub const WELL_KNOWN: [&str; 7] = [
    "jsonrpc", "method", "id", "params", "result", "code", "error",
];

/// The extra property that names the node a request or notification is meant for, by its UUID.
/// A node that is not the target passes the message on, or answers [`NO_SUCH_TARGET`].
pub const TARGET: &str = "target";

/// The JSON could not be parsed.
pub const PARSE_ERROR: i64 = -32700;
/// The JSON is no valid message.
pub const INVALID_REQUEST: i64 = -32600;
/// The receiver offers no such method.
pub const METHOD_NOT_FOUND: i64 = -32601;
/// The parameters do not fit the method. The PHP nodes send `32602`, without the sign.
pub const INVALID_PARAMS: i64 = -32602;
/// The method failed. The PHP nodes send `32603`, without the sign.
pub const INTERNAL_ERROR: i64 = -32603;
/// The target names no node the receiver is or reaches.
pub const NO_SUCH_TARGET: i64 = -32004;
/// The call would send a stored credential to an address outside the networks the operator
/// allows the node. The node's own code, in the range JSON-RPC 2.0 leaves to the implementation,
/// which the PHP jsonrpc library passes on unchanged; a PHP node has no such networks and never
/// sends it.
pub const ADDRESS_NOT_ALLOWED: i64 = -32006;

/// The code of a failed method as the PHP nodes send it, on the local socket and over the peer
/// link: [`INTERNAL_ERROR`], but positive, since the PHP jsonrpc library, which Icinga Web 2 and
/// the PHP hub read answers with, refuses -32603 (the maintainer, 2026-11-24;
/// `docs/backlog/php-error-codes-on-the-wire.md`).
///
/// LICENSE-PENDING(im-edge/node@65f829b): interface — the error code of a failed method.
pub const METHOD_FAILED: i64 = 32603;
/// Redis's error for a stream position it cannot read, which the PHP node passes on with
/// [`METHOD_FAILED`].
pub const INVALID_POSITION: &str = "ERR Invalid stream ID specified as stream command argument";

/// A call that expects a response.
#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    /// A string, a number, or a boolean, unique among the sender's pending requests.
    pub id: Value,
    pub method: String,
    /// An object of named parameters, an array of positional ones, or null.
    pub params: Value,
    pub extra: Map<String, Value>,
}

/// A call that expects no response.
#[derive(Debug, Clone, PartialEq)]
pub struct Notification {
    pub method: String,
    pub params: Value,
    pub extra: Map<String, Value>,
}

/// The error of a response.
#[derive(Debug, Clone, PartialEq)]
pub struct Error {
    pub code: i64,
    pub message: String,
    pub data: Option<Value>,
}

/// The answer to a request, carrying its id.
#[derive(Debug, Clone, PartialEq)]
pub struct Response {
    /// The id of the request; null in an error response to a request whose id was not readable.
    pub id: Value,
    pub outcome: Result<Value, Error>,
    pub extra: Map<String, Value>,
    /// The order of the members of an object result, where the node answers one whose order
    /// matters, as a PHP array keeps the order of its keys; an object of serde_json keeps its
    /// keys sorted. Only [`Request::answer_ordered`] sets it, never the parse of a message.
    pub order: Option<Vec<String>>,
}

/// One message of the wire.
#[derive(Debug, Clone, PartialEq)]
pub enum Message {
    Request(Request),
    Notification(Notification),
    Response(Response),
}

/// Why a payload is no message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProtocolError {
    /// The code a receiver answers it with: [`PARSE_ERROR`] or [`INVALID_REQUEST`].
    pub code: i64,
    pub reason: String,
}

impl fmt::Display for ProtocolError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ({})", self.reason, self.code)
    }
}

impl std::error::Error for ProtocolError {}

fn invalid(reason: impl Into<String>) -> ProtocolError {
    ProtocolError {
        code: INVALID_REQUEST,
        reason: reason.into(),
    }
}

impl Message {
    /// Reads a message from the payload of a frame.
    ///
    /// # Errors
    /// When the payload is no JSON, or no message of the forms of this module.
    pub fn parse(payload: &[u8]) -> Result<Self, ProtocolError> {
        let value: Value = serde_json::from_slice(payload).map_err(|e| ProtocolError {
            code: PARSE_ERROR,
            reason: e.to_string(),
        })?;
        Self::from_value(value)
    }

    /// Reads a message from a JSON value.
    ///
    /// # Errors
    /// When the value is no message of the forms of this module.
    pub fn from_value(value: Value) -> Result<Self, ProtocolError> {
        let Value::Object(mut object) = value else {
            return Err(invalid("a message is a JSON object"));
        };
        if object.remove("jsonrpc") != Some(Value::String(VERSION.to_owned())) {
            return Err(invalid("a message names jsonrpc 2.0"));
        }
        let has_id = object.contains_key("id");
        let id = object.remove("id").unwrap_or(Value::Null);
        if matches!(id, Value::Array(_) | Value::Object(_)) {
            return Err(invalid("an id is a string, a number, or a boolean"));
        }
        let error = object.remove("error");
        let message = if let Some(method) = object.remove("method") {
            let Value::String(method) = method else {
                return Err(invalid("a method is a string"));
            };
            let params = object.remove("params").unwrap_or(Value::Null);
            if !matches!(params, Value::Null | Value::Object(_) | Value::Array(_)) {
                return Err(invalid("params are an object, an array, or null"));
            }
            if id.is_null() {
                Self::Notification(Notification {
                    method,
                    params,
                    extra: Map::new(),
                })
            } else {
                Self::Request(Request {
                    id,
                    method,
                    params,
                    extra: Map::new(),
                })
            }
        } else if !has_id {
            return Err(invalid("a response has an id"));
        } else {
            let outcome = match error {
                Some(Value::Object(error)) => Err(error_of(&error)?),
                Some(Value::Null) | None => Ok(object
                    .remove("result")
                    .ok_or_else(|| invalid("a response has a result or an error"))?),
                Some(_) => return Err(invalid("an error is an object")),
            };
            Self::Response(Response {
                id,
                outcome,
                extra: Map::new(),
                order: None,
            })
        };
        if let Some(name) = WELL_KNOWN.iter().find(|n| object.contains_key(**n)) {
            return Err(invalid(format!("'{name}' cannot be an extra property")));
        }
        Ok(message.with_extra(object))
    }

    fn with_extra(mut self, extra: Map<String, Value>) -> Self {
        match &mut self {
            Self::Request(r) => r.extra = extra,
            Self::Notification(n) => n.extra = extra,
            Self::Response(r) => r.extra = extra,
        }
        self
    }

    /// The message as a JSON value. A request and a notification always carry `params`, null
    /// where there are none, as the PHP nodes send them.
    pub fn to_value(&self) -> Value {
        let mut object = Map::new();
        object.insert("jsonrpc".into(), VERSION.into());
        let extra = match self {
            Self::Request(Request {
                id,
                method,
                params,
                extra,
            }) => {
                object.insert("id".into(), id.clone());
                object.insert("method".into(), method.clone().into());
                object.insert("params".into(), params.clone());
                extra
            }
            Self::Notification(Notification {
                method,
                params,
                extra,
            }) => {
                object.insert("method".into(), method.clone().into());
                object.insert("params".into(), params.clone());
                extra
            }
            Self::Response(Response {
                id, outcome, extra, ..
            }) => {
                match outcome {
                    Ok(result) => {
                        if !id.is_null() {
                            object.insert("id".into(), id.clone());
                        }
                        object.insert("result".into(), result.clone());
                    }
                    Err(error) => {
                        object.insert("id".into(), id.clone());
                        object.insert("error".into(), error.to_value());
                    }
                }
                extra
            }
        };
        for (key, value) in extra {
            object.entry(key.clone()).or_insert_with(|| value.clone());
        }
        Value::Object(object)
    }

    /// The message as the payload of a frame, an object result of a response that names its
    /// order with its members in that order.
    pub fn to_bytes(&self) -> Vec<u8> {
        let value = self.to_value();
        let order = match self {
            Self::Response(Response {
                order: Some(order),
                outcome: Ok(Value::Object(_)),
                ..
            }) => order,
            _ => return value.to_string().into_bytes(),
        };
        let Value::Object(object) = value else {
            unreachable!("a message is an object")
        };
        let mut out = String::from("{");
        for (i, (key, member)) in object.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            out.push_str(&Value::from(key.as_str()).to_string());
            out.push(':');
            match member {
                Value::Object(result) if key == "result" => write_ordered(result, order, &mut out),
                other => out.push_str(&other.to_string()),
            }
        }
        out.push('}');
        out.into_bytes()
    }

    /// The target of a request or notification, if it names one.
    pub fn target(&self) -> Option<&str> {
        match self {
            Self::Request(Request { extra, .. })
            | Self::Notification(Notification { extra, .. }) => {
                extra.get(TARGET).and_then(Value::as_str)
            }
            Self::Response(_) => None,
        }
    }
}

/// Writes `object` with the members `order` names first, in that order, then any other in the
/// order of its keys.
fn write_ordered(object: &Map<String, Value>, order: &[String], out: &mut String) {
    let named = order.iter().filter(|key| object.contains_key(*key));
    let rest = object.keys().filter(|key| !order.contains(key));
    out.push('{');
    for (i, key) in named.chain(rest).enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str(&Value::from(key.as_str()).to_string());
        out.push(':');
        out.push_str(&object[key].to_string());
    }
    out.push('}');
}

fn error_of(error: &Map<String, Value>) -> Result<Error, ProtocolError> {
    let code = error
        .get("code")
        .and_then(Value::as_i64)
        .ok_or_else(|| invalid("an error has an integer code"))?;
    let message = match error.get("message") {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(text)) => text.clone(),
        Some(_) => return Err(invalid("an error message is a string")),
    };
    Ok(Error {
        code,
        message,
        data: error.get("data").filter(|d| !d.is_null()).cloned(),
    })
}

impl Error {
    /// The error as the JSON object of a response; `data` only where there is some.
    pub fn to_value(&self) -> Value {
        let mut object = Map::new();
        object.insert("code".into(), self.code.into());
        object.insert("message".into(), self.message.clone().into());
        if let Some(data) = &self.data {
            object.insert("data".into(), data.clone());
        }
        Value::Object(object)
    }
}

impl Request {
    /// A request without extra properties.
    pub fn new(id: impl Into<Value>, method: &str, params: Value) -> Self {
        Self {
            id: id.into(),
            method: method.to_owned(),
            params,
            extra: Map::new(),
        }
    }

    /// The result answering this request.
    pub fn answer(&self, result: Value) -> Response {
        Response {
            id: self.id.clone(),
            outcome: Ok(result),
            extra: Map::new(),
            order: None,
        }
    }

    /// The object of `members` answering this request, written with its members in their order;
    /// of a key given twice the last value counts, at the place of the first.
    pub fn answer_ordered(&self, members: Vec<(String, Value)>) -> Response {
        let mut order: Vec<String> = Vec::with_capacity(members.len());
        let mut result = Map::new();
        for (key, value) in members {
            if !result.contains_key(&key) {
                order.push(key.clone());
            }
            result.insert(key, value);
        }
        Response {
            order: Some(order),
            ..self.answer(Value::Object(result))
        }
    }

    /// The error answering this request.
    pub fn fail(&self, code: i64, message: &str) -> Response {
        Response {
            id: self.id.clone(),
            outcome: Err(Error {
                code,
                message: message.to_owned(),
                data: None,
            }),
            extra: Map::new(),
            order: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn parse(value: Value) -> Result<Message, ProtocolError> {
        Message::parse(value.to_string().as_bytes())
    }

    #[test]
    fn reads_a_request_with_a_target() {
        let message = parse(json!({"jsonrpc": "2.0", "id": 7, "method": "node.getName",
                                   "params": null, "target": "6f1e0b3c-2d6a-4f0e-9a51-7c1d1b0e5a10"}))
        .unwrap();
        assert_eq!(
            message.target(),
            Some("6f1e0b3c-2d6a-4f0e-9a51-7c1d1b0e5a10")
        );
        let Message::Request(request) = &message else {
            panic!("{message:?}")
        };
        assert_eq!(
            (request.id.clone(), request.method.as_str()),
            (json!(7), "node.getName")
        );
        assert_eq!(
            parse(message.to_value()).unwrap(),
            message,
            "it writes what it reads"
        );
    }

    #[test]
    fn tells_a_notification_by_a_missing_or_null_id() {
        for value in [
            json!({"jsonrpc": "2.0", "method": "logger.log", "params": {"level": "info"}}),
            json!({"jsonrpc": "2.0", "id": null, "method": "logger.log", "params": []}),
        ] {
            assert!(matches!(parse(value), Ok(Message::Notification(_))));
        }
    }

    #[test]
    fn reads_results_and_errors() {
        let ok = parse(json!({"jsonrpc": "2.0", "id": "a", "result": null})).unwrap();
        assert!(matches!(
            ok,
            Message::Response(Response {
                outcome: Ok(Value::Null),
                ..
            })
        ));
        let failed = parse(json!({"jsonrpc": "2.0", "id": null,
                                  "error": {"code": 32603, "message": "x"}}))
        .unwrap();
        let Message::Response(Response {
            outcome: Err(error),
            ..
        }) = failed
        else {
            panic!()
        };
        assert_eq!((error.code, error.message.as_str()), (32603, "x"));
    }

    #[test]
    fn writes_params_null_and_leaves_out_a_null_id_of_a_result() {
        let request = Message::Request(Request::new(3, "node.getName", Value::Null));
        assert_eq!(
            request.to_value(),
            json!({"jsonrpc": "2.0", "id": 3, "method": "node.getName", "params": null})
        );
        let Message::Request(r) = &request else {
            unreachable!()
        };
        let failed = Message::Response(r.fail(METHOD_NOT_FOUND, "no"));
        assert_eq!(
            failed.to_value(),
            json!({"jsonrpc": "2.0", "id": 3,
                                             "error": {"code": -32601, "message": "no"}})
        );
        let anonymous = Message::Response(Response {
            id: Value::Null,
            outcome: Ok(json!(1)),
            extra: Map::new(),
            order: None,
        });
        assert_eq!(anonymous.to_value(), json!({"jsonrpc": "2.0", "result": 1}));
    }

    #[test]
    fn refuses_what_is_no_message() {
        assert_eq!(Message::parse(b"{").unwrap_err().code, PARSE_ERROR);
        for value in [
            json!([]),
            json!({"id": 1, "method": "m"}),
            json!({"jsonrpc": "1.0", "id": 1, "method": "m"}),
            json!({"jsonrpc": "2.0", "id": [1], "method": "m"}),
            json!({"jsonrpc": "2.0", "id": 1, "method": 5}),
            json!({"jsonrpc": "2.0", "id": 1, "method": "m", "params": 3}),
            json!({"jsonrpc": "2.0", "result": 1}),
            json!({"jsonrpc": "2.0", "id": 1}),
            json!({"jsonrpc": "2.0", "id": 1, "error": {"message": "no code"}}),
            json!({"jsonrpc": "2.0", "id": 1, "method": "m", "result": 1}),
            json!({"jsonrpc": "2.0", "id": 1, "result": 1, "code": 2}),
        ] {
            assert_eq!(
                parse(value.clone()).map_err(|e| e.code),
                Err(INVALID_REQUEST),
                "{value}"
            );
        }
    }

    #[test]
    fn an_ordered_result_is_written_in_its_order() {
        let response = Request::new(1, "node.getDbStream", Value::Null).answer_ordered(vec![
            ("5-10".into(), json!({"b": 1, "a": [2]})),
            ("5-2".into(), json!(null)),
        ]);
        let text = String::from_utf8(Message::Response(response).to_bytes()).unwrap();
        assert_eq!(
            text,
            r#"{"id":1,"jsonrpc":"2.0","result":{"5-10":{"a":[2],"b":1},"5-2":null}}"#
        );
    }

    #[test]
    fn a_parsed_message_is_written_as_it_came_whatever_its_keys() {
        // A relayed answer whose result, as that of an earlier marker of order, holds pairs.
        let text = r#"{"id":1,"jsonrpc":"2.0","result":{"\u0000ordered":[["a",1],["a",2],"x"]},
            "relayed":{"\u0000ordered":[["b",1]]}}"#;
        let message = Message::parse(text.as_bytes()).unwrap();
        let written = Message::parse(&message.to_bytes()).unwrap();
        assert_eq!(written, message);
        let value: Value = serde_json::from_slice(&message.to_bytes()).unwrap();
        assert_eq!(value, serde_json::from_str::<Value>(text).unwrap());
    }
}
