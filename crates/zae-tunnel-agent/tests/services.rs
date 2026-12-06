//! The services that a device gives its tunnels, against recorded exchanges.

mod devices;
mod replay;

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::PathBuf,
    sync::{
        Condvar, Mutex, PoisonError,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread,
    time::Duration,
};

use devices::{Device, service_at, settings};
use replay::Aws;
use serde_json::{Value, json};
use tokio::time::sleep;
use zae_tunnel_agent::{Event, OwnList, OwnListError, Settings, Tunnels};
use zae_tunnel_core::tunnel::Input;
use zae_tunnel_types::{LocalTarget, Services, ServicesError, TunnelId};

/// The services of each report that the broker was sent.
fn reported(aws: &Aws) -> Vec<Value> {
    let state = aws.state();
    let reports = state.asked("POST report").into_iter();
    reports.map(|it| it.body["services"].clone()).collect()
}

async fn until_reported(aws: &Aws, services: Value) {
    aws.until(&format!("it reports {services}"), |state| {
        let reports = state.asked("POST report");
        reports
            .last()
            .is_some_and(|it| it.body["services"] == services)
    })
    .await;
}

fn web(port: u16) -> Value {
    json!({"name": "web", "host": "127.0.0.1", "port": port})
}

#[tokio::test]
async fn what_was_added_before_the_agent_starts_is_in_its_first_report() {
    let aws = Aws::replay(&["register", "online", "report"]).await;
    let mut a_device = Device::new();
    a_device.register(&aws, "home").await;
    a_device.add("home", "web", "8080");

    a_device.start(&aws);

    until_reported(&aws, json!([web(8080)])).await;
    a_device.stop().await;
    assert_eq!(reported(&aws), [json!([web(8080)])]);
    aws.assert_as_recorded();
}

#[tokio::test]
async fn a_list_that_is_being_changed_when_the_agent_starts_is_not_reported_as_empty() {
    let aws = Aws::replay(&["register", "online", "report"]).await;
    let mut a_device = Device::new();
    a_device.register(&aws, "home").await;
    a_device.add("home", "web", "8080");
    let held = file(&a_device, "home").with_file_name("services.lock");
    let held = fs::File::open(held).unwrap();
    held.lock().unwrap();

    a_device.start(&aws);
    a_device
        .until(&aws, "home", |event| *event == Event::Online)
        .await;
    // As long as several looks and reports take.
    sleep(Duration::from_millis(500)).await;
    held.unlock().unwrap();

    until_reported(&aws, json!([web(8080)])).await;
    a_device.stop().await;
    assert_eq!(reported(&aws), [json!([web(8080)])]);
}

#[tokio::test]
async fn a_change_on_a_running_tunnel_is_reported_soon_and_once_with_no_restart() {
    let aws = Aws::replay(&["register", "online", "report"]).await;
    let mut a_device = Device::new();
    a_device.register(&aws, "home").await;
    a_device.register(&aws, "desk").await;
    a_device.start(&aws);
    aws.until("both report", |state| state.asked("POST report").len() == 2)
        .await;
    let of_home = |aws: &Aws| -> Vec<Value> {
        let state = aws.state();
        let reports = state.asked("POST report").into_iter();
        let reports = reports.filter(|it| it.body["tunnel"] == "id-of-home");
        reports.map(|it| it.body["services"].clone()).collect()
    };
    let channels = aws.state().asked("GET control-channel").len();

    a_device.add("home", "web", "8080");
    until_reported(&aws, json!([web(8080)])).await;
    let moved = service_at("web", "9090");
    a_device
        .list("home")
        .change(|all| all.change(moved))
        .unwrap();
    until_reported(&aws, json!([web(9090)])).await;
    let name = "web".parse().unwrap();
    a_device
        .list("home")
        .change(|all| all.remove(&name))
        .unwrap();
    until_reported(&aws, json!([])).await;

    // Nothing follows, and the other tunnel had nothing to say.
    sleep(Duration::from_secs(1)).await;
    let told = [json!([]), json!([web(8080)]), json!([web(9090)]), json!([])];
    assert_eq!(of_home(&aws), told);
    assert_eq!(aws.state().asked("POST report").len(), 5);
    // Each tunnel dates its reports one after the other (`tell` in
    // `crates/zae-tunnel-agent/src/tunnel.rs`); two tunnels' reports may arrive in either
    // order.
    for tunnel in ["id-of-home", "id-of-desk"] {
        let state = aws.state();
        let reports = state.asked("POST report").into_iter();
        let reports = reports.filter(|it| it.body["tunnel"] == tunnel);
        let sent: Vec<_> = reports.map(|it| it.body["sent"].as_u64()).collect();
        assert!(!sent.is_empty() && sent.is_sorted(), "{tunnel}: {sent:?}");
    }
    // The tunnel ran on.
    assert_eq!(aws.state().asked("GET control-channel").len(), channels);
    assert_eq!(aws.state().asked("RegisterManagedInstance").len(), 2);
    a_device.stop().await;
    assert_eq!(a_device.events("home"), [Event::Online]);
    aws.assert_as_recorded();
}

