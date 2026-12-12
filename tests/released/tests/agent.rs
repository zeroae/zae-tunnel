//! The agent of release 0.1.1, as crates.io has it, on a device that has not updated, at a
//! broker of this release (spec #360, decisions 44 and 60). It runs against the agent
//! crate's replay of AWS's services, which serves each of the broker's addresses too.
//!
//! A broker at an issuer outside the deployment serves its document at the standard path
//! alone, and takes no agent older than the first release that reads that path: the
//! construct's default `lowestAgentVersion` there (`OUTSIDE_ISSUER_AGENT_VERSION` in
//! `packages/zae-tunnel-cdk/src/broker.ts`). One at the construct's own pool serves release
//! 0.1.0's document beside it, and takes the agent of 0.1.0 on.

use std::{
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use base64::{Engine, prelude::BASE64_STANDARD};
use p256::ecdsa::{Signature, SigningKey, signature::Signer};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    process::Command,
    sync::oneshot,
    task::JoinHandle,
    time::{sleep, timeout},
};
use zae_tunnel_agent_0_1::{Event, Registration, Remote, Settings, Tunnels, register, run};
use zae_tunnel_core::{
    grant::{Grant, GrantKey, Protocol, PublicKey, signed},
    tunnel::{self, Input, Role, SecretKey},
};
use zae_tunnel_native::{
    WebSocket,
    driver::{self, Happened, Link},
};
use zae_tunnel_test_app::{Ports, TestApp};
use zae_tunnel_types_0_1::{RegistrationCode, Service};

use replay::Aws;

// AWS's services and a broker's addresses, replayed.
#[path = "../../../crates/zae-tunnel-agent/tests/replay/mod.rs"]
mod replay;

const TUNNEL: &str = "5b0e8f0a-4a55-4a7c-9a53-2c1f1f0b7d11";

/// The broker's own address, which the device registers through, and another of its.
const OWN: [&str; 2] = ["https://broker.example", "https://tunnel.example"];

/// What the agent of 0.1.1 says at a broker whose lowest version is 0.2.0.
const UPDATE: &str =
    "a newer zae-tunnel is needed: this one is 0.1.1, and its broker accepts 0.2.0 or newer";

/// The program of this release, as the root workspace builds it: at ZAE_TUNNEL_PROGRAM
/// where that is set, and otherwise in its target folder (`Cargo.toml` says how).
fn program() -> std::path::PathBuf {
    let program = std::env::var_os("ZAE_TUNNEL_PROGRAM").map_or_else(
        || {
            let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
            let name = format!("zae-tunnel{}", std::env::consts::EXE_SUFFIX);
            root.join("target/debug").join(name)
        },
        std::path::PathBuf::from,
    );
    assert!(
        program.is_file(),
        "no program at {}: run `cargo build --workspace --locked` first",
        program.display()
    );
    program
}

/// The session that the broker starts for a client of the tunnel.
const SESSION: &str = "a@example.com-1";

/// The key that the broker signs its grants with.
fn broker_key() -> SigningKey {
    SigningKey::from_slice(&[5; 32]).unwrap()
}

/// The keys that the broker signs grants with, as it shows them.
fn grant_keys() -> Value {
    json!({"keys": [GrantKey::new(*broker_key().verifying_key())]})
}

/// The broker's grant for a service of the tunnel, to whoever holds `client_key`.
fn grant(service: &str, client_key: PublicKey) -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    let grant = Grant {
        tunnel: TUNNEL.into(),
        service: service.into(),
        owner: "owner-1".into(),
        client_key,
        protocol: Protocol::NoiseIk,
        expires: now.as_secs() + 3600,
    };
    let id = GrantKey::new(*broker_key().verifying_key()).id().to_owned();
    let input = grant.signing_input(&id);
    let signature: Signature = broker_key().sign(input.as_bytes());
    signed(&input, &signature.to_bytes().into())
}

/// A device with the agent of release 0.1.1, its tunnel registered with a code that names
/// both of the broker's addresses.
struct Device {
    tunnels: Tunnels,
    registration: Registration,
    remote: Remote,
    told: Arc<Mutex<Vec<String>>>,
    home: TempDir,
}

impl Device {
    async fn register(aws: &Aws) -> Device {
        let home = tempfile::tempdir().unwrap();
        let tunnels = Tunnels::new(home.path().join("tunnels"));
        let mut code = serde_json::to_value(replay::code(TUNNEL, "desk")).unwrap();
        code["addresses"] = json!(OWN);
        let code: RegistrationCode = serde_json::from_value(code).unwrap();
        let remote = Remote::aws().unwrap().at(&aws.url).unwrap();
        let registration = register(&code, &tunnels, &remote).await.unwrap();
        Device {
            tunnels,
            registration,
            remote,
            told: Arc::default(),
            home,
        }
    }

