//! Message framing (120-byte header), acks, handshake, smux glue.
use crate::smux;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, VecDeque};

const HEADER: usize = 120;
const CHUNK: usize = 1024; // StreamDataPayloadSize in plugin and agent
pub const PT_OUTPUT: u32 = 1;
pub const PT_HS_REQ: u32 = 5;
pub const PT_HS_RESP: u32 = 6;
pub const PT_HS_DONE: u32 = 7;

pub enum Event {
    /// Handshake finished; streams may be opened.
    Ready,
    StreamData(u32, Vec<u8>),
    StreamClosed(u32),
    /// Agent closed the channel or sent something we cannot handle.
    Closed(String),
}

struct Msg {
    mtype: String,
    seq: i64,
    id: [u8; 16],
    ptype: u32,
    payload: Vec<u8>,
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct Ack<'a> {
    acknowledged_message_type: &'a str,
    acknowledged_message_id: String,
    acknowledged_message_sequence_number: i64,
    is_sequential_message: bool,
}

pub struct Session {
    seed: [u8; 32],
    counter: u64,
    client_version: String,
    out_seq: i64,
    expect: i64,
    pending: BTreeMap<i64, Msg>,
    tx: VecDeque<Vec<u8>>,   // binary WebSocket frames to send
    first: Option<Vec<u8>>,  // text frame (OpenDataChannel), sent once
    events: VecDeque<Event>,
    parser: smux::Parser,
    next_stream: u32,
    ready: bool,
    now_ms: u64,
}

impl Session {
    /// `seed`: 32 random bytes from the host. Ids (messages, request, client) derive from it.
    pub fn new(seed: [u8; 32], token: &str, client_version: &str) -> Self {
        let mut s = Session {
            seed, counter: 0, client_version: client_version.into(), out_seq: 0, expect: 0,
            pending: BTreeMap::new(), tx: VecDeque::new(), first: None, events: VecDeque::new(),
            parser: smux::Parser::default(), next_stream: 1, ready: false, now_ms: 0,
        };
        let (rid, cid) = (uuid_str(&s.next_id()), uuid_str(&s.next_id()));
        s.first = Some(
            serde_json::json!({"MessageSchemaVersion":"1.0","RequestId":rid,"TokenValue":token,"ClientId":cid,"ClientVersion":client_version})
                .to_string().into_bytes(),
        );
        s
    }

    fn next_id(&mut self) -> [u8; 16] {
        self.counter += 1;
        let mut h = Sha256::new();
        h.update(self.seed);
        h.update(self.counter.to_be_bytes());
        h.finalize()[..16].try_into().unwrap()
    }

    /// The first (text) frame to send once the WebSocket is open. Returns None after the first call.
    pub fn take_open_frame(&mut self) -> Option<Vec<u8>> { self.first.take() }
    /// Next binary frame to send on the WebSocket.
    pub fn poll_transmit(&mut self) -> Option<Vec<u8>> { self.tx.pop_front() }
    pub fn poll_event(&mut self) -> Option<Event> { self.events.pop_front() }

    /// A binary WebSocket frame arrived.
    pub fn handle_input(&mut self, now_ms: u64, frame: &[u8]) {
        self.now_ms = now_ms;
        let m = match parse(frame) {
            Ok(m) => m,
            Err(e) => return self.events.push_back(Event::Closed(format!("bad frame: {e}"))),
        };
        match m.mtype.as_str() {
            "acknowledge" => {} // prototype: no resend queue, so acks need no bookkeeping
            "channel_closed" => self.events.push_back(Event::Closed("channel_closed".into())),
            "output_stream_data" => {
                if m.seq < self.expect { self.ack(&m); return; } // duplicate: re-ack (agent behaviour)
                self.pending.insert(m.seq, m);
                while let Some(m) = self.pending.remove(&self.expect) {
                    self.ack(&m);
                    self.expect += 1;
                    self.process(m);
                }
                // out-of-order ones still buffered are acked too, as the agent does
                let early: Vec<_> = self.pending.values().map(|m| (m.id, m.seq)).collect();
                for (id, seq) in early { self.ack_raw("output_stream_data", id, seq); }
            }
            _ => {}
        }
    }