#[tokio::test]
async fn the_list_survives_a_restart_and_so_does_a_change_made_meanwhile() {
    let aws = Aws::replay(&["register", "online", "report"]).await;
    let mut a_device = Device::new();
    a_device.register(&aws, "home").await;
    a_device.start(&aws);
    a_device.add("home", "web", "8080");
    until_reported(&aws, json!([web(8080)])).await;
    a_device.stop().await;

    let before = reported(&aws).len();
    a_device.start(&aws);
    aws.until("it reports", |state| {
        state.asked("POST report").len() > before
    })
    .await;
    assert_eq!(reported(&aws)[before], json!([web(8080)]));
    a_device.stop().await;

    let name = "web".parse().unwrap();
    a_device
        .list("home")
        .change(|all| all.remove(&name))
        .unwrap();
    let before = reported(&aws).len();
    a_device.start(&aws);
    aws.until("it reports", |state| {
        state.asked("POST report").len() > before
    })
    .await;
    assert_eq!(reported(&aws)[before], json!([]));
    a_device.stop().await;
}

/// So that none waits for the time that a refusal before it made long.
#[tokio::test]
async fn a_change_is_reported_at_once_though_the_broker_refused_the_report_before() {
    let aws = Aws::replay(&["register", "online", "report"]).await;
    let mut a_device = Device::new();
    a_device.register(&aws, "home").await;
    let refusal = json!({"error": "report_outdated", "message": "a newer one"});
    aws.refuse("POST report", 409, refusal);
    let patient = Settings {
        retry: Duration::from_secs(60),
        refused: Duration::from_secs(60),
        ..settings()
    };
    a_device.start_on(aws.remote(), patient);
    a_device
        .until(&aws, "home", |event| matches!(event, Event::NotReported(_)))
        .await;
    aws.recover();

    a_device.add("home", "web", "8080");

    a_device
        .until(&aws, "home", |event| *event == Event::Reported)
        .await;
    assert_eq!(reported(&aws), [json!([]), json!([web(8080)])]);
    a_device.stop().await;
}

/// One at a time, and each with the list as it is when it is sent.
#[tokio::test]
async fn changes_made_while_a_report_is_under_way_are_in_one_after_it() {
    let aws = Aws::replay(&["register", "online", "report"]).await;
    let mut a_device = Device::new();
    a_device.register(&aws, "home").await;
    aws.ignore("POST report");
    a_device.start(&aws);
    aws.until("it reports", |state| !state.asked("POST report").is_empty())
        .await;

    a_device.add("home", "web", "8080");
    sleep(Duration::from_millis(300)).await;
    a_device.add("home", "ssh", "22");
    sleep(Duration::from_millis(300)).await;

    assert_eq!(reported(&aws), [json!([])]);
    // The broker's answer is there now.
    aws.recover();
    aws.answer();
    let ssh = json!({"name": "ssh", "host": "127.0.0.1", "port": 22});
    until_reported(&aws, json!([ssh, web(8080)])).await;
    assert_eq!(reported(&aws).len(), 2);
    a_device.stop().await;
}