    /// The addresses under which the device knows its tunnel, as its program reads them.
    fn addresses(&self) -> Vec<String> {
        self.tunnels.addresses(&self.registration.tunnel)
    }

    /// Runs the agent until what it gives back is dropped.
    fn run(&self) -> (oneshot::Sender<()>, JoinHandle<()>) {
        let (tunnels, remote) = (self.tunnels.clone(), self.remote.clone());
        let told = self.told.clone();
        let report = Arc::new(move |_: &str, event: &Event| {
            told.lock().unwrap().push(event.to_string());
        });
        let (stop, stopped) = oneshot::channel::<()>();
        let task = tokio::spawn(async move {
            let stopped = async {
                let _ = stopped.await;
            };
            run(&tunnels, &remote, &Settings::default(), report, stopped).await;
        });
        (stop, task)
    }

    fn told(&self, what: &str) -> usize {
        self.told
            .lock()
            .unwrap()
            .iter()
            .filter(|it| *it == what)
            .count()
    }

    /// What the program on the device says of a tunnel that a person names so, or why it
    /// refuses: the program of this release, which reads what the agent of 0.1.1 kept.
    async fn show(&self, name: &str) -> Result<String, String> {
        let mut program = Command::new(program());
        program
            .args(["show", name])
            .env_clear()
            .env("ZAE_TUNNEL_CONFIG_DIR", self.home.path())
            .kill_on_drop(true);
        // Windows opens no socket without it.
        if let Some(root) = std::env::var_os("SystemRoot") {
            program.env("SystemRoot", root);
        }
        let output = timeout(Duration::from_secs(20), program.output()).await;
        let output = output.expect("the program does not end").unwrap();
        let said = |bytes: Vec<u8>| String::from_utf8(bytes).unwrap();
        match output.status.success() {
            true => Ok(said(output.stdout)),
            false => Err(said(output.stderr)),
        }
    }

    /// The public half of the tunnel's key, which the broker hands a client.
    fn tunnel_key(&self) -> PublicKey {
        let key = BASE64_STANDARD.decode(&self.registration.encryption_key);
        SecretKey::new(key.unwrap().try_into().unwrap()).public()
    }

    async fn until_told(&self, what: &str) {
        for _ in 0..400 {
            if self.told(what) > 0 {
                return;
            }
            sleep(Duration::from_millis(50)).await;
        }
        panic!("never told {what}: {:?}", self.told.lock().unwrap());
    }
}

/// A client's end of a session that the broker started, with its grant for a service,
/// joined to the agent's channel of the session in the replay, which carries what each end
/// sends to the other. Its driver runs until what it gives back is dropped.
async fn join(aws: &Aws, device: &Device, service: &str) -> (Link, JoinHandle<()>) {
    let role = Role::Client {
        version: "1.2.896.0".into(),
    };
    let (link, mut driver) = driver::session(role, Default::default());
    let grant = grant(service, link.client_key().unwrap());
    let tunnel_key = device.tunnel_key();
    driver.handle(Input::Grant {
        grant: &grant,
        tunnel_key,
    });
    let address = aws.url.trim_start_matches("http://");
    let connection = TcpStream::connect(address).await.unwrap();
    let url = format!("ws://{address}{}{SESSION}", replay::JOINED);
    let opened = tokio_tungstenite::client_async(url, connection).await;
    let mut socket =
        WebSocket::client(opened.expect("the replay joins a client").0.into_inner()).await;
    driver.handle(Input::Connected { token: "a-token" });
    let happened = timeout(Duration::from_secs(20), driver.next(Some(&mut socket))).await;
    let happened = happened.expect("the session opens");
    let open = matches!(happened, Happened::Event(tunnel::Event::Open { .. }));
    assert!(open, "{happened:?}: {:?}", device.told.lock().unwrap());
    // Until the session is over, so that a test whose session ends fails at its timeout.
    let driven = tokio::spawn(async move {
        while let Happened::Event(_) | Happened::Opened { .. } =
            driver.next(Some(&mut socket)).await
        {}
    });
    (link, driven)
}

/// What a service of the tunnel answers to `sent`, over a stream of the session.
async fn answer(link: &Link, service: &str, sent: &[u8]) -> Vec<u8> {
    let mut answer = vec![0; sent.len()];
    let answered = async {
        // Until the agent's core is told of the service.
        loop {
            let mut stream = link.open(service).unwrap();
            stream.write_all(sent).await.unwrap();
            if stream.read_exact(&mut answer).await.is_ok() {
                return;
            }
            sleep(Duration::from_millis(50)).await;
        }
    };
    let answered = timeout(Duration::from_secs(20), answered).await;
    answered.expect("the service answers over the session");
    answer
}

