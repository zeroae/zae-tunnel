//! The control channel: the WebSocket over which AWS's service tells an agent what is
//! asked of it, and over which the agent takes no session's bytes. Its messages are
//! framed as a session's are.

use std::collections::BTreeMap;

use bytes::Bytes;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    UnixMillis,
    session::{
        Frame, Received,
        id::Id,
        json,
        message::{self, Message, payload},
    },
};

/// What the service says on a control channel.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Event {
    /// Somebody started a session to this node.
    Started {
        session_id: String,
        /// The kind of session its document asks for, as `Port`.
        session_type: String,
        /// The texts that its document has for the session, as of a port.
        properties: BTreeMap<String, String>,
    },
    /// A session of this node is closed.
    Closed { session_id: String },
    /// Something else, which is of this kind.
    Other(String),
}

impl Event {
    /// Reads a message of the WebSocket. `None` for one that cannot be read.
    pub fn read(message: Bytes) -> Option<Event> {
        let message = Received::decode(message)?;
        match message.kind() {
            message::INTERACTIVE_SHELL => {
                let task: Task = serde_json::from_slice(&message.payload).ok()?;
                // A document inside a document, as text.
                let started: Started = serde_json::from_str(&task.content).ok()?;
                let document = started.document_content;
                Some(Event::Started {
                    session_id: started.session_id,
                    session_type: document.session_type,
                    properties: texts(document.properties),
                })
            }
            message::CHANNEL_CLOSED => {
                let closed: Closed = serde_json::from_slice(&message.payload).ok()?;
                let session_id = closed.session_id;
                Some(Event::Closed { session_id })
            }
            kind => Some(Event::Other(kind.to_owned())),
        }
    }
}

/// The first frame of a control channel.
pub fn open(
    token: &str,
    agent_version: &str,
    platform: &str,
    random: &mut impl FnMut(&mut [u8]),
) -> Frame {
    Frame::Text(json::write(&OpenControlChannel {
        message_schema_version: "1.0",
        request_id: Id::new(random).to_string(),
        token_value: token,
        agent_version,
        platform_type: platform,
    }))
}

/// Says that a session is not served, as AWS's agent says that one failed. It is not
/// what ends the session: [`Refusal`](crate::session::Refusal) does.
pub fn failed(
    now: UnixMillis,
    instance_id: &str,
    session_id: &str,
    reason: &str,
    random: &mut impl FnMut(&mut [u8]),
) -> Frame {
    let complete = json::write(&TaskComplete {
        schema_version: 1,
        task_id: session_id,
        topic: message::AGENT_TASK_COMPLETE,
        final_task_status: "Failed",
        is_routing_failure: false,
        aws_account_id: "",
        instance_id,
        output: reason,
        s3_bucket: "",
        s3_url_suffix: "",
        cwl_group: "",
        cwl_stream: "",
        retry_number: 0,
    });
    let message = Message {
        kind: message::AGENT_TASK_COMPLETE,
        date: now.get(),
        sequence: 0,
        flags: 0,
        id: Id::new(random),
        payload_type: payload::NONE,
        payload: complete.as_bytes(),
    };
    Frame::Binary(message.encode())
}

/// What is read of a session's start. Its fields' names begin in lower case.
#[derive(Deserialize)]
struct Task {
    content: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Started {
    session_id: String,
    document_content: Document,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Document {
    session_type: String,
    #[serde(default)]
    properties: Value,
}

fn texts(properties: Value) -> BTreeMap<String, String> {
    let Value::Object(properties) = properties else {
        return BTreeMap::new();
    };
    let text = |(name, value)| match value {
        Value::String(text) => Some((name, text)),
        _ => None,
    };
    properties.into_iter().filter_map(text).collect()
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Closed {
    session_id: String,
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct OpenControlChannel<'a> {
    message_schema_version: &'a str,
    request_id: String,
    token_value: &'a str,
    agent_version: &'a str,
    platform_type: &'a str,
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct TaskComplete<'a> {
    schema_version: u32,
    task_id: &'a str,
    topic: &'a str,
    final_task_status: &'a str,
    is_routing_failure: bool,
    aws_account_id: &'a str,
    instance_id: &'a str,
    output: &'a str,
    s3_bucket: &'a str,
    s3_url_suffix: &'a str,
    cwl_group: &'a str,
    cwl_stream: &'a str,
    retry_number: u32,
}