/// The file of a tunnel's services.
fn file(a_device: &Device, name: &str) -> PathBuf {
    let tunnels = a_device.home.path().join("tunnels");
    tunnels.join(format!("id-of-{name}/services.json"))
}

/// Puts a text there at once, as an editor does.
fn write(a_device: &Device, name: &str, text: &str) {
    let draft = a_device.home.path().join("draft");
    fs::write(&draft, text).unwrap();
    fs::rename(draft, file(a_device, name)).unwrap();
}

fn target(list: &OwnList, name: &str) -> Option<String> {
    list.target(name).map(|target| target.to_string())
}

#[tokio::test]
async fn the_agent_serves_by_the_devices_list_as_it_stands_and_never_by_the_brokers_word() {
    let aws = Aws::replay(&["register", "online", "report"]).await;
    let mut a_device = Device::new();
    a_device.register(&aws, "home").await;
    a_device.add("home", "web", "8080");
    // All that a broker could say of services, in all that it answers.
    let evil = json!({"name": "ssh", "host": "127.0.0.1", "port": 22});
    let answer = json!({
        "lowest_agent_version": "0.0.1",
        "services": [evil, {"name": "web", "host": "127.0.0.1", "port": 22}],
        "add": evil,
        "remove": "web",
        "service": evil,
    });
    aws.refuse("POST report", 200, answer.clone());
    let kept = fs::read(file(&a_device, "home")).unwrap();

    a_device.start(&aws);
    // What its driver asks.
    let list = a_device.list("home");
    aws.until("it reports", |state| !state.asked("POST report").is_empty())
        .await;
    aws.refuse("POST report", 409, answer);
    a_device.add("home", "db", "5432");
    aws.until("it reports again", |state| {
        state.asked("POST report").len() > 2
    })
    .await;

    assert_eq!(target(&list, "web").as_deref(), Some("127.0.0.1:8080"));
    assert_eq!(target(&list, "db").as_deref(), Some("127.0.0.1:5432"));
    assert_eq!(target(&list, "ssh"), None);
    assert_eq!(list.names(), ["db".to_owned(), "web".into()].into());
    // As the core in the agent's role takes them.
    let _ = Input::Services(list.names());
    let db = json!({"name": "db", "host": "127.0.0.1", "port": 5432});
    assert_eq!(reported(&aws).last(), Some(&json!([db, web(8080)])));
    let name = "db".parse().unwrap();
    a_device
        .list("home")
        .change(|all| all.remove(&name))
        .unwrap();
    assert_eq!(fs::read(file(&a_device, "home")).unwrap(), kept);
    // With no wait for anything to notice, as a stream may come now.
    assert_eq!(target(&list, "db"), None);
    assert_eq!(list.names(), ["web".to_owned()].into());
    a_device.stop().await;
}

/// What a hand leaves in the file that is no list.
const BROKEN: [&str; 6] = [
    "",
    "{",
    r#"{"services":[{"name":"web","host":"127.0.0.1","po"#,
    r#"{"services":[{"name":"No Name","host":"127.0.0.1","port":1}]}"#,
    r#"{"services":[{"name":"web","host":"http://nas/","port":1}]}"#,
    "[]",
];

