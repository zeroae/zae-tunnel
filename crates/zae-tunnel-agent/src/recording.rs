//! Recordings of what crosses between the agent and AWS's services, and a broker, with every secret
//! left out before anything is written.
//!
//! A recording is a file of JSON, a line for each thing that crossed, in order:
//!
//! - `{"exchange":1,"host":"ssm.us-east-1.amazonaws.com","request":{..}}`: what the
//!   agent asked, and where
//! - `{"exchange":1,"answer":{..}}`: what it was answered
//! - `{"exchange":2,"agent":{..}}` and `{"exchange":2,"service":{..}}`: a frame that
//!   an end sent over the WebSocket that an exchange opened
//! - `{"exchange":2,"closed":"service"}`: the end that closed it
//!
//! The end named `service` is AWS's service, the other end of the agent's WebSocket, and
//! not a service of a tunnel: every recording of a live run names it so.
//!
//! What is kept is what is known not to be a secret: the names of headers and of
//! fields, numbers that are too short to be an account or a time, and the values of the
//! few fields listed here, which are the protocol's own words. In place of any other
//! value is its name, as in `"InstanceId":"<InstanceId>"`. So keys, tokens, codes,
//! signatures, accounts, addresses, names of hosts and of people, and whatever field a
//! later release of AWS's adds, are in no recording.

use std::{
    fs::File,
    io::{self, Write},
    path::Path,
    sync::{Arc, Mutex, PoisonError},
};

use http::{HeaderMap, Request, Response};
use serde_json::{Map, Value, json};
use zae_tunnel_core::session::{Frame, Received};

/// The fields whose texts are the protocol's own words.
const WORDS: [&str; 18] = [
    "__type",
    "AgentName",
    "AgentStatus",
    "AcknowledgedMessageType",
    "FinalTaskStatus",
    "MessageSchemaVersion",
    "MessageType",
    "NewPublicKeyType",
    "PublicKeyType",
    "SSMConnectionChannel",
    "SessionState",
    "Topic",
    "crv",
    "error",
    "kty",
    "protocols",
    "schemaVersion",
    "sessionType",
];

/// The type of what a session's streams carry, of which nothing is kept but how much it
/// is.
const OUTPUT: u32 = 1;

/// The headers whose values are.
const HEADERS: [&str; 5] = [
    "connection",
    "content-type",
    "sec-websocket-version",
    "upgrade",
    "x-amz-target",
];

/// An end of an exchange.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum End {
    Agent,
    /// AWS's service.
    Service,
}

impl End {
    fn name(self) -> &'static str {
        match self {
            End::Agent => "agent",
            End::Service => "service",
        }
    }
}

/// What writes a recording.
#[derive(Clone)]
pub struct Recorder(Arc<Mutex<Inner>>);

struct Inner {
    file: File,
    exchanges: u64,
}

/// One request and all that came of it.
pub(crate) struct Exchange {
    recorder: Recorder,
    number: u64,
}

impl Recorder {
    /// Makes the file of a recording, which is none that is there already.
    pub fn create(file: &Path) -> io::Result<Recorder> {
        let mut options = File::options();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        Ok(Recorder(Arc::new(Mutex::new(Inner {
            file: options.open(file)?,
            exchanges: 0,
        }))))
    }

    pub(crate) fn request(&self, request: &Request<Vec<u8>>) -> Exchange {
        let number = {
            let mut inner = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            inner.exchanges += 1;
            inner.exchanges
        };
        let exchange = Exchange {
            recorder: self.clone(),
            number,
        };
        let host = request.uri().host().map(self::host);
        exchange.line(json!({"host": host, "request": self::request(request)}));
        exchange
    }
}

impl Exchange {
    pub(crate) fn answer(&self, answer: &Response<Vec<u8>>) {
        self.line(json!({"answer": self::answer(answer)}));
    }

    pub(crate) fn frame(&self, by: End, frame: &Frame) {
        self.line(json!({by.name(): self::frame(frame)}));
    }

    pub(crate) fn closed(&self, by: End) {
        self.line(json!({"closed": by.name()}));
    }

    fn line(&self, mut line: Value) {
        line["exchange"] = json!(self.number);
        let mut inner = self
            .recorder
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        // A recording that cannot be written does not stop a tunnel.
        let _ = writeln!(inner.file, "{line}");
    }
}

/// What is kept of the name of a host: that of a service of AWS's, and no other. A
/// broker's is the name of somebody's API, or a domain of theirs.
pub fn host(host: &str) -> &str {
    let service = ["ssm.", "ssmmessages."].iter();
    let mut region = service.filter_map(|it| host.strip_prefix(it)?.strip_suffix(".amazonaws.com"));
    match region.next() {
        Some(region) if !region.contains('.') => host,
        _ => "<host>",
    }
}

/// What is kept of a request.
pub fn request(request: &Request<Vec<u8>>) -> Value {
    let uri = request.uri();
    let mut path: Vec<_> = uri.path().split('/').collect();
    if let ["", "v1", channel, id] = &mut path[..] {
        *id = match *channel {
            "control-channel" => "<InstanceId>",
            _ => "<SessionId>",
        };
    }
    let mut kept = json!({
        "method": request.method().as_str(),
        "path": path.join("/"),
        "headers": headers(request.headers()),
    });
    if let Some(query) = uri.query() {
        kept["query"] = json!(query);
    }
    if !request.body().is_empty() {
        kept["body"] = body(request.body());
    }
    kept
}

