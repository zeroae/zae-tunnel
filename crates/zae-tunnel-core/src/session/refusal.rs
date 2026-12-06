//! The close of a session: one that an agent does not serve, or one that it ends on a channel
//! opened only for that.

use super::{
    Frame,
    id::Id,
    json::{self, AgentSessionState, OpenDataChannel},
    message::{self, Message, payload},
};
use crate::UnixMillis;

/// What an agent sends on a session's channel to close a session it does not serve. A
/// session that is never answered leaves its caller waiting, so the agent answers it
/// and says that it ends, as AWS's agent does when a shell exits. It tells no reason.
///
/// The service acts on each in its time: the driver waits a second after `connected`,
/// and another after `terminating`, before it closes the WebSocket.
pub struct Refusal {
    client_id: Id,
}

/// The frames of a refusal, in order.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RefusalFrames {
    /// The first frame of the connection.
    pub open: Frame,
    pub connected: Frame,
    pub terminating: Frame,
}

impl Refusal {
    pub fn new(random: &mut impl FnMut(&mut [u8])) -> Refusal {
        Refusal {
            client_id: Id::new(random),
        }
    }

    /// The id of this end, with which the driver asks the service for the channel.
    pub fn client_id(&self) -> String {
        self.client_id.to_string()
    }

    /// `token` is the one that the service gave for the channel.
    pub fn frames(
        &self,
        now: UnixMillis,
        instance_id: &str,
        session_id: &str,
        token: &str,
        random: &mut impl FnMut(&mut [u8]),
    ) -> RefusalFrames {
        let open = json::write(&OpenDataChannel {
            message_schema_version: "1.0",
            request_id: Id::new(random).to_string(),
            token_value: token,
            client_instance_id: Some(instance_id),
            client_id: self.client_id(),
            client_version: None,
        });
        RefusalFrames {
            open: Frame::Text(open),
            connected: state(now, "Connected", session_id, random),
            terminating: terminating(now, session_id, random),
        }
    }
}

/// What an agent sends first on another channel of a session that it serves, opened with
/// `token` for the client id that it has had all along. It is all that comes first on
/// such a channel, as AWS's agent sends on one (`Reconnect` in
/// `agent/session/datachannel/datachannel.go` of `aws/amazon-ssm-agent` 3.3.5828.0).
pub fn reopening(
    instance_id: &str,
    client_id: &str,
    token: &str,
    random: &mut impl FnMut(&mut [u8]),
) -> Frame {
    Frame::Text(json::write(&OpenDataChannel {
        message_schema_version: "1.0",
        request_id: Id::new(random).to_string(),
        token_value: token,
        client_instance_id: Some(instance_id),
        client_id: client_id.to_owned(),
        client_version: None,
    }))
}

/// What an agent sends on a session's channel to end a session, whether or not it served
/// it. The service acts on it in its time, so the driver waits a second before it closes
/// the WebSocket. It tells no reason.
pub fn terminating(now: UnixMillis, session_id: &str, random: &mut impl FnMut(&mut [u8])) -> Frame {
    state(now, "Terminating", session_id, random)
}

fn state(
    now: UnixMillis,
    session_state: &str,
    session_id: &str,
    random: &mut impl FnMut(&mut [u8]),
) -> Frame {
    let state = json::write(&AgentSessionState {
        schema_version: 1,
        session_state,
        session_id,
    });
    let message = Message {
        kind: message::AGENT_SESSION_STATE,
        date: now.get(),
        sequence: 0,
        flags: message::ALONE,
        id: Id::new(random),
        payload_type: payload::NONE,
        payload: state.as_bytes(),
    };
    Frame::Binary(message.encode())
}
