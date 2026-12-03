use std::{env, io, process};

use zae_tunnel_test_app::{Ports, TestApp};

const USAGE: &str =
    "usage: zae-tunnel-test-app [--echo PORT] [--source PORT] [--sink PORT] [--http PORT]";

#[tokio::main]
async fn main() -> io::Result<()> {
    let Some(ports) = ports(env::args().skip(1)) else {
        eprintln!("{USAGE}");
        process::exit(2);
    };
    let app = TestApp::start(ports).await?;
    println!("echo {}", app.echo);
    println!("source {}", app.source);
    println!("sink {}", app.sink);
    println!("http {}", app.http);
    std::future::pending().await
}

fn ports(mut arguments: impl Iterator<Item = String>) -> Option<Ports> {
    let mut ports = Ports::default();
    while let Some(argument) = arguments.next() {
        let port = match argument.as_str() {
            "--echo" => &mut ports.echo,
            "--source" => &mut ports.source,
            "--sink" => &mut ports.sink,
            "--http" => &mut ports.http,
            _ => return None,
        };
        *port = arguments.next()?.parse().ok()?;
    }
    Some(ports)
}