/// What is kept of an answer.
pub fn answer(answer: &Response<Vec<u8>>) -> Value {
    let mut kept = json!({"status": answer.status().as_u16()});
    if let Some(kind) = answer.headers().get("content-type") {
        kept["content-type"] = json!(String::from_utf8_lossy(kind.as_bytes()));
    }
    if !answer.body().is_empty() {
        kept["body"] = body(answer.body());
    }
    kept
}

/// What is kept of a frame.
pub fn frame(frame: &Frame) -> Value {
    match frame {
        Frame::Text(text) => json!({"text": body(text.as_bytes())}),
        Frame::Binary(bytes) => match Received::decode(bytes.clone()) {
            Some(message) => json!({
                "type": message.kind(),
                "sequence": message.sequence(),
                "flags": message.flags(),
                "payload_type": message.payload_type(),
                "payload": match message.payload_type() {
                    OUTPUT => json!(length(&message.payload)),
                    _ => body(&message.payload),
                },
            }),
            None => json!({"unreadable": bytes.len()}),
        },
    }
}

fn headers(headers: &HeaderMap) -> Value {
    let mut kept = Map::new();
    for (name, value) in headers {
        let value = String::from_utf8_lossy(value.as_bytes());
        let value = match name.as_str() {
            "authorization" => authorization(&value),
            name if HEADERS.contains(&name) => value.into_owned(),
            name => format!("<{name}>"),
        };
        kept.insert(name.to_string(), json!(value));
    }
    Value::Object(kept)
}

/// The header of a signature, without whose it is and what it is.
fn authorization(value: &str) -> String {
    let Some((algorithm, parts)) = value.split_once(' ') else {
        return "<authorization>".into();
    };
    let parts = parts.split(", ").map(|part| match part.split_once('=') {
        Some(("Credential", scope)) => {
            // Whose it is, the date, the region, the service and the version.
            let scope: Vec<_> = scope.split('/').skip(2).collect();
            format!("Credential=<Credential>/<Date>/{}", scope.join("/"))
        }
        Some(("SignedHeaders", names)) => format!("SignedHeaders={names}"),
        Some(("SignedHeaderValues", pairs)) => {
            let names = pairs.split(';').filter_map(|pair| pair.split_once('='));
            let names: Vec<_> = names.map(|(name, _)| format!("{name}=<{name}>")).collect();
            format!("SignedHeaderValues={}", names.join(";"))
        }
        Some((name, _)) => format!("{name}=<{name}>"),
        None => "<..>".into(),
    });
    format!("{algorithm} {}", parts.collect::<Vec<_>>().join(", "))
}

/// What is kept of a text in JSON or in XML.
fn body(bytes: &[u8]) -> Value {
    if let Ok(value) = serde_json::from_slice::<Value>(bytes)
        && (value.is_object() || value.is_array())
    {
        return value_of("value", value);
    }
    let text = String::from_utf8_lossy(bytes);
    match text.contains('<') {
        true => json!(xml(&text)),
        false => json!(length(bytes)),
    }
}

/// What is kept of bytes that are not looked into.
fn length(bytes: &[u8]) -> String {
    format!("<{} bytes>", bytes.len())
}

/// What is kept of a value that has a name.
fn value_of(name: &str, value: Value) -> Value {
    match value {
        Value::Object(fields) => {
            let kept = |(name, value): (String, Value)| {
                let value = value_of(&name, value);
                (name, value)
            };
            Value::Object(fields.into_iter().map(kept).collect())
        }
        Value::Array(values) => {
            let kept = values.into_iter().map(|value| value_of(name, value));
            Value::Array(kept.collect())
        }
        Value::String(text) => json!(text_of(name, text)),
        // An account has twelve digits, and a time ten.
        Value::Number(number) if number.as_f64().is_none_or(|it| it.abs() >= 1e8) => {
            json!(format!("<{name}>"))
        }
        other => other,
    }
}

fn text_of(name: &str, text: String) -> String {
    if text.is_empty() || WORDS.contains(&name) {
        return text;
    }
    // A document inside a document.
    if name == "content"
        && let Ok(value @ Value::Object(_)) = serde_json::from_str(&text)
    {
        return value_of(name, value).to_string();
    }
    if matches!(name, "message" | "Message") {
        return plain(&text);
    }
    format!("<{name}>")
}

/// What is kept of a text in XML: its elements, and the words of its message.
fn xml(text: &str) -> String {
    let mut kept = String::new();
    let mut name = "";
    for (at, piece) in text.split('<').enumerate() {
        let content = match (at, piece.split_once('>')) {
            (1.., Some((tag, content))) => {
                name = tag.split(' ').next().unwrap_or_default();
                kept.push_str(&format!("<{name}>"));
                content
            }
            _ => piece,
        };
        kept.push_str(&match name {
            _ if content.trim().is_empty() => String::new(),
            "MessageSchemaVersion" => content.to_owned(),
            "message" | "Message" => plain(content),
            "" => plain(content),
            name => format!("({})", name.trim_start_matches('/')),
        });
    }
    kept
}

/// The words of a message that nothing in particular is named by.
fn plain(text: &str) -> String {
    let words = text.split(' ').map(|word| {
        let core = word.trim_matches(|c: char| ".,:;!?'\"()".contains(c));
        let is_word = core.len() <= 30 && core.bytes().all(|byte| byte.is_ascii_alphabetic());
        if is_word { word } else { "<..>" }
    });
    words.collect::<Vec<_>>().join(" ")
}