#[tokio::test]
async fn a_list_that_is_broken_by_hand_is_told_of_and_the_last_good_one_is_served() {
    let aws = Aws::replay(&["register", "online", "report"]).await;
    let mut a_device = Device::new();
    a_device.register(&aws, "home").await;
    a_device.add("home", "web", "8080");
    a_device.start(&aws);
    until_reported(&aws, json!([web(8080)])).await;
    // The first report waits for a heartbeat, and Online for the control channel too
    // (`src/tunnel.rs`), so a slow machine tells Online after the report, where it
    // would be counted among what a broken list tells.
    a_device
        .until(&aws, "home", |event| *event == Event::Online)
        .await;
    let list = a_device.list("home");
    assert!(list.target("web").is_some());
    let good = fs::read_to_string(file(&a_device, "home")).unwrap();

    for text in BROKEN {
        let before = a_device.events("home").len();
        write(&a_device, "home", text);
        aws.until("it is told of", |_| a_device.events("home").len() > before)
            .await;
        sleep(Duration::from_millis(300)).await;

        assert_eq!(target(&list, "web").as_deref(), Some("127.0.0.1:8080"));
        let told = &a_device.events("home")[before..];
        assert!(
            matches!(told, [Event::ServicesUnreadable(_)]),
            "{text}: {told:?}"
        );
        // A command does not write over it.
        for change in [
            a_device
                .list("home")
                .change(|all| all.add(service_at("ssh", "22"))),
            a_device.list("home").read().map(drop),
        ] {
            let refused = matches!(change, Err(OwnListError::Unreadable(_)));
            assert!(refused, "{text}: {change:?}");
        }
        assert_eq!(fs::read_to_string(file(&a_device, "home")).unwrap(), text);
    }
    // It was never reported as another.
    assert_eq!(reported(&aws).last(), Some(&json!([web(8080)])));

    write(&a_device, "home", &good);
    a_device
        .until(&aws, "home", |event| *event == Event::ServicesRead)
        .await;
    a_device.add("home", "ssh", "22");
    let ssh = json!({"name": "ssh", "host": "127.0.0.1", "port": 22});
    until_reported(&aws, json!([ssh, web(8080)])).await;
    a_device.stop().await;
}

#[tokio::test]
async fn an_agent_that_starts_with_a_broken_list_says_so_serves_none_and_keeps_the_file() {
    let aws = Aws::replay(&["register", "online", "report"]).await;
    let mut a_device = Device::new();
    a_device.register(&aws, "home").await;
    fs::write(file(&a_device, "home"), BROKEN[2]).unwrap();

    a_device.start(&aws);

    a_device
        .until(&aws, "home", |event| *event == Event::Online)
        .await;
    until_reported(&aws, json!([])).await;
    let told = a_device.events("home");
    let broken: Vec<_> = told
        .iter()
        .filter(|it| matches!(it, Event::ServicesUnreadable(_)))
        .collect();
    assert_eq!(broken.len(), 1, "{told:?}");
    let why = broken[0].to_string();
    assert!(why.contains("services.json"), "{why}");
    assert_eq!(a_device.list("home").target("web"), None);
    assert_eq!(
        fs::read_to_string(file(&a_device, "home")).unwrap(),
        BROKEN[2]
    );
    a_device.stop().await;
}

/// What a reader has read, which the writers wait on.
#[derive(Default)]
struct Reads {
    begun: AtomicU64,
    finished: Mutex<u64>,
    one_finished: Condvar,
}

impl Reads {
    /// Waits for a read that begins after now to finish.
    fn wait_for_one(&self) {
        let begun = self.begun.load(Ordering::SeqCst);
        let finished = self.finished.lock().unwrap();
        let wait = self.one_finished.wait_while(finished, |it| *it <= begun);
        drop(wait.unwrap());
    }

    fn finish_one(&self) {
        *self.finished.lock().unwrap() += 1;
        self.one_finished.notify_all();
    }
}

/// Lets every writer go on when the reader ends, however it ends, so that a reader that
/// fails fails the test and does not hang it.
struct Ending<'a>(&'a Reads);

impl Drop for Ending<'_> {
    fn drop(&mut self) {
        let finished = self.0.finished.lock();
        *finished.unwrap_or_else(PoisonError::into_inner) = u64::MAX;
        self.0.one_finished.notify_all();
    }
}

