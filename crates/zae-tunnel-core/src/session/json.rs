//! The JSON that AWS's client and agent send. The order of the fields is theirs.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub(crate) fn write(value: &impl Serialize) -> String {
    let mut json = serde_json::to_string(value).expect("every value here has a JSON form");
    // Go's encoder escapes these, which appear in JSON only inside a string.
    for (plain, escaped) in [
        ('<', "\\u003c"),
        ('>', "\\u003e"),
        ('&', "\\u0026"),
        ('\u{2028}', "\\u2028"),
        ('\u{2029}', "\\u2029"),
    ] {
        if json.contains(plain) {
            json = json.replace(plain, escaped);
        }
    }
    json
}

/// The first frame of a connection, which is text.
#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct OpenDataChannel<'a> {
    pub(crate) message_schema_version: &'a str,
    pub(crate) request_id: String,
    pub(crate) token_value: &'a str,
    /// The agent's only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) client_instance_id: Option<&'a str>,
    pub(crate) client_id: String,
    /// The client's only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) client_version: Option<&'a str>,
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct AgentSessionState<'a> {
    pub(crate) schema_version: u32,
    pub(crate) session_state: &'a str,
    pub(crate) session_id: &'a str,
}

#[derive(Serialize)]
pub(crate) struct Acknowledge<'a> {
    #[serde(rename = "AcknowledgedMessageType")]
    pub(crate) kind: &'a str,
    #[serde(rename = "AcknowledgedMessageId")]
    pub(crate) id: String,
    #[serde(rename = "AcknowledgedMessageSequenceNumber")]
    pub(crate) sequence: i64,
    #[serde(rename = "IsSequentialMessage")]
    pub(crate) sequential: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct HandshakeRequest<'a> {
    pub(crate) agent_version: &'a str,
    pub(crate) requested_client_actions: [RequestedClientAction<'a>; 1],
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct RequestedClientAction<'a> {
    pub(crate) action_type: &'a str,
    pub(crate) action_parameters: SessionType<'a>,
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct SessionType<'a> {
    pub(crate) session_type: &'a str,
    pub(crate) properties: &'a BTreeMap<String, String>,
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct HandshakeResponse<'a> {
    pub(crate) client_version: &'a str,
    pub(crate) processed_client_actions: Vec<ProcessedClientAction>,
    /// `null` when there are none.
    pub(crate) errors: Option<Vec<String>>,
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct ProcessedClientAction {
    pub(crate) action_type: String,
    pub(crate) action_status: u32,
    pub(crate) action_result: (),
    pub(crate) error: String,
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct HandshakeComplete<'a> {
    /// In nanoseconds.
    pub(crate) handshake_time_to_complete: u64,
    pub(crate) customer_message: &'a str,
}

/// What is read of a handshake's request.
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct ReceivedRequest {
    pub(crate) agent_version: String,
    pub(crate) requested_client_actions: Vec<ReceivedAction>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct ReceivedAction {
    pub(crate) action_type: String,
    pub(crate) action_parameters: Option<ReceivedParameters>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct ReceivedParameters {
    /// Only the action `SessionType` has it.
    #[serde(default)]
    pub(crate) session_type: String,
    /// Of any form: what is not as it should be is as good as not there.
    #[serde(default)]
    pub(crate) properties: serde_json::Value,
}

impl ReceivedAction {
    pub(crate) fn is_session_type(&self) -> bool {
        self.action_type == "SessionType"
    }

    /// What the session's document says the port is for.
    pub(crate) fn port_type(&self) -> Option<&str> {
        let parameters = self.action_parameters.as_ref()?;
        parameters.properties.get("type")?.as_str()
    }

    /// Why a client does not do it, in the words of AWS's client.
    pub(crate) fn refused(&self) -> Option<String> {
        if !self.is_session_type() {
            return Some(format!("Unsupported action {}", self.action_type));
        }
        let parameters = self.action_parameters.as_ref();
        let session_type = parameters.map_or("", |parameters| &parameters.session_type);
        (session_type != "Port").then(|| format!("Unknown session type {session_type}"))
    }
}

/// What is read of a handshake's response.
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct ReceivedResponse {
    pub(crate) client_version: String,
    pub(crate) processed_client_actions: Vec<ReceivedResult>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct ReceivedResult {
    pub(crate) action_status: u32,
    #[serde(default)]
    pub(crate) error: String,
}

/// What is read of a `channel_closed` message.
#[derive(Default, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub(crate) struct ReceivedClose {
    pub(crate) output: String,
}

/// What is read of an `acknowledge` message.
#[derive(Deserialize)]
pub(crate) struct ReceivedAcknowledge {
    #[serde(rename = "AcknowledgedMessageType")]
    pub(crate) kind: String,
    #[serde(rename = "AcknowledgedMessageSequenceNumber")]
    pub(crate) sequence: i64,
}
