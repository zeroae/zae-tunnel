//! smux v1 client: 8-byte frames, version(1) cmd(1) len(2 LE) stream id(4 LE).
pub const SYN: u8 = 0;
pub const FIN: u8 = 1;
pub const PSH: u8 = 2;
pub const NOP: u8 = 3;

pub fn frame(cmd: u8, sid: u32, data: &[u8]) -> Vec<u8> {
    let mut v = vec![1, cmd];
    v.extend_from_slice(&(data.len() as u16).to_le_bytes());
    v.extend_from_slice(&sid.to_le_bytes());
    v.extend_from_slice(data);
    v
}

pub enum Frame {
    Syn(u32),
    Fin(u32),
    Data(u32, Vec<u8>),
    Nop,
}

/// Incremental parser: smux frames are not aligned with session messages.
#[derive(Default)]
pub struct Parser {
    buf: Vec<u8>,
}
impl Parser {
    pub fn push(&mut self, b: &[u8]) -> Vec<Frame> {
        self.buf.extend_from_slice(b);
        let mut out = vec![];
        loop {
            if self.buf.len() < 8 {
                break;
            }
            let len = u16::from_le_bytes([self.buf[2], self.buf[3]]) as usize;
            if self.buf.len() < 8 + len {
                break;
            }
            let sid = u32::from_le_bytes([self.buf[4], self.buf[5], self.buf[6], self.buf[7]]);
            let cmd = self.buf[1];
            let data = self.buf[8..8 + len].to_vec();
            self.buf.drain(..8 + len);
            out.push(match cmd {
                SYN => Frame::Syn(sid),
                FIN => Frame::Fin(sid),
                PSH => Frame::Data(sid, data),
                _ => Frame::Nop,
            });
        }
        out
    }
}