#[test]
fn changes_made_at_the_same_time_are_all_kept_and_a_reader_sees_whole_lists() {
    let home = tempfile::tempdir().unwrap();
    let folder = home.path().join("tunnels/id-of-home");
    fs::create_dir_all(&folder).unwrap();
    let tunnels = Tunnels::new(home.path().join("tunnels"));
    let list = || tunnels.services(&TunnelId::new("id-of-home"));
    let done = AtomicBool::new(false);
    let reads = Reads::default();
    // Eight writers at once, which fill a list between them.
    let changes = Services::MOST / 8;

    let (seen, wrong, written) = thread::scope(|scope| {
        // It reads on to the end whatever it finds, so that no writer waits for it in vain.
        let reader = scope.spawn(|| {
            let _ending = Ending(&reads);
            let (mut seen, mut wrong) = (BTreeSet::new(), Vec::new());
            while !done.load(Ordering::SeqCst) {
                reads.begun.fetch_add(1, Ordering::SeqCst);
                match list().read() {
                    Ok(all) if seen.last().is_some_and(|last| *last > all.len()) => {
                        wrong.push(format!("{} after {seen:?}", all.len()));
                    }
                    Ok(all) => {
                        seen.insert(all.len());
                    }
                    Err(error) => wrong.push(format!("{error:?}")),
                }
                reads.finish_one();
            }
            (seen, wrong)
        });
        // Each waits after each of its changes for a read, which then comes between it and
        // the writer's next, however the threads are scheduled.
        let writers: Vec<_> = (0..Services::MOST / changes)
            .map(|writer| {
                let (list, reads) = (&list, &reads);
                scope.spawn(move || {
                    for one in 0..changes {
                        let service = service_at(&format!("m{writer}-{one}"), "8080");
                        list().change(|all| all.add(service)).unwrap();
                        reads.wait_for_one();
                    }
                })
            })
            .collect();
        let written: Vec<_> = writers.into_iter().map(|it| it.join()).collect();
        done.store(true, Ordering::SeqCst);
        let (seen, wrong) = reader.join().unwrap();
        (seen, wrong, written)
    });

    assert!(written.iter().all(Result::is_ok));
    assert_eq!(wrong, Vec::<String>::new());
    // A writer's next change waits for a read that began after its last, so the reads after
    // one writer's changes see as many counts, each more than the one before.
    assert!(seen.len() >= changes, "{seen:?}");
    assert_eq!(list().read().unwrap().len(), Services::MOST);
    let full = list().change(|all| all.add(service_at("one-more", "1")));
    assert!(
        matches!(full, Err(OwnListError::Refused(ServicesError::Full))),
        "{full:?}"
    );
    // One that reads with no lock, as a person's `cat` does, reads on in the list that it
    // opened, whole, while a change is made. Elsewhere a file that is open is not always
    // replaced, and only the lock keeps what is read whole.
    #[cfg(unix)]
    {
        use std::io::Read;
        let mut opened = fs::File::open(folder.join("services.json")).unwrap();
        let name = "m0-0".parse().unwrap();
        list().change(|all| all.remove(&name)).unwrap();
        let mut text = Vec::new();
        opened.read_to_end(&mut text).unwrap();
        let read: Value = serde_json::from_slice(&text).expect("it is whole");
        let count = read["services"].as_array().map(Vec::len);
        assert_eq!(count, Some(Services::MOST));
    }
    // Nothing is left beside it, and all of it is the user's alone.
    let mut names = Vec::new();
    for entry in fs::read_dir(&folder).unwrap() {
        let entry = entry.unwrap();
        names.push(entry.file_name().into_string().unwrap());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = entry.metadata().unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600, "{entry:?}");
        }
    }
    names.sort();
    assert_eq!(names, ["services.json", "services.lock"]);
}

#[test]
fn a_list_of_a_tunnel_that_is_not_there_is_empty_and_is_not_made() {
    let home = tempfile::tempdir().unwrap();
    let tunnels = Tunnels::new(home.path().join("tunnels"));
    let list = tunnels.services(&TunnelId::new("id-of-home"));

    assert_eq!(list.read().unwrap().len(), 0);
    assert_eq!(list.target("web"), None);
    let added = list.change(|all| all.add(service_at("web", "8080")));

    assert!(matches!(added, Err(OwnListError::Files(_))), "{added:?}");
    assert!(!home.path().join("tunnels").exists());
}

