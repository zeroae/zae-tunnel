//! PROTOTYPE (#473): what both edges stand on, with no HTTP: the checks and the tunnel, and a listener that closes at once.
use edge_shared::{Edge, Tunnel};

#[tokio::main]
async fn main() {
    let (broker, token, port, hosts, signin, public) = edge_shared::parse_args();
    let edge = std::sync::Arc::new(Edge::new(hosts, signin, public, Tunnel::new(&broker, token)));
    edge_shared::control(edge);
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await.unwrap();
    println!("edge listening {}", listener.local_addr().unwrap());
    loop {
        let _ = listener.accept().await;
    }
}
