//! A request and its response over a connection to the device's test app.

mod common;

use common::{Answer, request, run};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
};
use zae_tunnel_http::{
    Error, Event, Exchange, RequestBody,
    http::{Request, StatusCode, header},
};
use zae_tunnel_test_app::{Ports, TestApp, content};

async fn fetch(request: Request<()>, length: RequestBody, body: &[u8]) -> Result<Answer, Error> {
    let app = TestApp::start(Ports::default()).await.unwrap();
    let stream = TcpStream::connect(app.http).await.unwrap();
    let mut exchange = Exchange::new(&request, length)?;
    run(&mut exchange, stream, body).await
}

#[tokio::test]
async fn a_request_with_a_content_length_gets_its_status_headers_and_body() {
    let body = vec![b'a'; 5_000_000];
    let length = RequestBody::Length(5_000_000);
    let answer = fetch(request("POST", "/sink"), length, &body)
        .await
        .unwrap();

    assert_eq!(answer.response.status, StatusCode::OK);
    assert_eq!(answer.response.headers[header::CONTENT_LENGTH], "73");
    assert_eq!(
        String::from_utf8(answer.body).unwrap(),
        "5000000 7f4a285193573e707fcb6398222c00f044745cd2930e41d28d30da87d6ca183f\n",
    );
}

#[tokio::test]
async fn a_chunked_response_arrives_whole() {
    let get = request("GET", "/source/5000003");
    let answer = fetch(get, RequestBody::None, b"").await.unwrap();

    assert_eq!(answer.response.status, StatusCode::OK);
    assert_eq!(
        answer.response.headers[header::TRANSFER_ENCODING],
        "chunked"
    );
    assert_eq!(
        answer.body,
        content(5_000_003).flatten().collect::<Vec<_>>()
    );
}

#[tokio::test]
async fn a_chunked_request_arrives_whole() {
    let post = request("POST", "/sink");
    let body = vec![b'a'; 1_000_000];
    let answer = fetch(post, RequestBody::Chunked, &body).await.unwrap();

    assert_eq!(answer.response.status, StatusCode::OK);
    assert_eq!(
        String::from_utf8(answer.body).unwrap(),
        "1000000 cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0\n",
    );
}

#[tokio::test]
async fn a_large_response_is_streamed() {
    let app = TestApp::start(Ports::default()).await.unwrap();
    let mut stream = TcpStream::connect(app.http).await.unwrap();
    // A tebibyte: more than could be held before its body begins.
    let get = request("GET", "/source/1099511627776");
    let mut exchange = Exchange::new(&get, RequestBody::None).unwrap();
    stream.write_all(exchange.to_send()).await.unwrap();
    exchange.sent(exchange.to_send().len());

    let mut received = Vec::new();
    let mut buffer = vec![0; 16 * 1024];
    while received.len() < 10_000_000 {
        let count = stream.read(&mut buffer).await.unwrap();
        assert_eq!(exchange.receive(&buffer[..count]), count);
        while let Some(event) = exchange.next_event().unwrap() {
            match event {
                Event::Response(response) => assert_eq!(response.status, StatusCode::OK),
                Event::Body(bytes) => received.extend_from_slice(&bytes),
                Event::End => panic!("a tebibyte has not come yet"),
            }
        }
    }
    let expected: Vec<u8> = content(10_000_000).flatten().collect();
    assert_eq!(received[..10_000_000], expected);
}
