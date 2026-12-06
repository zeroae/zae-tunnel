//! The HTTP endpoint, reached in this process over a plain connection.

use http_body_util::{BodyExt, Full};
use hyper::{
    Request, Response, StatusCode,
    body::{Bytes, Incoming},
    client::conn::http1,
    header,
};
use hyper_util::rt::TokioIo;
use sha2::{Digest, Sha256};
use tokio::net::TcpStream;
use zae_tunnel_test_app::{Ports, TestApp};

async fn answer(method: &str, path: &str, body: &'static [u8]) -> Response<Incoming> {
    let app = TestApp::start(Ports::default()).await.unwrap();
    let stream = TcpStream::connect(app.http).await.unwrap();
    let (mut sender, connection) = http1::handshake(TokioIo::new(stream)).await.unwrap();
    tokio::spawn(connection);
    let request = Request::builder()
        .method(method)
        .uri(path)
        .header(header::HOST, "device")
        .body(Full::new(Bytes::from_static(body)))
        .unwrap();
    sender.send_request(request).await.unwrap()
}

#[tokio::test]
async fn a_get_is_answered_with_as_many_bytes_as_asked() {
    let response = answer("GET", "/source/5000003", b"").await;

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers()[header::CONTENT_TYPE],
        "application/octet-stream"
    );
    let body = response.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(body.len(), 5_000_003);
    let digest = Sha256::digest(&body);
    let digest: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    assert_eq!(
        digest,
        "bf297bcaf5c385c970f41ba3661018a97ed71b3b70b472e1cc9faeee3d9bb72f",
    );
}

#[tokio::test]
async fn a_large_response_is_streamed() {
    // A tebibyte: more than the app could make or hold before it answers.
    let response = answer("GET", "/source/1099511627776", b"").await;

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::TRANSFER_ENCODING], "chunked");
    let mut body = response.into_body();
    let mut received = 0;
    while received < 1_000_000 {
        received += body
            .frame()
            .await
            .unwrap()
            .unwrap()
            .data_ref()
            .unwrap()
            .len();
    }
}

#[tokio::test]
async fn a_post_is_answered_with_the_count_and_the_checksum_of_its_body() {
    let body: &'static [u8] = Box::leak(vec![b'a'; 5_000_000].into());
    for (body, report) in [
        (
            &b"abc"[..],
            "3 ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad\n",
        ),
        (
            &body[..1_000_000],
            "1000000 cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0\n",
        ),
        (
            body,
            "5000000 7f4a285193573e707fcb6398222c00f044745cd2930e41d28d30da87d6ca183f\n",
        ),
    ] {
        let response = answer("POST", "/sink", body).await;

        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers()[header::CONTENT_LENGTH],
            report.len().to_string()
        );
        let answered = response.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(answered, report);
    }
}
