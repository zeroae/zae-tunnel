//! PROTOTYPE. `Noise_IKhfs_25519+MLKEM768_ChaChaPoly_SHA256` with another implementation:
//! NLipatov's branch of flynn/noise, in both roles. `interop.sh` builds it and names it in
//! `GO_PEER`; without that the test is skipped.

mod common;

use std::io::{BufRead, BufReader, Write};
use std::process::{ChildStdin, ChildStdout, Command, Stdio};

use common::*;
use hfs::HFS;

struct Peer {
    to: ChildStdin,
    from: BufReader<ChildStdout>,
}

impl Peer {
    fn write(&mut self, bytes: &[u8]) {
        let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        writeln!(self.to, "{hex}").unwrap();
    }
    fn read(&mut self) -> Vec<u8> {
        let mut line = String::new();
        self.from.read_line(&mut line).unwrap();
        let line = line.trim();
        assert!(!line.is_empty(), "the Go peer stopped");
        (0..line.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&line[i..i + 2], 16).unwrap())
            .collect()
    }
}

fn session(ours_initiates: bool) {
    let role = if ours_initiates { "responder" } else { "initiator" };
    let program = std::env::var("GO_PEER").unwrap();
    let mut child = Command::new(program)
        .arg(role)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut peer = Peer {
        to: child.stdin.take().unwrap(),
        from: BufReader::new(child.stdout.take().unwrap()),
    };
    let own = Keys::new();
    let theirs = Keys {
        private: Vec::new(),
        public: peer.read(),
    };
    peer.write(&own.public);
    let (a, b) = sources(HFS);
    let grant = [b'g'; 600];
    let (mut wire, mut payload) = (vec![0; 65535], vec![0; 65535]);

    let (hs, one, two) = if ours_initiates {
        let mut hs = initiator(HFS, &own, &theirs, &a);
        let n = hs.write_message(&grant, &mut wire).unwrap();
        peer.write(&wire[..n]);
        let two = peer.read();
        let m = hs.read_message(&two, &mut payload).unwrap();
        assert_eq!(&payload[..m], b"answer");
        (hs, n, two.len())
    } else {
        let mut hs = responder(HFS, &own, &b);
        let one = peer.read();
        let m = hs.read_message(&one, &mut payload).unwrap();
        assert_eq!(payload[..m], grant);
        assert_eq!(hs.get_remote_static(), Some(&theirs.public[..]));
        let n = hs.write_message(&[], &mut wire).unwrap();
        peer.write(&wire[..n]);
        // The Go initiator prints the answer's payload, which is empty.
        let mut line = String::new();
        peer.from.read_line(&mut line).unwrap();
        assert_eq!(line, "\n");
        (hs, one.len(), n)
    };
    let hash = peer.read();
    assert_eq!(hash, hs.get_handshake_hash());
    let mut transport = hs.into_transport_mode().unwrap();
    let sealed = peer.read();
    let n = transport.read_message(&sealed, &mut payload).unwrap();
    assert_eq!(&payload[..n], b"from go");
    let n = transport.write_message(b"from snow", &mut wire).unwrap();
    peer.write(&wire[..n]);
    assert_eq!(peer.read(), b"from snow");
    assert!(child.wait().unwrap().success());
    println!(
        "snow as {}: message 1 {one} bytes (600 of payload), message 2 {two} bytes; handshake hashes equal; transport both ways",
        if ours_initiates { "initiator, Go as responder" } else { "responder, Go as initiator" },
    );
}

#[test]
#[ignore = "needs the Go peer: run ./interop.sh"]
fn with_flynn_noise_ikhfs() {
    session(true);
    session(false);
}
