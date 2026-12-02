//! Demo application on top of one smux stream: a WebSocket *client* (RFC 6455), as bytes.
//! The HTTP upgrade and the frames travel as the stream's bytes. Pure: bytes in, bytes out.

pub enum Out { Open, Text(Vec<u8>), Binary(Vec<u8>), Close }

pub struct InnerWs { buf: Vec<u8>, upgraded: bool, mask_state: u64 }
impl InnerWs {
    pub fn new(mask_seed: u64) -> Self { InnerWs { buf: vec![], upgraded: false, mask_state: mask_seed | 1 } }
    pub fn upgrade_request(host: &str, key_b64: &str) -> Vec<u8> {
        format!("GET / HTTP/1.1\r\nHost: {host}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {key_b64}\r\nSec-WebSocket-Version: 13\r\n\r\n").into_bytes()
    }
    fn mask(&mut self) -> [u8; 4] { // xorshift; masking is anti-proxy, not security
        self.mask_state ^= self.mask_state << 13; self.mask_state ^= self.mask_state >> 7; self.mask_state ^= self.mask_state << 17;
        (self.mask_state as u32).to_be_bytes()
    }
    /// One masked client frame. opcode 1 text, 2 binary, 8 close.
    pub fn frame(&mut self, opcode: u8, data: &[u8]) -> Vec<u8> {
        let mut v = vec![0x80 | opcode];
        match data.len() { n if n < 126 => v.push(0x80 | n as u8), n => { v.push(0x80 | 126); v.extend_from_slice(&(n as u16).to_be_bytes()); } }
        let m = self.mask(); v.extend_from_slice(&m);
        v.extend(data.iter().enumerate().map(|(i, b)| b ^ m[i % 4]));
        v
    }
    pub fn push(&mut self, b: &[u8]) -> Vec<Out> {
        self.buf.extend_from_slice(b);
        let mut out = vec![];
        if !self.upgraded {
            if let Some(p) = self.buf.windows(4).position(|w| w == b"\r\n\r\n") {
                let head = String::from_utf8_lossy(&self.buf[..p]).to_string();
                self.buf.drain(..p + 4);
                if head.starts_with("HTTP/1.1 101") { self.upgraded = true; out.push(Out::Open); } else { out.push(Out::Close); return out; }
            } else { return out; }
        }
        loop { // server frames are unmasked
            if self.buf.len() < 2 { break; }
            let op = self.buf[0] & 15; let mut n = (self.buf[1] & 127) as usize; let mut off = 2;
            if n == 126 { if self.buf.len() < 4 { break; } n = u16::from_be_bytes([self.buf[2], self.buf[3]]) as usize; off = 4; }
            if self.buf.len() < off + n { break; }
            let d = self.buf[off..off + n].to_vec(); self.buf.drain(..off + n);
            out.push(match op { 1 => Out::Text(d), 2 => Out::Binary(d), 8 => Out::Close, _ => continue });
        }
        out
    }
}
