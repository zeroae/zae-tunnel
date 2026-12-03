//! The services over plain TCP, each reached in this process.

use sha2::{Digest, Sha256};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
};
use zae_tunnel_test_app::{Ports, TestApp};

async fn app() -> TestApp {
    TestApp::start(Ports::default()).await.unwrap()
}

fn sha256(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[tokio::test]
async fn the_echo_returns_what_it_is_sent_until_the_sender_ends() {
    let mut stream = TcpStream::connect(app().await.echo).await.unwrap();

    for message in [&b"hello"[..], &[0, 255, 10, 13, 0]] {
        stream.write_all(message).await.unwrap();
        let mut echoed = vec![0; message.len()];
        stream.read_exact(&mut echoed).await.unwrap();
        assert_eq!(echoed, message);
    }

    stream.shutdown().await.unwrap();
    assert_eq!(stream.read_to_end(&mut Vec::new()).await.unwrap(), 0);
}

#[tokio::test]
async fn the_source_sends_as_many_bytes_as_asked_and_ends() {
    let source = app().await.source;
    let ask = async |request: &[u8]| {
        let mut stream = TcpStream::connect(source).await.unwrap();
        stream.write_all(request).await.unwrap();
        let mut sent = Vec::new();
        stream.read_to_end(&mut sent).await.unwrap();
        sent
    };

    assert_eq!(ask(b"0\n").await, []);
    assert_eq!(
        ask(b"20\n").await,
        [0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0],
    );
    let large = ask(b"5000003\n").await;
    assert_eq!(large.len(), 5_000_003);
    assert_eq!(
        sha256(&large),
        "bf297bcaf5c385c970f41ba3661018a97ed71b3b70b472e1cc9faeee3d9bb72f",
    );
}

#[tokio::test]
async fn the_sink_reports_the_count_and_the_checksum_of_what_it_received() {
    let sink = app().await.sink;

    // The connection stays open both ways until the report is in.
    let mut stream = TcpStream::connect(sink).await.unwrap();
    stream.write_all(b"3\nabc").await.unwrap();
    assert_eq!(
        report(&mut stream).await,
        "3 ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad\n",
    );

    let mut stream = TcpStream::connect(sink).await.unwrap();
    stream.write_all(b"1000000\n").await.unwrap();
    stream.write_all(&[b'a'; 1_000_000]).await.unwrap();
    assert_eq!(
        report(&mut stream).await,
        "1000000 cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0\n",
    );
}

#[tokio::test]
async fn the_sink_reports_what_it_received_when_the_sender_ends_early() {
    let mut stream = TcpStream::connect(app().await.sink).await.unwrap();
    stream.write_all(b"10\nabc").await.unwrap();
    stream.shutdown().await.unwrap();
    assert_eq!(
        report(&mut stream).await,
        "3 ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad\n",
    );
}

async fn report(stream: &mut TcpStream) -> String {
    let mut report = String::new();
    stream.read_to_string(&mut report).await.unwrap();
    report
}