/// A program that is being started has for a moment whatever file is open here.
#[cfg(unix)]
#[test]
fn a_change_that_is_made_is_served_though_programs_are_started_meanwhile() {
    let home = tempfile::tempdir().unwrap();
    let folder = home.path().join("tunnels/id-of-home");
    fs::create_dir_all(&folder).unwrap();
    let tunnels = Tunnels::new(home.path().join("tunnels"));
    let list = || tunnels.services(&TunnelId::new("id-of-home"));
    let done = AtomicBool::new(false);

    let stale = thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                while !done.load(Ordering::SeqCst) {
                    let mut program = std::process::Command::new("true");
                    program.status().unwrap();
                }
            });
        }
        let agents = list();
        let stale = (0..100).find(|_| {
            list()
                .change(|all| all.add(service_at("web", "8080")))
                .unwrap();
            let served = agents.target("web").is_some();
            let name = "web".parse().unwrap();
            list().change(|all| all.remove(&name)).unwrap();
            !served || agents.target("web").is_some()
        });
        done.store(true, Ordering::SeqCst);
        stale
    });

    assert_eq!(stale, None);
}

/// Where a plain session leads whose document says this of the port.
fn plain(list: &OwnList, properties: &[(&str, &str)]) -> Option<String> {
    let name = list.plain_service(&says(properties))?;
    let target = leads_on(list, name.as_str(), properties)?;
    Some(format!("{name} {target}"))
}

/// Where one leads that led to a service before.
fn leads_on(list: &OwnList, name: &str, properties: &[(&str, &str)]) -> Option<String> {
    let name = name.parse().unwrap();
    let target = list.plain_target(&name, &says(properties))?;
    Some(target.to_string())
}

fn says(properties: &[(&str, &str)]) -> BTreeMap<String, String> {
    let text = |(name, value): &(&str, &str)| ((*name).to_owned(), (*value).to_owned());
    properties.iter().map(text).collect()
}

/// What the deployment's own session document says.
const OURS: [(&str, &str); 2] = [("type", "LocalPortForwarding"), ("portNumber", "1")];

fn switch(a_device: &Device, name: &str, on: bool) -> Result<LocalTarget, OwnListError> {
    a_device.list("home").set_plain(&name.parse().unwrap(), on)
}

#[tokio::test]
async fn a_plain_session_leads_to_a_service_only_while_its_switch_is_on() {
    let aws = Aws::replay(&["register"]).await;
    let a_device = Device::new();
    a_device.register(&aws, "home").await;
    a_device.add("home", "echo", "9000");
    a_device.add("home", "web", "8080");
    let list = a_device.list("home");
    let on = |list: &OwnList| -> Vec<String> {
        let on = list.read_plain().unwrap().into_iter();
        on.map(|name| name.to_string()).collect()
    };
    assert_eq!(plain(&list, &OURS), None);
    assert!(on(&list).is_empty());

    switch(&a_device, "echo", true).unwrap();
    assert_eq!(plain(&list, &OURS).as_deref(), Some("echo 127.0.0.1:9000"));
    assert_eq!(on(&list), ["echo"]);
    // It opens no other, and the services are as they were.
    assert_eq!(leads_on(&list, "web", &OURS), None);
    let names: Vec<_> = list
        .read()
        .unwrap()
        .iter()
        .map(|it| it.name.to_string())
        .collect();
    assert_eq!(names, ["echo", "web"]);

    switch(&a_device, "echo", false).unwrap();
    assert_eq!(plain(&list, &OURS), None);
    assert_eq!(leads_on(&list, "echo", &OURS), None);
    assert!(on(&list).is_empty());
    let missing = switch(&a_device, "ssh", true);
    let refused = matches!(
        missing,
        Err(OwnListError::Refused(ServicesError::Missing(_)))
    );
    assert!(refused, "{missing:?}");
}

