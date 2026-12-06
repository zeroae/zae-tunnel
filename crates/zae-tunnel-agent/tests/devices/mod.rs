//! A device with an agent on it, for the tests.

// Each file of tests uses some of this.
#![allow(dead_code)]

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use tempfile::TempDir;
use tokio::{sync::oneshot, task::JoinHandle, time::timeout};
use zae_tunnel_agent::{Event, OwnList, Remote, Settings, Tunnels, register, run};
use zae_tunnel_types::{Service, TunnelId};

use crate::replay::{Aws, code};

/// The agent's own, but for how long it waits.
pub fn settings() -> Settings {
    Settings {
        look: Duration::from_millis(50),
        heartbeat: Duration::from_millis(300),
        quiet: Duration::from_secs(20),
        patience: Duration::from_secs(20),
        retry: Duration::from_millis(20),
        unreachable: Duration::from_millis(200),
        refused: Duration::from_millis(400),
        settle: Duration::from_millis(50),
        ..Settings::default()
    }
}

/// One that soon asks whether a silent channel is there.
pub fn impatient() -> Settings {
    Settings {
        quiet: Duration::from_millis(300),
        patience: Duration::from_millis(1500),
        ..settings()
    }
}

pub fn service_at(name: &str, target: &str) -> Service {
    Service {
        name: name.parse().unwrap(),
        target: target.parse().unwrap(),
    }
}

/// A device, and the agent that runs on it.
pub struct Device {
    pub home: TempDir,
    pub tunnels: Tunnels,
    events: Arc<Mutex<Vec<(String, Event)>>>,
    running: Option<(oneshot::Sender<()>, JoinHandle<()>)>,
}

impl Device {
    pub fn new() -> Device {
        let home = tempfile::tempdir().unwrap();
        Device {
            tunnels: Tunnels::new(home.path().join("tunnels")),
            home,
            events: Arc::default(),
            running: None,
        }
    }

    /// Registers a tunnel, and gives its node's id.
    pub async fn register(&self, aws: &Aws, name: &str) -> String {
        let code = code(&format!("id-of-{name}"), name);
        let registration = register(&code, &self.tunnels, &aws.remote()).await;
        registration.unwrap().instance_id
    }

    pub fn start(&mut self, aws: &Aws) {
        self.start_on(aws.remote(), settings());
    }

    pub fn start_on(&mut self, remote: Remote, settings: Settings) {
        let events = self.events.clone();
        let report = Arc::new(move |name: &str, event: &Event| {
            events
                .lock()
                .unwrap()
                .push((name.to_owned(), event.clone()));
        });
        let (stop, stopped) = oneshot::channel();
        let tunnels = self.tunnels.clone();
        let running = tokio::spawn(async move {
            let stopped = async { drop(stopped.await) };
            run(&tunnels, &remote, &settings, report, stopped).await;
        });
        self.running = Some((stop, running));
    }

    /// Stops the agent, which ends by itself.
    pub async fn stop(&mut self) {
        let (stop, running) = self.running.take().unwrap();
        stop.send(()).unwrap();
        let ended = timeout(Duration::from_secs(5), running).await;
        ended.expect("the agent does not end").unwrap();
    }

    /// The list of a tunnel's services, as a command at the device has it.
    pub fn list(&self, name: &str) -> OwnList {
        self.tunnels
            .services(&TunnelId::new(format!("id-of-{name}")))
    }

    /// Adds a service to a tunnel, as the command does.
    pub fn add(&self, name: &str, service: &str, target: &str) {
        let service = service_at(service, target);
        self.list(name).change(|all| all.add(service)).unwrap();
    }

    /// Turns plain access to one on, as the command does.
    pub fn plain_access(&self, name: &str, service: &str) {
        let service = service.parse().unwrap();
        self.list(name).set_plain(&service, true).unwrap();
    }

    pub fn events(&self, name: &str) -> Vec<Event> {
        let events = self.events.lock().unwrap();
        let of = events.iter().filter(|(of, _)| of == name);
        of.map(|(_, event)| event.clone()).collect()
    }

    pub async fn until(&self, aws: &Aws, name: &str, event: impl Fn(&Event) -> bool) {
        let events = || self.events(name);
        aws.until(&format!("{name}'s event"), |_| events().iter().any(&event))
            .await;
    }
}
