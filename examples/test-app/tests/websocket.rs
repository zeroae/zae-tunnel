//! The WebSocket endpoint, reached in this process.

use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use tokio::net::TcpStream;
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, connect_async_with_config,
    tungstenite::{Message, protocol::WebSocketConfig},
};
use zae_tunnel_test_app::{Ports, TestApp};

async fn socket() -> WebSocketStream<MaybeTlsStream<TcpStream>> {
    let app = TestApp::start(Ports::default()).await.unwrap();
    let url = format!("ws://{}/websocket", app.http);
    // A browser has no limit on a frame it receives.
    let config = WebSocketConfig::default().max_frame_size(None);
    let connected = connect_async_with_config(url, Some(config), false).await;
    connected.unwrap().0
}

#[tokio::test]
async fn a_websocket_echoes_text_and_binary_messages() {
    let mut socket = socket().await;

    for message in [
        Message::text("hello, wörld"),
        Message::text(""),
        Message::binary(vec![0, 255, 128]),
        Message::binary(vec![7; 1_000_000]),
        // One frame, longer than the framing library allows unless told.
        Message::binary(vec![7; 20_000_000]),
    ] {
        socket.send(message.clone()).await.unwrap();
        assert_eq!(socket.next().await.unwrap().unwrap(), message);
    }
}

#[tokio::test]
async fn a_websocket_stays_open_while_quiet() {
    let mut socket = socket().await;

    // The runtime's clock jumps over the hour, firing any timer of the app's.
    tokio::time::pause();
    tokio::time::sleep(Duration::from_secs(60 * 60)).await;

    socket.send(Message::text("still here")).await.unwrap();
    assert_eq!(
        socket.next().await.unwrap().unwrap(),
        Message::text("still here"),
    );
}
