//! What crosses a control channel, and what closes a session that is not served.

use std::collections::BTreeMap;

use bytes::Bytes;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use zae_tunnel_core::{
    UnixMillis, control,
    session::{Frame, Received, Refusal, terminating},
};

const NOW: UnixMillis = UnixMillis::new(1_764_650_698_151).unwrap();

/// As AWS's service sent it to an agent of ours for a shell session, with the person,
/// the account and the session's id replaced. The session is a document inside the
/// message, as text.
const SHELL: &str = r#"{"schemaVersion":1,"taskId":"123456789012:someone@example.com-dj9zqj3oinykb2vfi6xnni6eu8","topic":"test_topic","content":"{\"RunAsUser\":\"\",\"Parameters\":{},\"DocumentContent\":{\"schemaVersion\":\"1.0\",\"inputs\":{\"cloudWatchEncryptionEnabled\":true,\"s3EncryptionEnabled\":true,\"s3BucketName\":\"\",\"kmsKeyId\":\"\",\"s3KeyPrefix\":\"\",\"cloudWatchLogGroupName\":\"\"},\"description\":\"Document to hold regional settings for Session Manager\",\"sessionType\":\"Standard_Stream\",\"parameters\":{}},\"SessionOwner\":\"arn:aws:sts::123456789012:assumed-role/Someone/someone@example.com\",\"SessionId\":\"someone@example.com-dj9zqj3oinykb2vfi6xnni6eu8\"}"}"#;

/// As AWS's service sent it when a session ended, likewise.
const CLOSED: &str = r#"{"MessageId":"0ddb18ba-a8b6-44ed-9295-544ceeabb7c3","CreatedDate":"2026-12-02T04:44:58.151997010Z","DestinationId":"3b2ef41f-a74e-4e65-be37-5a8d088ac577","SessionId":"someone@example.com-76t7874vo7n8bd3auid4rurkaq","MessageType":"channel_closed","SchemaVersion":1,"Output":""}"#;

/// A message as AWS frames it: all numbers big-endian.
fn framed(kind: &str, payload: &str) -> Bytes {
    let mut bytes = 116u32.to_be_bytes().to_vec();
    bytes.extend(format!("{kind:32}").bytes());
    bytes.extend(1u32.to_be_bytes());
    bytes.extend(NOW.get().to_be_bytes());
    bytes.extend([0; 16]);
    bytes.extend([7; 16]);
    bytes.extend(Sha256::digest(payload));
    bytes.extend(0u32.to_be_bytes());
    bytes.extend((payload.len() as u32).to_be_bytes());
    bytes.extend(payload.bytes());
    bytes.into()
}

fn counting() -> impl FnMut(&mut [u8]) {
    let mut next = 0;
    move |bytes: &mut [u8]| {
        next += 1;
        bytes.fill(next);
    }
}

fn text(frame: &Frame) -> Value {
    match frame {
        Frame::Text(text) => serde_json::from_str(text).unwrap(),
        Frame::Binary(_) => panic!("binary"),
    }
}

/// The kind, the flags and the payload of a message.
fn binary(frame: &Frame) -> (String, u64, Value) {
    let Frame::Binary(bytes) = frame else {
        panic!("text");
    };
    let message = Received::decode(bytes.clone()).unwrap();
    let payload = serde_json::from_slice(&message.payload).unwrap();
    (message.kind().to_owned(), message.flags(), payload)
}

#[test]
fn an_agent_is_told_of_a_session_that_is_started_and_one_that_is_closed() {
    assert_eq!(
        control::Event::read(framed("interactive_shell", SHELL)),
        Some(control::Event::Started {
            session_id: "someone@example.com-dj9zqj3oinykb2vfi6xnni6eu8".into(),
            session_type: "Standard_Stream".into(),
            properties: BTreeMap::new(),
        })
    );
    assert_eq!(
        control::Event::read(framed("channel_closed", CLOSED)),
        Some(control::Event::Closed {
            session_id: "someone@example.com-76t7874vo7n8bd3auid4rurkaq".into(),
        })
    );
    assert_eq!(
        control::Event::read(framed("agent_job", "{}")),
        Some(control::Event::Other("agent_job".into()))
    );
    for unreadable in ["", "{}", r#"{"content":"not JSON"}"#] {
        let message = framed("interactive_shell", unreadable);
        assert_eq!(control::Event::read(message), None, "{unreadable}");
    }
    assert_eq!(control::Event::read(Bytes::from_static(b"short")), None);
}

/// As AWS's service sent it to an agent of ours for a session with AWS's own document
/// for a port, cut to what is read.
const PORT: &str = r#"{"schemaVersion":1,"content":"{\"DocumentContent\":{\"sessionType\":\"Port\",\"properties\":{\"type\":\"LocalPortForwarding\",\"portNumber\":\"1\",\"retries\":3}},\"SessionId\":\"a@example.com-1\"}"}"#;

/// The same of a shell, whose document has a document for each platform.
const NESTED: &str = r#"{"content":"{\"DocumentContent\":{\"sessionType\":\"InteractiveCommands\",\"properties\":{\"linux\":{\"commands\":\"top\"}}},\"SessionId\":\"a@example.com-2\"}"}"#;

/// A document says what it likes here.
const NO_OBJECT: &str = r#"{"content":"{\"DocumentContent\":{\"sessionType\":\"Port\",\"properties\":[1]},\"SessionId\":\"a@example.com-3\"}"}"#;

