//! Glue for the demo: one Session + one smux stream carrying one inner WebSocket.
//! Still sans-I/O; shared verbatim by the wasm shim and the native binary.
use crate::inner_ws::{InnerWs, Out};
use crate::proto::{Event, Session};

pub struct Tunnel { pub s: Session, ws: InnerWs, stream: Option<u32>, host: String, app: Vec<String> }
impl Tunnel {
    pub fn new(seed: [u8; 32], token: &str, inner_host: &str) -> Self {
        let mask = u64::from_be_bytes(seed[..8].try_into().unwrap());
        Tunnel { s: Session::new(seed, token, "1.2.764.0"), ws: InnerWs::new(mask), stream: None, host: inner_host.into(), app: vec![] }
    }
    pub fn take_open_frame(&mut self) -> Option<Vec<u8>> { self.s.take_open_frame() }
    pub fn poll_transmit(&mut self) -> Option<Vec<u8>> { self.s.poll_transmit() }
    pub fn poll_app_event(&mut self) -> Option<String> { if self.app.is_empty() { None } else { Some(self.app.remove(0)) } }
    pub fn input(&mut self, now_ms: u64, frame: &[u8]) {
        self.s.handle_input(now_ms, frame);
        while let Some(e) = self.s.poll_event() {
            match e {
                Event::Ready => {
                    self.app.push("session-ready".into());
                    let id = self.s.open_stream(); self.stream = Some(id);
                    let req = InnerWs::upgrade_request(&self.host, "dGhlIHNhbXBsZSBub25jZQ==");
                    self.s.stream_write(id, &req);
                }
                Event::StreamData(_, d) => for o in self.ws.push(&d) {
                    self.app.push(match o { Out::Open => "ws-open".into(), Out::Text(t) => format!("text:{}", String::from_utf8_lossy(&t)),
                        Out::Binary(b) => format!("binary:{}", b.len()), Out::Close => "ws-close".into() });
                },
                Event::StreamClosed(_) => self.app.push("stream-closed".into()),
                Event::Closed(r) => self.app.push(format!("closed:{r}")),
            }
        }
    }
    pub fn send_text(&mut self, t: &str) { if let Some(id) = self.stream { let f = self.ws.frame(1, t.as_bytes()); self.s.stream_write(id, &f); } }
    pub fn close(&mut self) { if let Some(id) = self.stream { let f = self.ws.frame(8, &[]); self.s.stream_write(id, &f); self.s.stream_close(id); } }
}
