//! PROTOTYPE (#459). What `zae-tunnel connect` does: a listener on a fixed local port for each
//! service, through the client library. Way A puts Caddy in front of these ports.
//!
//!   listen <broker> <token> <service>=<port>...
use tokio::time::{Duration, sleep};
use zae_tunnel_client::{AccessToken, Client, ListenOptions};

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let token = args[1].clone();
    let client = Client::new(&args[0], move || {
        std::future::ready(Ok(AccessToken::new(token.clone())))
    })
    .unwrap();
    let mut keep = Vec::new();
    for pair in &args[2..] {
        let (service, port) = pair.split_once('=').unwrap();
        let options = ListenOptions::default()
            .port(port.parse().unwrap())
            .on_error(|e| eprintln!("listener error: {e}"));
        keep.push(client.listen("home", service, options).await.unwrap());
        println!("listening {service} {port}");
    }
    loop {
        sleep(Duration::from_secs(3600)).await;
    }
}