    fn process(&mut self, m: Msg) {
        match m.ptype {
            PT_HS_REQ => {
                #[derive(Deserialize)] #[serde(rename_all = "PascalCase")]
                struct Req { requested_client_actions: Vec<Act> }
                #[derive(Deserialize)] #[serde(rename_all = "PascalCase")]
                struct Act { action_type: String }
                let req: Req = match serde_json::from_slice(&m.payload) {
                    Ok(r) => r, Err(e) => return self.events.push_back(Event::Closed(format!("handshake json: {e}"))),
                };
                // SessionType: success. Anything else (e.g. KMSEncryption): unsupported (3).
                let acts: Vec<_> = req.requested_client_actions.iter().map(|a| serde_json::json!({
                    "ActionType": a.action_type, "ActionStatus": if a.action_type == "SessionType" { 1 } else { 3 },
                    "ActionResult": null, "Error": "" })).collect();
                let body = serde_json::json!({"ClientVersion": self.client_version, "ProcessedClientActions": acts, "Errors": []});
                self.send_msg(PT_HS_RESP, body.to_string().into_bytes());
            }
            PT_HS_DONE => { self.ready = true; self.events.push_back(Event::Ready); }
            PT_OUTPUT => {
                for f in self.parser.push(&m.payload) {
                    match f {
                        smux::Frame::Data(sid, d) => self.events.push_back(Event::StreamData(sid, d)),
                        smux::Frame::Fin(sid) => self.events.push_back(Event::StreamClosed(sid)),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }

    /// Open a new smux stream (client ids are odd; the plugin's first is 3, like here after the +2).
    pub fn open_stream(&mut self) -> u32 {
        self.next_stream += 2;
        let id = self.next_stream;
        self.send_smux(&smux::frame(smux::SYN, id, &[]));
        id
    }
    pub fn stream_write(&mut self, id: u32, data: &[u8]) {
        for c in data.chunks(u16::MAX as usize) { self.send_smux(&smux::frame(smux::PSH, id, c)); }
    }
    pub fn stream_close(&mut self, id: u32) { self.send_smux(&smux::frame(smux::FIN, id, &[])); }
    pub fn is_ready(&self) -> bool { self.ready }

    fn send_smux(&mut self, bytes: &[u8]) {
        for c in bytes.chunks(CHUNK) { self.send_msg(PT_OUTPUT, c.to_vec()); }
    }
    fn send_msg(&mut self, ptype: u32, payload: Vec<u8>) {
        let id = self.next_id();
        let seq = self.out_seq; self.out_seq += 1;
        self.tx.push_back(serialize("input_stream_data", seq, 0, id, ptype, &payload, self.now_ms));
    }
    fn ack(&mut self, m: &Msg) { self.ack_raw(&m.mtype.clone(), m.id, m.seq) }
    fn ack_raw(&mut self, mtype: &str, id: [u8; 16], seq: i64) {
        let body = serde_json::to_vec(&Ack { acknowledged_message_type: mtype, acknowledged_message_id: uuid_str(&id),
            acknowledged_message_sequence_number: seq, is_sequential_message: true }).unwrap();
        let mid = self.next_id();
        self.tx.push_back(serialize("acknowledge", 0, 3, mid, 0, &body, self.now_ms));
    }
}

fn uuid_str(b: &[u8; 16]) -> String {
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!("{}-{}-{}-{}-{}", &h[0..8], &h[8..12], &h[12..16], &h[16..20], &h[20..32])
}

fn serialize(mtype: &str, seq: i64, flags: u64, id: [u8; 16], ptype: u32, payload: &[u8], now_ms: u64) -> Vec<u8> {
    let mut v = Vec::with_capacity(HEADER + payload.len());
    v.extend_from_slice(&116u32.to_be_bytes());
    let mut t = [b' '; 32]; t[..mtype.len()].copy_from_slice(mtype.as_bytes()); v.extend_from_slice(&t);
    v.extend_from_slice(&1u32.to_be_bytes());
    v.extend_from_slice(&now_ms.to_be_bytes());
    v.extend_from_slice(&seq.to_be_bytes());
    v.extend_from_slice(&flags.to_be_bytes());
    v.extend_from_slice(&id[8..]); v.extend_from_slice(&id[..8]); // halves swapped on the wire
    v.extend_from_slice(&Sha256::digest(payload));
    v.extend_from_slice(&ptype.to_be_bytes());
    v.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    v.extend_from_slice(payload);
    v
}

fn parse(b: &[u8]) -> Result<Msg, &'static str> {
    if b.len() < HEADER { return Err("short"); }
    let hl = u32::from_be_bytes(b[0..4].try_into().unwrap()) as usize;
    let plen = u32::from_be_bytes(b[hl..hl + 4].try_into().unwrap()) as usize;
    if b.len() < hl + 4 + plen { return Err("payload length"); }
    let mtype = String::from_utf8_lossy(&b[4..36]).trim_matches(|c| c == '\0' || c == ' ').to_string();
    let mut id = [0u8; 16]; id[..8].copy_from_slice(&b[72..80]); id[8..].copy_from_slice(&b[64..72]);
    Ok(Msg { mtype, seq: i64::from_be_bytes(b[48..56].try_into().unwrap()), id,
        ptype: u32::from_be_bytes(b[112..116].try_into().unwrap()), payload: b[hl + 4..hl + 4 + plen].to_vec() })
}
