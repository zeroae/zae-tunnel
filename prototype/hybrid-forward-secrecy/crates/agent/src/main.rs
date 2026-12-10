//! PROTOTYPE. The responder: prints its public key, then serves one session a connection.
//! The first WebSocket message names the protocol; the next is the handshake's first.
//! After it: `MB` from the client, its SHA-256 back, `MB` to the client, its SHA-256.

use std::net::TcpListener;

use hfs::{HFS, Resolver, Source, TODAY, budgets, params};
use sha2::{Digest, Sha256};
use snow::{
    Builder,
    params::DHChoice,
    resolvers::{CryptoResolver, DefaultResolver},
};
use tungstenite::{Message, accept};

const CHUNK: usize = 65535 - 16;
/// The core's handshake buffer.
const BUFFER: usize = 16 * 1024;

fn random(len: usize) -> Vec<u8> {
    use std::io::Read;
    let mut bytes = vec![0; len];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut file| file.read_exact(&mut bytes))
        .expect("/dev/urandom");
    bytes
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn main() {
    let port: u16 = std::env::args().nth(1).expect("port").parse().expect("port");
    let mb: usize = std::env::args().nth(2).expect("MB").parse().expect("MB");
    let private = random(32);
    let mut x25519 = DefaultResolver.resolve_dh(&DHChoice::Curve25519).expect("x25519");
    x25519.set(&private);
    let listener = TcpListener::bind(("127.0.0.1", port)).expect("bind");
    println!("{}", hex(x25519.pubkey()));
    for stream in listener.incoming() {
        if let Err(error) = serve(accept(stream.expect("accept")).expect("websocket"), &private, mb * 1_000_000) {
            eprintln!("agent: refused: {error}");
        }
    }
}

fn serve(
    mut socket: tungstenite::WebSocket<std::net::TcpStream>,
    private: &[u8],
    total: usize,
) -> Result<(), Box<dyn std::error::Error>> {
    let name = socket.read()?.into_text()?;
    let name = if name.as_str() == HFS { HFS } else { TODAY };
    let source = Source::new(random(budgets(name).1));
    let mut handshake = Builder::with_resolver(params(name)?, Box::new(Resolver(source.clone())))
        .local_private_key(private)?
        .build_responder()?;
    let hello = socket.read()?.into_data();
    let mut payload = vec![0; BUFFER];
    let n = handshake.read_message(&hello, &mut payload)?;
    let mut wire = vec![0; 65535];
    let m = handshake.write_message(&[], &mut wire)?;
    socket.send(Message::binary(wire[..m].to_vec()))?;
    let client = handshake.get_remote_static().ok_or("no key")?.to_vec();
    eprintln!(
        "agent: {name}: message 1 {} bytes, grant {n} bytes, message 2 {m} bytes, client key sha256 {}, draws {:?}, handshake hash {}",
        hello.len(),
        hex(&Sha256::digest(&client)),
        source.draws(),
        hex(handshake.get_handshake_hash()),
    );
    let mut transport = handshake.into_transport_mode()?;

    let (mut hash, mut got, mut plain) = (Sha256::new(), 0, vec![0; 65535]);
    while got < total {
        let sealed = socket.read()?.into_data();
        let n = transport.read_message(&sealed, &mut plain)?;
        hash.update(&plain[..n]);
        got += n;
    }
    let up = hash.finalize();
    eprintln!("agent: received {got} bytes, sha256 {}", hex(&up));
    let n = transport.write_message(&up, &mut wire)?;
    socket.send(Message::binary(wire[..n].to_vec()))?;

    let data = random(total);
    eprintln!("agent: sending {total} bytes, sha256 {}", hex(&Sha256::digest(&data)));
    for chunk in data.chunks(CHUNK) {
        let n = transport.write_message(chunk, &mut wire)?;
        socket.send(Message::binary(wire[..n].to_vec()))?;
    }
    let n = transport.write_message(&Sha256::digest(&data), &mut wire)?;
    socket.send(Message::binary(wire[..n].to_vec()))?;
    // Wait for the client to close.
    while socket.read().is_ok_and(|message| !message.is_close()) {}
    Ok(())
}