#[tokio::test]
async fn a_released_agent_at_a_broker_of_an_outside_issuer_says_once_that_a_newer_one_is_needed_and_runs_on()
 {
    let aws = Aws::replay(&["register", "session", "report"]).await;
    aws.resource_document_at(OWN[1], &OWN);
    aws.broker_addresses(&OWN);
    aws.accept_from("0.2.0");
    aws.grant_keys(grant_keys());

    let device = Device::register(&aws).await;
    let (stop, task) = device.run();

    device.until_told("online").await;
    device.until_told(UPDATE).await;
    // What it asked of AWS and the broker so far was as recorded. What a session's channel
    // carries is not compared after this, as in the agent crate's own tests of a session:
    // the replay carries it between the agent and a client's end.
    aws.assert_as_recorded();
    // It runs on: a session that the broker starts for the tunnel, as it does for a client
    // that asks at the address the device registered through, is served.
    aws.start_session(SESSION, "Port");
    let opened = |state: &replay::Inner| state.asked("GET data-channel").len() == 2;
    aws.until("the session's channel is open", opened).await;
    // A change of the tunnel's services is reported, and the broker answers it as before:
    // the app's echo, as `web`.
    let app = TestApp::start(Ports::default()).await.unwrap();
    let target = app.echo.to_string().parse().unwrap();
    let service = Service::new("web".parse().unwrap(), target);
    let services = device.tunnels.services(&device.registration.tunnel);
    services.change(|all| all.add(service)).unwrap();
    let reports = |state: &replay::Inner| state.asked("POST report").len() >= 2;
    aws.until("it reports again", reports).await;
    let read = |state: &replay::Inner| !state.asked("GET zae-tunnel at tunnel.example").is_empty();
    aws.until("it reads the other address", read).await;
    // The session carries a client's bytes to the app and back, once the agent takes the
    // broker's grant for the service.
    let (link, driven) = join(&aws, &device, "web").await;
    assert_eq!(answer(&link, "web", b"hello").await, b"hello");
    driven.abort();
    sleep(Duration::from_millis(200)).await;
    stop.send(()).unwrap();
    task.await.unwrap();

    assert_eq!(device.told(UPDATE), 1);
    // The tunnel is known on the device under the address it registered through, and not
    // under the broker's other: that address serves nothing at the old path.
    assert_eq!(device.addresses(), [OWN[0]]);
    // So the program on the device names it under that address alone. Under the other, it
    // takes the name for one of a broker of its own, which nobody signed in to here.
    let shown = device.show("broker.example/desk").await.unwrap();
    assert!(
        shown.starts_with("broker.example/desk  registered on this machine"),
        "{shown}"
    );
    assert_eq!(
        device.show("tunnel.example/desk").await,
        Err("sign-in needed: not signed in to https://tunnel.example\n\
             To sign in: zae-tunnel auth login tunnel.example\n"
            .into())
    );
    let state = aws.state();
    assert!(
        state
            .asked("GET oauth-protected-resource at tunnel.example")
            .is_empty()
    );
    // It took the grant with the keys that it asked the broker for. It asks for them at
    // the URL it registered through, which the replay cannot tell from the broker's other:
    // through the replay, it asks at the replay's own address, as it reports.
    assert!(!state.asked("GET jwks.json").is_empty());
}

#[tokio::test]
async fn at_the_constructs_own_pool_a_released_agent_confirms_addresses_as_today() {
    let aws = Aws::replay(&["register", "online", "report"]).await;
    aws.resource_document_at(OWN[1], &OWN);
    aws.document_at(OWN[1], &OWN);
    aws.broker_addresses(&OWN);
    // The own pool's lowest version, the construct's `LOWEST_AGENT_VERSION`.
    aws.accept_from("0.1.0");

    let device = Device::register(&aws).await;

    assert_eq!(device.addresses(), OWN);
    let (stop, task) = device.run();
    device.until_told("online").await;
    let reported = |state: &replay::Inner| !state.asked("POST report").is_empty();
    aws.until("it reports", reported).await;
    // The broker's answer names both addresses, which the agent reads again.
    let again = |state: &replay::Inner| state.asked("GET zae-tunnel at tunnel.example").len() == 2;
    aws.until("it reads the other address again", again).await;
    sleep(Duration::from_millis(200)).await;
    stop.send(()).unwrap();
    task.await.unwrap();
    assert_eq!(device.addresses(), OWN);
    assert_eq!(device.told(UPDATE), 0);
    aws.assert_as_recorded();
}