#[tokio::test]
async fn a_plain_session_names_one_service_that_has_plain_access_or_none() {
    let aws = Aws::replay(&["register"]).await;
    let a_device = Device::new();
    a_device.register(&aws, "home").await;
    a_device.add("home", "echo", "9000");
    a_device.add("home", "nas", "192.168.1.10:22");
    a_device.add("home", "ssh", "[::1]:22");
    a_device.add("home", "web", "8080");
    for name in ["echo", "nas", "ssh"] {
        switch(&a_device, name, true).unwrap();
    }
    let list = a_device.list("home");
    let of = |port: &str, host: Option<&str>| {
        let mut properties = vec![("type", "LocalPortForwarding"), ("portNumber", port)];
        properties.extend(host.map(|host| ("host", host)));
        plain(&list, &properties)
    };

    for (port, host, leads) in [
        ("9000", None, Some("echo 127.0.0.1:9000")),
        ("9000", Some(""), Some("echo 127.0.0.1:9000")),
        ("9000", Some("LOCALHOST"), Some("echo 127.0.0.1:9000")),
        ("22", None, Some("ssh [::1]:22")),
        ("22", Some("192.168.1.10"), Some("nas 192.168.1.10:22")),
        // Which of them is not said.
        ("1", None, None),
        // Of a target of this kind there is none.
        ("22", Some("192.168.1.11"), None),
        ("9000", Some("192.168.1.10"), None),
        ("1", Some("localhost"), None),
        ("23", None, None),
        // It is off.
        ("8080", None, None),
        // These are no ports, and this is no host.
        ("", None, None),
        ("0", None, None),
        ("+9000", None, None),
        ("74536", None, None),
        ("echo", None, None),
        ("9000", Some("http://nas/"), None),
    ] {
        let led = of(port, host);
        assert_eq!(led.as_deref(), leads, "{port} {host:?}");
    }
    for properties in [
        &[][..],
        &[("type", "LocalPortForwarding")],
        &[("portNumber", "9000")],
        &[("type", "RemotePortForwarding"), ("portNumber", "9000")],
    ] {
        assert_eq!(plain(&list, properties), None, "{properties:?}");
    }

    // Two that lead to one place are not told apart either.
    a_device.add("home", "again", "localhost:9000");
    assert_eq!(of("9000", None).as_deref(), Some("echo 127.0.0.1:9000"));
    switch(&a_device, "again", true).unwrap();
    assert_eq!(of("9000", None), None);
}

#[tokio::test]
async fn a_plain_session_goes_on_to_the_target_that_it_named() {
    let aws = Aws::replay(&["register"]).await;
    let a_device = Device::new();
    a_device.register(&aws, "home").await;
    a_device.add("home", "echo", "9000");
    a_device.add("home", "web", "8080");
    switch(&a_device, "echo", true).unwrap();
    let list = a_device.list("home");
    let named = [("type", "LocalPortForwarding"), ("portNumber", "9000")];
    let leads = |name, properties: &[_]| leads_on(&list, name, properties);
    assert_eq!(leads("echo", &named).as_deref(), Some("127.0.0.1:9000"));
    assert_eq!(leads("web", &named), None);

    // Another that has the switch on stops no session that led to this one before.
    switch(&a_device, "web", true).unwrap();
    assert_eq!(plain(&list, &OURS), None);
    assert_eq!(leads("echo", &OURS).as_deref(), Some("127.0.0.1:9000"));

    a_device
        .list("home")
        .change(|all| all.change(service_at("echo", "9001")))
        .unwrap();
    assert_eq!(leads("echo", &OURS).as_deref(), Some("127.0.0.1:9001"));
    assert_eq!(leads("echo", &named), None);
}