/// As AWS's service sent it for a session with `AWS-StartPortForwardingSession`, cut to
/// what is read: the document names its parameters, and the start gives their values.
fn forwarding(given: &str) -> String {
    let content = json!({
        "DocumentContent": {
            "sessionType": "Port",
            "parameters": {
                "portNumber": {"type": "String", "default": "80"},
                "localPortNumber": {"type": "String", "default": "0"},
                "host": {"type": "String", "default": "localhost"},
            },
            "properties": {
                "type": "LocalPortForwarding",
                "portNumber": "{{ portNumber }}",
                "localPortNumber": "{{localPortNumber}}",
                "host": "{{ host }}",
                "note": "to {{ host }}:{{ portNumber }}, not {{ ssm:/a/parameter }}",
            },
        },
        "Parameters": serde_json::from_str::<Value>(given).unwrap(),
        "SessionId": "a@example.com-4",
    });
    json!({"content": content.to_string()}).to_string()
}

#[test]
fn an_agent_puts_a_sessions_parameters_in_what_its_document_says_of_its_port() {
    let read =
        |given: &str| match control::Event::read(framed("interactive_shell", &forwarding(given))) {
            Some(control::Event::Started { properties, .. }) => properties,
            event => panic!("{event:?}"),
        };
    let expected = |port: &str, local: &str, host: &str| {
        BTreeMap::from([
            ("type".to_owned(), "LocalPortForwarding".to_owned()),
            ("portNumber".to_owned(), port.to_owned()),
            ("localPortNumber".to_owned(), local.to_owned()),
            ("host".to_owned(), host.to_owned()),
            (
                "note".to_owned(),
                format!("to {host}:{port}, not {{{{ ssm:/a/parameter }}}}"),
            ),
        ])
    };

    // As text, and as the list of one text that AWS's command line sends.
    let given = r#"{"portNumber": "39000", "localPortNumber": "0"}"#;
    assert_eq!(read(given), expected("39000", "0", "localhost"));
    let given = r#"{"portNumber": ["39000"], "localPortNumber": ["4000"], "host": ["db"]}"#;
    assert_eq!(read(given), expected("39000", "4000", "db"));
    // What is not given is the document's default.
    assert_eq!(read("{}"), expected("80", "0", "localhost"));
}

#[test]
fn an_agent_is_told_what_a_sessions_document_says_of_its_port() {
    let read = |payload| match control::Event::read(framed("interactive_shell", payload)) {
        Some(control::Event::Started { properties, .. }) => properties,
        event => panic!("{event:?}"),
    };
    let port = [("portNumber", "1"), ("type", "LocalPortForwarding")];
    let port = port.map(|(name, value)| (name.to_owned(), value.to_owned()));

    assert_eq!(read(PORT), BTreeMap::from(port));
    assert_eq!(read(NESTED), BTreeMap::new());
    assert_eq!(read(NO_OBJECT), BTreeMap::new());
}

#[test]
fn a_control_channel_opens_with_the_token_and_the_agents_version() {
    let open = control::open("a token", "3.3.5828.0", "Linux", &mut counting());

    assert_eq!(
        text(&open),
        json!({
            "MessageSchemaVersion": "1.0",
            "RequestId": "01010101-0101-4101-8101-010101010101",
            "TokenValue": "a token",
            "AgentVersion": "3.3.5828.0",
            "PlatformType": "Linux",
        })
    );
}

#[test]
fn an_agent_ends_a_session_it_served_as_one_it_does_not() {
    let refusal = Refusal::new(&mut counting());
    let refused = refusal.frames(NOW, "mi-1", "a@example.com-1", "token", &mut counting());

    let frame = terminating(NOW, "a@example.com-1", &mut counting());

    assert_eq!(binary(&frame), binary(&refused.terminating));
    let (kind, _, payload) = binary(&frame);
    assert_eq!(kind, "agent_session_state");
    assert_eq!(payload["SessionState"], "Terminating");
    assert_eq!(payload["SessionId"], "a@example.com-1");
}

#[test]
fn a_session_that_is_not_served_is_answered_and_then_ended() {
    let mut random = counting();
    let refusal = Refusal::new(&mut random);
    let client_id = refusal.client_id();
    let frames = refusal.frames(
        NOW,
        "mi-0123",
        "someone@example.com-1",
        "a token",
        &mut random,
    );

    assert_eq!(client_id, "01010101-0101-4101-8101-010101010101");
    assert_eq!(
        text(&frames.open),
        json!({
            "MessageSchemaVersion": "1.0",
            "RequestId": "02020202-0202-4202-8202-020202020202",
            "TokenValue": "a token",
            "ClientInstanceId": "mi-0123",
            "ClientId": client_id,
        })
    );
    for (frame, state) in [
        (&frames.connected, "Connected"),
        (&frames.terminating, "Terminating"),
    ] {
        let (kind, flags, payload) = binary(frame);
        assert_eq!((&*kind, flags), ("agent_session_state", 3));
        assert_eq!(
            payload,
            json!({
                "SchemaVersion": 1,
                "SessionState": state,
                "SessionId": "someone@example.com-1",
            })
        );
    }
}

#[test]
fn the_control_channel_says_that_the_session_failed() {
    let failed = control::failed(
        NOW,
        "mi-0123",
        "someone@example.com-1",
        "no",
        &mut counting(),
    );

    let (kind, flags, payload) = binary(&failed);
    assert_eq!((&*kind, flags), ("agent_task_complete", 0));
    // As AWS's service took it from an agent of ours.
    assert_eq!(
        payload,
        json!({
            "AwsAccountId": "",
            "CwlGroup": "",
            "CwlStream": "",
            "FinalTaskStatus": "Failed",
            "InstanceId": "mi-0123",
            "IsRoutingFailure": false,
            "Output": "no",
            "RetryNumber": 0,
            "S3Bucket": "",
            "S3UrlSuffix": "",
            "SchemaVersion": 1,
            "TaskId": "someone@example.com-1",
            "Topic": "agent_task_complete",
        })
    );
}