#[tokio::test]
async fn plain_access_is_off_again_for_a_service_that_was_removed_and_stays_on_for_a_changed_one() {
    let aws = Aws::replay(&["register"]).await;
    let a_device = Device::new();
    a_device.register(&aws, "home").await;
    a_device.add("home", "echo", "9000");
    switch(&a_device, "echo", true).unwrap();
    let list = a_device.list("home");

    let moved = service_at("echo", "9001");
    a_device
        .list("home")
        .change(|all| all.change(moved))
        .unwrap();
    assert_eq!(plain(&list, &OURS).as_deref(), Some("echo 127.0.0.1:9001"));

    let name = "echo".parse().unwrap();
    a_device
        .list("home")
        .change(|all| all.remove(&name))
        .unwrap();
    assert_eq!(plain(&list, &OURS), None);
    let kept = fs::read_to_string(file(&a_device, "home")).unwrap();
    assert_eq!(kept, r#"{"services":[]}"#);
    a_device.add("home", "echo", "9000");
    assert_eq!(plain(&list, &OURS), None);

    // A name that a hand left there is no service's that is added later.
    write(&a_device, "home", r#"{"services":[],"plain":["echo"]}"#);
    a_device.add("home", "echo", "9000");
    assert_eq!(plain(&list, &OURS), None);
}

#[tokio::test]
async fn a_list_that_cannot_be_read_gives_no_plain_access() {
    let aws = Aws::replay(&["register"]).await;
    let a_device = Device::new();
    a_device.register(&aws, "home").await;
    a_device.add("home", "echo", "9000");
    switch(&a_device, "echo", true).unwrap();
    let list = a_device.list("home");
    assert!(plain(&list, &OURS).is_some());
    let good = fs::read_to_string(file(&a_device, "home")).unwrap();

    let no_names = good.replace(r#"["echo"]"#, r#"["No Name"]"#);
    for text in BROKEN.into_iter().chain([&*no_names]) {
        write(&a_device, "home", text);
        assert_eq!(plain(&list, &OURS), None, "{text}");
        assert_eq!(leads_on(&list, "echo", &OURS), None, "{text}");
        // The service itself is served as it was.
        assert_eq!(target(&list, "echo").as_deref(), Some("127.0.0.1:9000"));
        // Nor does one that is being changed then.
        let held = file(&a_device, "home").with_file_name("services.lock");
        let held = fs::File::open(held).unwrap();
        held.lock().unwrap();
        assert_eq!(plain(&list, &OURS), None, "{text}");
        held.unlock().unwrap();
    }

    write(&a_device, "home", &good);
    assert!(plain(&list, &OURS).is_some());
}

#[tokio::test]
async fn nothing_that_crosses_to_the_broker_or_from_it_has_the_switch() {
    let aws = Aws::replay(&["register", "online", "report"]).await;
    let mut a_device = Device::new();
    a_device.register(&aws, "home").await;
    a_device.add("home", "echo", "9000");
    a_device.add("home", "web", "8080");
    switch(&a_device, "echo", true).unwrap();
    // All that a broker could say of it, in all that it answers.
    let on = json!({"name": "web", "host": "127.0.0.1", "port": 8080, "plain": true});
    let answer = json!({
        "lowest_agent_version": "0.0.1",
        "plain": ["web"],
        "services": [on],
        "add": on,
    });
    aws.refuse("POST report", 200, answer);

    a_device.start(&aws);
    let list = a_device.list("home");
    aws.until("it reports", |state| !state.asked("POST report").is_empty())
        .await;
    // Nothing is reported for the switch alone, for as long as several looks take.
    switch(&a_device, "web", true).unwrap();
    sleep(Duration::from_millis(500)).await;
    switch(&a_device, "web", false).unwrap();
    assert_eq!(reported(&aws).len(), 1);
    // What the broker says of a service has no switch where it is taken as one.
    let service = serde_json::from_value(on).unwrap();
    a_device
        .list("home")
        .change(|all| all.change(service))
        .unwrap();
    a_device.add("home", "ssh", "22");
    aws.until("it reports again", |state| {
        state.asked("POST report").len() > 1
    })
    .await;
    a_device.stop().await;

    assert_eq!(plain(&list, &OURS).as_deref(), Some("echo 127.0.0.1:9000"));
    assert_eq!(leads_on(&list, "web", &OURS), None);
    for report in aws.state().asked("POST report") {
        assert!(
            !report.body.to_string().contains("plain"),
            "{}",
            report.body
        );
    }
}
