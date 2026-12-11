//! The program as the agent on a device, run as a process of its own against the agent
//! crate's stand-in for AWS's services.

#[path = "../../zae-tunnel-agent/tests/replay/mod.rs"]
mod replay;

// The broker that a person signs in to, where `create --here` asks for a code.
#[path = "../../zae-tunnel-client/tests/stand_in/mod.rs"]
mod stand_in;

// The ports the tests take for listeners.
mod ports;

// The agent at the other end of a saved listener's session.
#[allow(dead_code)]
#[path = "joined/ends.rs"]
mod ends;

use std::{
    fs,
    path::{Path, PathBuf},
    process::Stdio,
    time::{Duration, Instant},
};

use ends::Ends;
use ports::free_port;
use replay::{Aws, code, code_at};
use serde_json::json;
use stand_in::{Deployment, get, sign_in_at, sign_out_at};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, Lines},
    net::TcpStream,
    process::{Child, ChildStdout, Command},
    time::timeout,
};
use zae_tunnel_agent::{Lock, Settings};
use zae_tunnel_native::CONFIRMING;

const TUNNEL: &str = "5b0e8f0a-4a55-4a7c-9a53-2c1f1f0b7d11";

/// The program with nothing of this process's environment, so with no AWS credentials
/// and no sign-in to find.
fn program(aws: &Aws, home: &Path, arguments: &[&str]) -> Command {
    let mut program = Command::new(env!("CARGO_BIN_EXE_zae-tunnel"));
    program
        .args(arguments)
        .env_clear()
        .env("ZAE_TUNNEL_CONFIG_DIR", home)
        .env("ZAE_TUNNEL_ENDPOINT", &aws.url)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    // Windows opens no socket without it.
    if let Some(root) = std::env::var_os("SystemRoot") {
        program.env("SystemRoot", root);
    }
    program
}

/// What a run printed, and whether it succeeded.
#[derive(Debug)]
struct Run {
    succeeded: bool,
    stdout: String,
    stderr: String,
}

/// Runs a program with a text on its standard input.
async fn with_input(mut program: Command, input: &str) -> Run {
    let run = async {
        let mut program = program.spawn().unwrap();
        let mut stdin = program.stdin.take().unwrap();
        // One that does not read it may be gone.
        let _ = stdin.write_all(input.as_bytes()).await;
        drop(stdin);
        program.wait_with_output().await.unwrap()
    };
    let output = timeout(Duration::from_secs(30), run).await;
    let output = output.expect("the program does not end");
    Run {
        succeeded: output.status.success(),
        stdout: String::from_utf8(output.stdout).unwrap(),
        stderr: String::from_utf8(output.stderr).unwrap(),
    }
}

async fn register(aws: &Aws, home: &Path, tunnel: &str, name: &str) -> Run {
    let input = format!("{}\n", code(tunnel, name).secret());
    with_input(program(aws, home, &["create"]), &input).await
}

/// Registers a tunnel of another broker.
async fn register_at(aws: &Aws, home: &Path, broker: &str, tunnel: &str, name: &str) -> Run {
    let input = format!("{}\n", code_at(broker, tunnel, name).secret());
    with_input(program(aws, home, &["create"]), &input).await
}

/// An agent that runs.
struct Agent {
    program: Child,
    printed: Lines<BufReader<ChildStdout>>,
}

impl Agent {
    fn start(aws: &Aws, home: &Path) -> Agent {
        Agent::of(&mut program(aws, home, &["agent", "run"]))
    }

    fn of(program: &mut Command) -> Agent {
        let mut program = program.spawn().unwrap();
        let printed = BufReader::new(program.stdout.take().unwrap()).lines();
        Agent { program, printed }
    }

    /// Waits for a line, and gives the ones before it too.
    async fn until(&mut self, line: &str) -> Vec<String> {
        let mut lines = Vec::new();
        let found = timeout(Duration::from_secs(20), async {
            while lines.last().is_none_or(|last| last != line) {
                let next = self.printed.next_line().await.unwrap();
                lines.push(next.unwrap_or_else(|| panic!("no more lines")));
            }
        });
        assert!(found.await.is_ok(), "no {line:?} in {lines:?}");
        lines
    }

    /// Waits for a line that starts so.
    async fn until_start(&mut self, start: &str) {
        let mut lines = Vec::new();
        let found = timeout(Duration::from_secs(20), async {
            while lines
                .last()
                .is_none_or(|last: &String| !last.starts_with(start))
            {
                let next = self.printed.next_line().await.unwrap();
                lines.push(next.unwrap_or_else(|| panic!("no more lines")));
            }
        });
        assert!(found.await.is_ok(), "no {start:?} in {lines:?}");
    }

    /// Starts a session to its one tunnel once its control channel is open: it says that
    /// the tunnel is online before then, and a session that is started in between reaches
    /// nobody.
    async fn start_session(&mut self, aws: &Aws, tunnel: &str) {
        self.until(&format!("{tunnel}: online")).await;
        aws.until("its control channel is open", |state| {
            !state.online.is_empty()
        })
        .await;
        aws.start_session("a@example.com-1", "Port");
    }
}

#[tokio::test]
async fn a_pasted_code_registers_a_tunnel_with_no_sign_in() {
    let aws = Aws::replay(&["register"]).await;
    let home = tempfile::tempdir().unwrap();

    let run = register(&aws, home.path(), TUNNEL, "home").await;

    assert!(run.succeeded, "{run:?}");
    assert_eq!(
        run.stdout,
        "Registered broker.example/home on this machine.\nTo bring it online: zae-tunnel agent run\n"
    );
    assert_eq!(run.stderr, "");
    aws.assert_as_recorded();
    assert!(home.path().join("tunnels").join(TUNNEL).exists());
    let printed = [run.stdout, run.stderr].concat();
    for secret in &aws.state().secrets {
        assert!(!printed.contains(secret), "{secret} is in {printed}");
    }
}

#[tokio::test]
async fn a_code_that_was_used_says_so_and_what_to_do() {
    let aws = Aws::replay(&["register", "code-used"]).await;
    let home = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    let first = register(&aws, home.path(), TUNNEL, "home").await;
    assert!(first.succeeded, "{first:?}");

    // The same code on another device.
    let again = register(&aws, other.path(), TUNNEL, "home").await;

    assert!(!again.succeeded);
    assert_eq!(again.stdout, "");
    assert_eq!(
        again.stderr,
        "the registration code is used: it registers one tunnel, once\n\
         To get another, where you are signed in: \
         zae-tunnel create broker.example/home\n"
    );
    // And on this one, where nothing is asked.
    let asked = aws.state().asked.len();
    let here = register(&aws, home.path(), TUNNEL, "home").await;
    assert!(!here.succeeded);
    assert_eq!(
        here.stderr,
        "the tunnel of this registration code is registered on this machine\n"
    );
    assert_eq!(aws.state().asked.len(), asked);
}

#[tokio::test]
async fn where_no_answer_says_whether_a_code_is_used_that_is_said_and_what_to_do() {
    let aws = Aws::replay(&["register"]).await;
    let home = tempfile::tempdir().unwrap();
    let internal = json!({"__type": "InternalServerError", "message": "no"});
    for (status, body, why) in [
        (
            500,
            internal,
            "AWS cannot be reached: answered 500 InternalServerError",
        ),
        (
            200,
            json!({}),
            "AWS answers as it should not: the registration has no node's id",
        ),
    ] {
        aws.refuse("RegisterManagedInstance", status, body);

        let run = register(&aws, home.path(), TUNNEL, "home").await;

        assert!(!run.succeeded);
        assert_eq!(
            run.stderr,
            format!(
                "{why}\n\
                 The registration code may be used now. If it is, get another, where you \
                 are signed in: zae-tunnel create broker.example/home\n"
            )
        );
    }
}

#[tokio::test]
async fn a_code_is_no_argument_and_a_text_that_is_no_code_is_not_repeated() {
    let aws = Aws::replay(&["register"]).await;
    let home = tempfile::tempdir().unwrap();
    let code = code(TUNNEL, "home").secret();

    let run = with_input(program(&aws, home.path(), &["create", &code]), "").await;
    assert!(!run.succeeded);
    assert_eq!(
        run.stderr,
        "a registration code is no argument: other users of this machine could see it\n\
         To register its tunnel, run zae-tunnel create alone and paste the code\n"
    );

    for wrong in ["", "\n", &code[..code.len() - 9]] {
        let run = with_input(program(&aws, home.path(), &["create"]), wrong).await;
        assert!(!run.succeeded);
        assert_eq!(
            run.stderr,
            "this is not a registration code of this release of zae-tunnel\n"
        );
    }
    assert_eq!(aws.state().asked.len(), 0);
}

/// Signs a person in to a broker with `auth login`, at the address it prints.
async fn sign_in(aws: &Aws, home: &Path, broker: &str) {
    let mut program = program(aws, home, &["auth", "login", broker]);
    program.env("ZAE_TUNNEL_BROWSER", home.join("no-such-browser"));
    let signed_in = async {
        let mut program = program.spawn().unwrap();
        let mut lines = BufReader::new(program.stderr.take().unwrap()).lines();
        let address = loop {
            let line = lines.next_line().await.unwrap().expect("an address");
            if line.starts_with("http") {
                break line;
            }
        };
        assert_eq!(get(&sign_in_at(&address).await).await.status, 200);
        assert!(program.wait().await.unwrap().success());
    };
    timeout(Duration::from_secs(20), signed_in)
        .await
        .expect("the program does not end");
}

/// A broker that a person is signed in to, whose next code registers a tunnel.
async fn signed_in_with_a_code(aws: &Aws, home: &Path, name: &str) -> (Deployment, String) {
    let broker = Deployment::start().await;
    sign_in(aws, home, &broker.url).await;
    // A device registers with no broker at a loopback address, so the code names the one
    // that the replayed AWS stands for, as a broker of two addresses would.
    let code = code(TUNNEL, name).secret();
    broker.state().next_codes.push(code.clone());
    (broker, code)
}

#[tokio::test]
async fn create_here_makes_a_tunnel_and_registers_it_on_this_machine_with_no_code_shown() {
    let aws = Aws::replay(&["register"]).await;
    let home = tempfile::tempdir().unwrap();
    let (broker, code) = signed_in_with_a_code(&aws, home.path(), "home").await;
    let url = &*broker.url;

    let run = command(&aws, home.path(), &["create", "home", "--here"]).await;

    assert!(run.succeeded, "{run:?}");
    assert_eq!(
        run.stdout,
        format!(
            "Created {url}/home through its broker, and registered it on this machine.\n\
             To bring it online: zae-tunnel agent run\n"
        )
    );
    assert_eq!(run.stderr, "");
    assert_eq!(broker.state().registration_codes, [code.as_str()]);
    aws.assert_as_recorded();
    let printed = [run.stdout, run.stderr].concat();
    let secrets = aws.state().secrets.clone();
    for secret in secrets.iter().chain([&code]) {
        assert!(!printed.contains(secret), "{secret} is in {printed}");
    }
    let registered =
        "which it serves when it runs:\n  broker.example/home  encryption any\n    no services\n";
    let said = status(&aws, home.path()).await;
    assert!(said.ends_with(registered), "{said}");
}

#[tokio::test]
async fn create_here_that_cannot_register_says_so_and_how_to_remove_the_tunnel() {
    let aws = Aws::replay(&["register"]).await;
    let home = tempfile::tempdir().unwrap();
    let (broker, code) = signed_in_with_a_code(&aws, home.path(), "home").await;
    let url = &*broker.url;
    let internal = json!({"__type": "InternalServerError", "message": "no"});
    aws.refuse("RegisterManagedInstance", 500, internal);

    let run = command(&aws, home.path(), &["create", "home", "--here"]).await;

    assert!(!run.succeeded);
    assert_eq!(run.stdout, "");
    assert_eq!(
        run.stderr,
        format!(
            "AWS cannot be reached: answered 500 InternalServerError\n\
             {url}/home was made at its broker, and is not registered on this machine.\n\
             To remove it: zae-tunnel delete {url}/home\n"
        )
    );
    assert!(!run.stderr.contains(&code));
    // What it gives removes the tunnel.
    let deleted = command(&aws, home.path(), &["delete", &format!("{url}/home")]).await;
    assert!(deleted.succeeded, "{deleted:?}");
    assert!(broker.state().tunnels.is_empty());
}

#[tokio::test]
async fn create_here_that_cannot_reach_aws_from_here_makes_no_tunnel() {
    let aws = Aws::replay(&[]).await;
    let home = tempfile::tempdir().unwrap();
    let (broker, _) = signed_in_with_a_code(&aws, home.path(), "home").await;
    let mut program = program(&aws, home.path(), &["create", "home", "--here"]);
    program.env("ZAE_TUNNEL_ENDPOINT", "http://203.0.113.7");

    let run = with_input(program, "").await;

    assert!(!run.succeeded);
    assert_eq!(run.stdout, "");
    assert_eq!(
        run.stderr,
        "ZAE_TUNNEL_ENDPOINT is no address of this machine\n"
    );
    assert!(broker.state().registration_codes.is_empty());
}

#[tokio::test]
async fn create_here_needs_a_sign_in_and_a_name() {
    let aws = Aws::replay(&["register"]).await;
    let home = tempfile::tempdir().unwrap();

    let unsigned = command(&aws, home.path(), &["create", "home", "--here"]).await;
    let nameless = command(&aws, home.path(), &["create", "--here"]).await;

    assert!(!unsigned.succeeded);
    assert_eq!(unsigned.stdout, "");
    assert_eq!(
        unsigned.stderr,
        "a tunnel is created where you are signed in, and you are signed in to no broker\n\
         To sign in: zae-tunnel auth login BROKER\n\
         To register a tunnel on this machine with a registration code: zae-tunnel create\n"
    );
    // Not taken as `create` with no name, which would wait for a code.
    assert!(!nameless.succeeded);
    assert_eq!(nameless.stdout, "");
    assert!(
        nameless.stderr.starts_with(
            "error: the following required arguments were not provided:\n  <TUNNEL>\n"
        ),
        "{nameless:?}"
    );
    assert!(aws.state().asked.is_empty());
    let said = status(&aws, home.path()).await;
    assert!(
        said.ends_with("No tunnel is registered on this machine.\n"),
        "{said}"
    );
}

#[tokio::test]
async fn one_agent_runs_every_tunnel_until_it_is_stopped() {
    let aws = Aws::replay(&["register", "online", "report"]).await;
    let home = tempfile::tempdir().unwrap();
    register(&aws, home.path(), "id-of-first", "first").await;
    let mut agent = Agent::start(&aws, home.path());
    agent.until("first: online").await;

    let second = register(&aws, home.path(), "id-of-second", "second").await;
    assert_eq!(
        second.stdout,
        "Registered broker.example/second on this machine.\nThe agent that runs on this machine brings it online.\n"
    );
    agent.until("second: online").await;
    aws.until("both are online", |state| state.online.len() == 2)
        .await;

    // There is no second process.
    let other = with_input(program(&aws, home.path(), &["agent", "run"]), "").await;
    assert!(!other.succeeded);
    assert!(
        other.stderr.starts_with("an agent runs already"),
        "{other:?}"
    );
    assert_eq!(aws.state().online.len(), 2);

    #[cfg(unix)]
    {
        let id = agent.program.id().unwrap().to_string();
        let stopped = Command::new("kill").arg(&id).status().await.unwrap();
        assert!(stopped.success());
        agent.until("Stopped.").await;
        let ended = agent.program.wait().await.unwrap();
        assert!(ended.success(), "{ended}");
        aws.until("each says so", |state| state.goodbyes == 2).await;
    }
    #[cfg(not(unix))]
    agent.program.kill().await.unwrap();
    aws.until("both are offline", |state| state.online.is_empty())
        .await;
    aws.assert_as_recorded();
}

#[tokio::test]
async fn the_agent_runs_and_waits_on_a_machine_with_nothing_to_serve() {
    let aws = Aws::replay(&["register", "online"]).await;
    let home = tempfile::tempdir().unwrap();
    let mut agent = Agent::start(&aws, home.path());

    tokio::time::sleep(Duration::from_secs(2)).await;
    let ended = agent.program.try_wait().unwrap();
    assert!(ended.is_none(), "it ended: {ended:?}");
    let runs = format!("The agent of this machine runs.\n{NOT_INSTALLED}");
    let nothing = format!("{runs}It sends with no rate cap.\nIt serves no tunnel.\n");
    status_until(&aws, home.path(), &nothing).await;

    // What it waited for, it serves.
    let registered = register(&aws, home.path(), "id-of-desk", "desk").await;
    assert_eq!(
        registered.stdout,
        "Registered broker.example/desk on this machine.\nThe agent that runs on this machine brings it online.\n"
    );
    agent.until("desk: online").await;
}

#[tokio::test]
async fn the_agents_old_commands_are_gone_with_no_alias() {
    let aws = Aws::replay(&[]).await;
    let home = tempfile::tempdir().unwrap();
    for (old, word) in [
        (&["run"][..], "run"),
        (&["service", "install"], "install"),
        (&["service", "uninstall"], "uninstall"),
    ] {
        let run = command(&aws, home.path(), old).await;
        assert!(!run.succeeded, "{run:?}");
        let said = format!("error: unrecognized subcommand '{word}'\n");
        assert!(run.stderr.starts_with(&said), "{old:?}: {run:?}");
    }
    assert!(!home.path().join("agent.lock").exists());
}

#[tokio::test]
async fn a_person_at_the_device_deletes_a_tunnel_through_its_broker_and_the_agent_stops_it() {
    let aws = Aws::replay(&["register", "online", "report", "deregister"]).await;
    let home = tempfile::tempdir().unwrap();
    register(&aws, home.path(), "id-of-home", "home").await;
    let mut agent = Agent::start(&aws, home.path());
    agent.until("home: online").await;

    // With no sign-in: the device's own key tells the broker.
    let run = with_input(program(&aws, home.path(), &["delete", "home"]), "").await;

    assert!(run.succeeded, "{run:?}");
    assert_eq!(
        run.stdout,
        "Deleted broker.example/home on this machine. With this machine's key, its broker was \
         told, which ended its sessions and freed its name, and its keys are gone from this \
         machine.\n"
    );
    assert_eq!(run.stderr, "");
    assert_eq!(aws.state().asked("POST deregister").len(), 1);
    assert!(!home.path().join("tunnels/id-of-home").exists());
    agent
        .until("home: no longer registered on this machine")
        .await;
    aws.until("it is offline", |state| state.online.is_empty())
        .await;

    let again = with_input(program(&aws, home.path(), &["delete", "home"]), "").await;
    assert!(!again.succeeded);
    assert_eq!(
        again.stderr,
        "no tunnel named home is registered on this machine, and you are signed in to no \
         broker\nTo sign in: zae-tunnel auth login BROKER\n"
    );
    agent.program.kill().await.unwrap();
    aws.assert_as_recorded();
}

#[tokio::test]
async fn a_person_signed_in_at_the_device_deletes_its_tunnel_with_the_device_s_key() {
    let aws = Aws::replay(&["register", "online", "report", "deregister"]).await;
    let home = tempfile::tempdir().unwrap();
    register(&aws, home.path(), "id-of-home", "home").await;
    let mut agent = Agent::start(&aws, home.path());
    agent.until("home: online").await;
    // Signed in to another broker, the default one, which is not asked.
    let other = Deployment::start().await;
    sign_in(&aws, home.path(), &other.url).await;

    let run = command(&aws, home.path(), &["delete", "broker.example/home"]).await;

    assert!(run.succeeded, "{run:?}");
    assert!(
        run.stdout
            .starts_with("Deleted broker.example/home on this machine."),
        "{run:?}"
    );
    assert_eq!(aws.state().asked("POST deregister").len(), 1);
    assert!(other.state().tunnels.is_empty());
    assert!(!home.path().join("tunnels/id-of-home").exists());
    agent
        .until("home: no longer registered on this machine")
        .await;
    agent.program.kill().await.unwrap();
}

/// As after its owner removed it through its broker while its agent was stopped.
#[tokio::test]
async fn a_tunnel_whose_node_aws_no_longer_knows_is_said_so_and_goes_from_the_device() {
    let aws = Aws::replay(&["register", "node-removed"]).await;
    let home = tempfile::tempdir().unwrap();
    register(&aws, home.path(), "id-of-home", "home").await;
    let mut agent = Agent::start(&aws, home.path());
    // The time the agent runs with, unless it is set otherwise.
    let minutes = Settings::default().deregistered.as_secs() / 60;
    agent
        .until(&format!(
            "home: AWS no longer knows its node, as after its owner removed it through its \
             broker. If AWS refuses it so at every attempt for {minutes} minutes, the agent \
             removes it from this machine. To remove it now: zae-tunnel delete \
             broker.example/home"
        ))
        .await;
    agent.program.kill().await.unwrap();

    // By its full name, as well.
    let deleted = program(&aws, home.path(), &["delete", "broker.example/home"]);
    let run = with_input(deleted, "").await;

    assert!(run.succeeded, "{run:?}");
    assert_eq!(
        run.stdout,
        "Deleted broker.example/home on this machine. AWS no longer knows its node, as after \
         its owner deleted it through its broker, so its broker could not be told, and its \
         keys are gone from this machine.\nIf it is still listed, its owner deletes it where \
         they are signed in: zae-tunnel delete broker.example/home\n"
    );
    assert_eq!(run.stderr, "");
    assert!(aws.state().asked("POST deregister").is_empty());
    assert!(!home.path().join("tunnels/id-of-home").exists());
    aws.assert_as_recorded();
}

/// The agent that runs a tunnel, where AWS refuses its node as deregistered at every attempt
/// for this long before the agent removes it.
fn agent_removing_after(aws: &Aws, home: &Path, time: Duration) -> Agent {
    let mut command = program(aws, home, &["agent", "run"]);
    command.env("ZAE_TUNNEL_DEREGISTERED", time.as_secs().to_string());
    Agent::of(&mut command)
}

/// As after its owner removed it through its broker while its agent was stopped (#178):
/// once AWS has refused its node as deregistered at every attempt for the set time, the
/// agent takes it from the device as `delete` does there, and its name is then what it is
/// on a machine where it was never registered.
#[tokio::test]
async fn a_tunnel_whose_node_aws_refuses_for_the_set_time_goes_from_the_device_by_itself() {
    let aws = Aws::replay(&["register", "node-removed"]).await;
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    register(&aws, home, "id-of-home", "home").await;
    let shown = command(&aws, home, &["show", "broker.example/home"]).await;
    assert!(
        shown
            .stdout
            .starts_with("broker.example/home  registered on this machine"),
        "{shown:?}"
    );

    let settings = Settings::default();
    // Backoff doubles from retry: the third and fourth retries are at 7 and 15
    // times retry. Put the deadline between them so even the supervisor's next
    // look distinguishes removal on either ordinary retry from one at the deadline.
    let set = settings.retry * 10;
    let seconds = set.as_secs();
    let mut agent = agent_removing_after(&aws, home, set);
    agent
        .until(&format!(
            "home: AWS no longer knows its node, as after its owner removed it through its \
             broker. If AWS refuses it so at every attempt for {seconds} seconds, the agent removes it \
             from this machine. To remove it now: zae-tunnel delete broker.example/home",
        ))
        .await;
    let refused = Instant::now();
    agent
        .until(&format!(
            "home: AWS refused its node at every attempt for {seconds} seconds, as after its owner \
             removed it through its broker, so its broker could not be told: its keys are gone \
             from this machine, and it is served no more. If it is still listed, its owner \
             deletes it where they are signed in: zae-tunnel delete broker.example/home",
        ))
        .await;

    // The supervisor removes the registration and prints this line on its next look.
    let took = refused.elapsed();
    assert!(took >= set - Duration::from_millis(500), "{took:?}");
    assert!(
        took < set + settings.look + Duration::from_secs(1),
        "{took:?}"
    );
    assert!(!home.join("tunnels/id-of-home").exists());
    assert!(aws.state().asked("POST deregister").is_empty());
    let none = "no tunnel named home is registered on this machine, and you are signed in to \
                no broker\nTo sign in: zae-tunnel auth login BROKER\n";
    assert_eq!(command(&aws, home, &["show", "home"]).await.stderr, none);
    let never = tempfile::tempdir().unwrap();
    for arguments in [
        &["show", "home"][..],
        &["show", "broker.example/home"],
        &["delete", "broker.example/home"],
        &["list"],
    ] {
        let here = command(&aws, home, arguments).await;
        let there = command(&aws, never.path(), arguments).await;
        assert_eq!(
            (here.succeeded, here.stdout, here.stderr),
            (there.succeeded, there.stdout, there.stderr),
            "{arguments:?}"
        );
    }
    agent.program.kill().await.unwrap();
    aws.assert_as_recorded();
}

/// Any other answer to the node's request for credentials between AWS's refusals is no
/// refusal of a deregistered node, so the set time starts again at the next one.
#[tokio::test]
async fn a_fault_between_aws_s_refusals_of_a_node_starts_the_set_time_again() {
    let aws = Aws::replay(&["register", "node-removed"]).await;
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    register(&aws, home, "id-of-home", "home").await;
    let set = Duration::from_secs(4);
    let mut agent = agent_removing_after(&aws, home, set);
    agent
        .until_start("home: AWS no longer knows its node")
        .await;
    // A fault that no recording holds, shaped by hand.
    let busy = json!({"__type": "InternalServerError", "message": "try again"});
    aws.refuse("RequestManagedInstanceRoleToken", 503, busy);

    // Past the set time since the refusal, with only faults after it.
    tokio::time::sleep(set + Duration::from_secs(1)).await;
    assert!(home.join("tunnels/id-of-home").exists());
    aws.recover();
    let recovered = Instant::now();
    agent
        .until_start("home: AWS refused its node at every attempt for 4 seconds")
        .await;

    assert!(recovered.elapsed() >= set, "{:?}", recovered.elapsed());
    assert!(!home.join("tunnels/id-of-home").exists());
    agent.program.kill().await.unwrap();
    aws.assert_as_recorded();
}

/// Only AWS's refusal of a deregistered node, as fact 5 of
/// `docs/research/2026-12-04-aws-session-behaviour.md` measures it, removes a tunnel by
/// itself: not another refusal, as of a key that AWS does not take, nor one of the same
/// type with other words, however long it lasts.
#[tokio::test]
async fn a_tunnel_whose_node_aws_refuses_otherwise_for_the_set_time_is_kept() {
    // The recording of a refusal of the node's key, then one shaped by hand that no
    // recording holds, of the same type as a deregistered node's with other words.
    let other_words = json!({"__type": "AccessDeniedException", "Message": "Not allowed"});
    let cases = [
        (
            "key-not-taken",
            None,
            "home: offline: AWS refuses: InvalidSignatureException",
        ),
        (
            "key-not-taken",
            Some(other_words),
            "home: offline: AWS refuses: AccessDeniedException: Not allowed",
        ),
    ];
    for (recording, shaped, said) in cases {
        let aws = Aws::replay(&["register", recording]).await;
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        register(&aws, home, "id-of-home", "home").await;
        if let Some(shaped) = &shaped {
            aws.refuse("RequestManagedInstanceRoleToken", 400, shaped.clone());
        }
        let set = Duration::from_secs(1);
        let mut agent = agent_removing_after(&aws, home, set);
        agent.until_start(said).await;

        // Two attempts after the first at least, the last of them past the set time.
        let asked = |state: &replay::Inner| state.asked("RequestManagedInstanceRoleToken").len();
        let first = asked(&aws.state());
        tokio::time::sleep(set * 3).await;
        aws.until("it tries twice more", |state| asked(state) >= first + 2)
            .await;
        agent.program.kill().await.unwrap();

        let mut printed = Vec::new();
        while let Ok(Some(line)) = agent.printed.next_line().await {
            printed.push(line);
        }
        assert!(
            home.join("tunnels/id-of-home").exists(),
            "{said}: {printed:?}"
        );
        let removing = ["AWS no longer knows its node", "AWS refused its node"];
        assert!(
            (printed.iter()).all(|line| !removing.iter().any(|it| line.contains(it))),
            "{said}: {printed:?}"
        );
        if shaped.is_none() {
            aws.assert_as_recorded();
        }
    }
}

#[tokio::test]
async fn a_tunnel_whose_broker_does_not_remove_it_is_kept_and_what_to_do_is_said() {
    let aws = Aws::replay(&["register", "online"]).await;
    let home = tempfile::tempdir().unwrap();
    register(&aws, home.path(), "id-of-home", "home").await;
    let busy = json!({"error": "unavailable", "message": "try again"});
    aws.refuse("POST deregister", 503, busy);

    let run = with_input(program(&aws, home.path(), &["delete", "home"]), "").await;

    assert!(!run.succeeded);
    assert_eq!(run.stdout, "");
    assert_eq!(
        run.stderr,
        "the tunnel is kept, since its broker did not remove it: the broker cannot be \
         reached: answered 503 unavailable\nTry again, or delete it from another machine \
         where you are signed in: zae-tunnel delete broker.example/home\n"
    );
    let kept = home.path().join("tunnels/id-of-home/registration.json");
    assert!(kept.exists());
    aws.assert_as_recorded();
}

/// As one does that looks whether an agent runs.
#[tokio::test]
async fn an_agent_starts_though_another_process_has_its_lock_for_a_moment() {
    let aws = Aws::replay(&["register", "online", "report"]).await;
    let home = tempfile::tempdir().unwrap();
    register(&aws, home.path(), TUNNEL, "home").await;
    let lock = Lock::take(&home.path().join("agent.lock")).unwrap();
    assert!(lock.is_some());

    let mut agent = Agent::start(&aws, home.path());
    tokio::time::sleep(Duration::from_millis(500)).await;
    drop(lock);

    agent.until("home: online").await;
    agent.program.kill().await.unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn an_agent_that_is_started_with_nohup_outlives_its_terminal() {
    let aws = Aws::replay(&["register", "online", "report"]).await;
    let home = tempfile::tempdir().unwrap();
    register(&aws, home.path(), TUNNEL, "home").await;
    let run = program(&aws, home.path(), &["agent", "run"]);
    let mut nohup = Command::new("nohup");
    nohup
        .arg(run.as_std().get_program())
        .args(["agent", "run"])
        .env_clear();
    for (name, value) in run.as_std().get_envs() {
        nohup.env(name, value.unwrap());
    }
    nohup.stdin(Stdio::null()).stdout(Stdio::piped());
    let mut agent = Agent::of(nohup.stderr(Stdio::null()).kill_on_drop(true));
    agent.until("home: online").await;

    let id = agent.program.id().unwrap().to_string();
    let signal = async |kind: &str| {
        let sent = Command::new("kill").args([kind, &id]).status().await;
        assert!(sent.unwrap().success());
    };
    signal("-HUP").await;
    tokio::time::sleep(Duration::from_millis(500)).await;

    assert_eq!(agent.program.try_wait().unwrap(), None);
    assert_eq!(aws.state().goodbyes, 0);
    signal("-TERM").await;
    agent.until("Stopped.").await;
}

#[tokio::test]
async fn an_agent_that_is_too_old_says_that_a_newer_version_is_needed_and_runs_on() {
    let aws = Aws::replay(&["register", "online", "report"]).await;
    aws.accept_from("99.0.0");
    let home = tempfile::tempdir().unwrap();
    register(&aws, home.path(), TUNNEL, "home").await;
    let mut agent = Agent::start(&aws, home.path());

    let own = env!("CARGO_PKG_VERSION");
    let line = format!(
        "home: a newer zae-tunnel is needed: this one is {own}, and its broker accepts 99.0.0 \
         or newer"
    );
    let first = agent.until(&line).await;
    // It runs on, and takes up another tunnel.
    register(&aws, home.path(), "id-of-second", "second").await;
    let rest = agent.until("second: online").await;
    agent.program.kill().await.unwrap();

    let told = [first, rest].concat();
    assert_eq!(told.iter().filter(|it| **it == line).count(), 1);
    aws.assert_as_recorded();
}

#[tokio::test]
async fn a_session_is_closed_and_a_recording_holds_no_secret() {
    let aws = Aws::replay(&["register", "session", "report"]).await;
    let home = tempfile::tempdir().unwrap();
    register(&aws, home.path(), TUNNEL, "home").await;
    let file = home.path().join("recording.jsonl");
    let mut command = program(&aws, home.path(), &["agent", "run"]);
    command.env("ZAE_TUNNEL_RECORD", &file);
    let mut program = command.spawn().unwrap();
    let printed = BufReader::new(program.stdout.take().unwrap()).lines();
    let mut agent = Agent { program, printed };

    let line = "home: closed a session of type Standard_Stream";
    let printed = agent.until(line).await.join("\n");
    agent.program.kill().await.unwrap();

    aws.assert_as_recorded();
    let recorded = fs::read_to_string(&file).unwrap();
    assert!(recorded.contains("Terminating"), "{recorded}");
    for secret in &aws.state().secrets {
        assert!(!printed.contains(secret), "{secret} is in {printed}");
        assert!(!recorded.contains(secret), "{secret} is in {recorded}");
    }
}

#[tokio::test]
async fn a_node_changes_its_key_once_for_a_check_and_is_online_with_the_new_one() {
    let aws = Aws::replay(&["register", "online", "report", "key-changed"]).await;
    let home = tempfile::tempdir().unwrap();
    register(&aws, home.path(), TUNNEL, "home").await;
    let file = home
        .path()
        .join("tunnels")
        .join(TUNNEL)
        .join("registration.json");
    let before = fs::read_to_string(&file).unwrap();
    let mut command = program(&aws, home.path(), &["agent", "run"]);
    command.env("ZAE_TUNNEL_NEW_KEY", "1");
    let mut agent = Agent::of(&mut command);

    // In whichever order.
    let changed = "home: its node has a new key, which AWS took";
    if !agent
        .until("home: online")
        .await
        .iter()
        .any(|it| it == changed)
    {
        agent.until(changed).await;
    }
    agent.program.kill().await.unwrap();

    aws.assert_as_recorded();
    assert_eq!(aws.state().asked("UpdateManagedInstancePublicKey").len(), 1);
    assert_ne!(fs::read_to_string(&file).unwrap(), before);
}

#[tokio::test]
async fn how_long_a_sessions_client_may_not_be_heard_is_set_for_a_test() {
    let aws = Aws::replay(&["register", "session", "report"]).await;
    let home = tempfile::tempdir().unwrap();
    register(&aws, home.path(), TUNNEL, "home").await;
    let mut command = program(&aws, home.path(), &["agent", "run"]);
    command.env("ZAE_TUNNEL_UNHEARD", "1");
    let mut agent = Agent::of(&mut command);

    agent.start_session(&aws, "home").await;

    // Well before its handshake would have taken too long.
    let line = "home: let nobody into a session: its client was not heard from for too long";
    let began = std::time::Instant::now();
    agent.until(line).await;
    assert!(
        began.elapsed() < Duration::from_secs(8),
        "{:?}",
        began.elapsed()
    );
    agent.program.kill().await.unwrap();

    let variables = [
        "ZAE_TUNNEL_UNHEARD",
        "ZAE_TUNNEL_IDLE",
        "ZAE_TUNNEL_DEREGISTERED",
    ];
    for (variable, wrong) in variables
        .into_iter()
        .flat_map(|variable| ["0", "twenty", "-1"].map(|wrong| (variable, wrong)))
    {
        let mut program = program(&aws, home.path(), &["agent", "run"]);
        program.env(variable, wrong);
        let run = with_input(program, "").await;
        assert!(!run.succeeded, "{variable}={wrong}");
        assert_eq!(
            run.stderr,
            format!("{variable} is no whole number of seconds above zero\n")
        );
    }
}

#[tokio::test]
async fn what_stands_in_for_aws_is_on_this_machine() {
    let aws = Aws::replay(&[]).await;
    let home = tempfile::tempdir().unwrap();
    for elsewhere in [
        "http://203.0.113.7",
        "http://localhost",
        "https://127.0.0.1",
        "http://127.0.0.1@203.0.113.7",
        "127.0.0.1:80",
    ] {
        let mut program = program(&aws, home.path(), &["agent", "run"]);
        program.env("ZAE_TUNNEL_ENDPOINT", elsewhere);
        let run = with_input(program, "").await;
        assert!(!run.succeeded, "{elsewhere}");
        assert_eq!(
            run.stderr,
            "ZAE_TUNNEL_ENDPOINT is no address of this machine\n"
        );
    }
}

#[cfg(unix)]
#[tokio::test]
async fn what_proves_the_device_is_in_the_users_own_configuration_folder_and_theirs_alone() {
    use std::os::unix::fs::PermissionsExt;

    let aws = Aws::replay(&["register"]).await;
    let home = tempfile::tempdir().unwrap();
    let mut program = program(&aws, home.path(), &["create"]);
    program
        .env_remove("ZAE_TUNNEL_CONFIG_DIR")
        .env("HOME", home.path());
    let run = with_input(program, &code(TUNNEL, "home").secret()).await;
    assert!(run.succeeded, "{run:?}");

    let folder = home.path().join(if cfg!(target_os = "macos") {
        "Library/Application Support/zae-tunnel"
    } else {
        ".config/zae-tunnel"
    });
    let found = under(&folder.join("tunnels"));
    assert_eq!(found.len(), 2, "{found:?}");
    for path in &found {
        let mode = fs::metadata(path).unwrap().permissions().mode() & 0o777;
        let expected = if path.is_dir() { 0o700 } else { 0o600 };
        assert_eq!(mode, expected, "{path:?}");
    }
    for folder in [&folder, &folder.join("tunnels")] {
        let mode = fs::metadata(folder).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700, "{folder:?}");
    }
}

/// No variable moves the local profile folder, so this is the real one.
#[cfg(windows)]
#[tokio::test]
async fn what_proves_the_device_is_in_the_local_profile_folder_and_its_users_alone() {
    let aws = Aws::replay(&["register"]).await;
    let home = tempfile::tempdir().unwrap();
    // A tunnel of its own, whatever else is registered here.
    let tunnel = format!("test-{}", std::process::id());
    let mut program = program(&aws, home.path(), &["create"]);
    program.env_remove("ZAE_TUNNEL_CONFIG_DIR");
    let run = with_input(program, &code(&tunnel, "home").secret()).await;
    let local = std::env::var_os("LOCALAPPDATA").expect("there is a local profile folder");
    let folder = Path::new(&local)
        .join("zae-tunnel")
        .join("tunnels")
        .join(tunnel);
    let found = under(&folder);

    let script = "$ErrorActionPreference = 'Stop'; \
        'me ' + [Security.Principal.WindowsIdentity]::GetCurrent().User.Value; \
        (Get-Acl -LiteralPath $env:ZAE_TEST_FILE).GetAccessRules($true, $true, \
        [Security.Principal.SecurityIdentifier]) | ForEach-Object { \
        \"$($_.AccessControlType) $($_.IdentityReference.Value)\" }";
    let mut rules = Vec::new();
    for path in found.iter().filter(|path| path.is_file()) {
        let output = Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", script])
            .env("ZAE_TEST_FILE", path)
            .output()
            .await
            .unwrap();
        rules.push((output.status, String::from_utf8(output.stdout).unwrap()));
    }
    fs::remove_dir_all(&folder).unwrap();

    assert!(run.succeeded, "{run:?}");
    let [(status, printed)] = &rules[..] else {
        panic!("{rules:?}");
    };
    assert!(status.success(), "{printed}");
    let mut lines = printed.lines();
    let me = lines.next().unwrap().strip_prefix("me ").unwrap();
    let allowed: Vec<_> = lines
        .filter_map(|line| line.strip_prefix("Allow "))
        .collect();
    assert!(!allowed.is_empty(), "{printed}");
    // The person, the system and the administrators.
    for who in allowed {
        assert!(
            [me, "S-1-5-18", "S-1-5-32-544"].contains(&who),
            "{who} in {printed}"
        );
    }
}

/// All that is in a folder, at any depth.
fn under(folder: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            found.extend(under(&path));
        }
        found.push(path);
    }
    found.sort();
    found
}

/// As a person pastes it, at a terminal.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_code_is_not_shown_at_a_terminal() {
    use std::{
        ffi::OsStr,
        fs::File,
        io::{Read, Write},
        os::{fd::AsFd, unix::ffi::OsStrExt},
        sync::mpsc,
        thread,
    };

    use rustix::{
        pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt},
        termios::{LocalModes, tcgetattr},
    };

    let aws = Aws::replay(&["register"]).await;
    let home = tempfile::tempdir().unwrap();
    let terminal = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY).unwrap();
    grantpt(&terminal).unwrap();
    unlockpt(&terminal).unwrap();
    let name = ptsname(&terminal, Vec::new()).unwrap();
    let other_end = File::options()
        .read(true)
        .write(true)
        .open(OsStr::from_bytes(name.as_bytes()))
        .unwrap();
    let mut program = program(&aws, home.path(), &["create"]);
    program
        .stdin(other_end.try_clone().unwrap())
        .stdout(other_end.try_clone().unwrap())
        .stderr(other_end);
    // Between the two processes, it calls the system only.
    unsafe {
        program.pre_exec(|| {
            rustix::process::setsid()?;
            rustix::process::ioctl_tiocsctty(std::io::stdin().as_fd())?;
            Ok(())
        });
    }
    let mut running = program.spawn().unwrap();
    // This end of the other end is closed with it.
    drop(program);

    let mut person = File::from(terminal);
    let mut screen = person.try_clone().unwrap();
    let (shown, seen) = mpsc::channel();
    // It ends when the program does.
    thread::spawn(move || {
        let mut bytes = [0; 4096];
        while let Ok(count @ 1..) = screen.read(&mut bytes) {
            let text = String::from_utf8_lossy(&bytes[..count]).into_owned();
            let _ = shown.send(text);
        }
    });
    let mut screen = String::new();
    let next = |screen: &mut String| {
        let text = seen.recv_timeout(Duration::from_secs(10));
        text.map(|text| screen.push_str(&text)).is_ok()
    };
    while !screen.contains("not shown") {
        assert!(next(&mut screen), "{screen:?}");
    }
    // The prompt is there first, and a person is not that fast.
    for _ in 0..100 {
        let modes = tcgetattr(&person).unwrap().local_modes;
        if !modes.contains(LocalModes::ECHO) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let code = code(TUNNEL, "home").secret();
    person.write_all(format!("{code}\n").as_bytes()).unwrap();
    let ended = timeout(Duration::from_secs(20), running.wait()).await;
    assert!(ended.unwrap().unwrap().success());
    while !screen.contains("zae-tunnel agent run") {
        assert!(next(&mut screen), "{screen:?}");
    }

    assert!(
        screen.contains("Registered broker.example/home on this machine."),
        "{screen:?}"
    );
    // Not a piece of it.
    assert!(!screen.contains(&code[..8]), "{screen:?}");
}

/// Runs `zae-tunnel service`.
async fn service(aws: &Aws, home: &Path, arguments: &[&str]) -> Run {
    let arguments = [&["service"], arguments].concat();
    with_input(program(aws, home, &arguments), "").await
}

/// What such a run says when it succeeds.
async fn said(aws: &Aws, home: &Path, arguments: &[&str]) -> String {
    let run = service(aws, home, arguments).await;
    assert!(run.succeeded && run.stderr.is_empty(), "{run:?}");
    run.stdout
}

/// What such a run says when it fails.
async fn refused(aws: &Aws, home: &Path, arguments: &[&str]) -> String {
    let run = service(aws, home, arguments).await;
    assert!(!run.succeeded && run.stdout.is_empty(), "{run:?}");
    run.stderr
}

/// What `show` says of a tunnel of broker.example registered on a device with no
/// sign-in, with its services' lines.
fn shown(name: &str, services: &str) -> String {
    allowing(name, services, "none")
}

/// The same, where these are the targets that its owner may add a service to from
/// elsewhere.
fn allowing(name: &str, services: &str, allowed: &str) -> String {
    format!(
        "broker.example/{name}  registered on this machine, its state unknown\n{services}\
         Encryption: any\nTargets its owner may add a service to from elsewhere: {allowed}\n"
    )
}

#[tokio::test]
async fn service_add_adds_a_service_on_this_machine_and_refuses_a_name_the_tunnel_has() {
    let aws = Aws::replay(&["register"]).await;
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    register(&aws, home, TUNNEL, "home").await;
    let asked = aws.state().asked.len();

    let added = said(&aws, home, &["add", "home", "web", "8080"]).await;

    assert_eq!(
        added,
        "Added web to broker.example/home on this machine, to 127.0.0.1:8080.\n\
         To serve it: zae-tunnel agent run\n"
    );
    let web = "  web  127.0.0.1:8080  plain access off\n";
    assert_eq!(show(&aws, home, "home").await, shown("home", web));
    assert_eq!(
        refused(&aws, home, &["add", "broker.example/home", "web", "81"]).await,
        "broker.example/home has a service web already, to 127.0.0.1:8080\n\
         To change it: zae-tunnel service set broker.example/home web 127.0.0.1:81\n"
    );
    assert_eq!(show(&aws, home, "home").await, shown("home", web));
    // Nothing of it is asked of anybody.
    assert_eq!(aws.state().asked.len(), asked);
}

#[tokio::test]
async fn service_set_gives_a_service_another_target_on_this_machine() {
    let aws = Aws::replay(&["register"]).await;
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    register(&aws, home, TUNNEL, "home").await;
    said(&aws, home, &["add", "home", "web", "8080"]).await;
    let asked = aws.state().asked.len();

    let set = said(&aws, home, &["set", "home", "web", "NAS:9090"]).await;

    assert_eq!(
        set,
        "Changed web of broker.example/home on this machine from 127.0.0.1:8080 to \
         nas:9090.\nTo serve it: zae-tunnel agent run\n"
    );
    assert_eq!(
        show(&aws, home, "home").await,
        shown("home", "  web  nas:9090  plain access off\n")
    );
    assert_eq!(aws.state().asked.len(), asked);
}

#[tokio::test]
async fn service_set_turns_plain_access_on_and_off_on_this_machine_with_or_without_a_target() {
    let aws = Aws::replay(&["register"]).await;
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    register(&aws, home, TUNNEL, "home").await;
    said(&aws, home, &["add", "home", "echo", "9000"]).await;
    said(&aws, home, &["add", "home", "web", "8080"]).await;
    let asked = aws.state().asked.len();
    let next = "To serve it: zae-tunnel agent run\n";
    let warning = |target: &str| {
        format!(
            "It skips the encryption and the grant: AWS can read and alter what a plain session \
             carries, and whoever your AWS account lets start a session to this machine reaches \
             {target}."
        )
    };
    let off = "To turn it off: zae-tunnel service set broker.example/home echo --plain-access off";

    let on = said(&aws, home, &["set", "home", "echo", "--plain-access", "on"]).await;

    assert_eq!(
        on,
        format!(
            "Turned on plain access to echo of broker.example/home on this machine. {}\n\
             {off}\n{next}",
            warning("127.0.0.1:9000")
        )
    );
    let services = "  echo  127.0.0.1:9000  plain access on\n  \
                    web  127.0.0.1:8080  plain access off\n";
    assert_eq!(show(&aws, home, "home").await, shown("home", services));
    // A change of the target leaves it on, and says so.
    assert_eq!(
        said(&aws, home, &["set", "home", "echo", "9001"]).await,
        format!(
            "Changed echo of broker.example/home on this machine from 127.0.0.1:9000 to \
             127.0.0.1:9001. Plain access to it is on.\n{next}"
        )
    );
    // Both at once.
    let both = ["set", "home", "echo", "9002", "--plain-access", "off"];
    assert_eq!(
        said(&aws, home, &both).await,
        format!(
            "Changed echo of broker.example/home on this machine from 127.0.0.1:9001 to \
             127.0.0.1:9002, and turned off plain access to it.\n{next}"
        )
    );
    let both = ["set", "home", "echo", "--plain-access", "on", "9003"];
    assert_eq!(
        said(&aws, home, &both).await,
        format!(
            "Changed echo of broker.example/home on this machine from 127.0.0.1:9002 to \
             127.0.0.1:9003, and turned on plain access to it. {}\n{off}\n{next}",
            warning("127.0.0.1:9003")
        )
    );
    // Then the deployment's own document names neither.
    let two = said(&aws, home, &["set", "home", "web", "--plain-access", "on"]).await;
    let says = "2 services of broker.example/home have plain access: a plain session has to \
                name one by the port of its target.\n";
    assert!(two.contains(says), "{two}");
    said(&aws, home, &["set", "home", "web", "--plain-access", "off"]).await;
    assert_eq!(
        said(
            &aws,
            home,
            &["set", "home", "echo", "--plain-access", "off"]
        )
        .await,
        format!("Turned off plain access to echo of broker.example/home on this machine.\n{next}")
    );
    let services = "  echo  127.0.0.1:9003  plain access off\n  \
                    web  127.0.0.1:8080  plain access off\n";
    assert_eq!(show(&aws, home, "home").await, shown("home", services));
    // The switch says what it gives up, where a person looks it up.
    let help = said(&aws, home, &["set", "--help"]).await;
    let help = help.split_whitespace().collect::<Vec<_>>().join(" ");
    for part in ["skips the encryption and the grant", "off until"] {
        assert!(help.contains(part), "{help}");
    }
    // Nothing of it is asked of anybody.
    assert_eq!(aws.state().asked.len(), asked);
}

#[tokio::test]
async fn service_set_refuses_a_name_the_tunnel_has_not_and_a_call_that_changes_nothing() {
    let aws = Aws::replay(&["register"]).await;
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    register(&aws, home, TUNNEL, "home").await;
    said(&aws, home, &["add", "home", "web", "8080"]).await;
    let web = shown("home", "  web  127.0.0.1:8080  plain access off\n");

    assert_eq!(
        refused(&aws, home, &["set", "home", "ssh", "22"]).await,
        "broker.example/home has no service ssh\n\
         To add it: zae-tunnel service add broker.example/home ssh 127.0.0.1:22\n"
    );
    let plain = ["set", "home", "ssh", "--plain-access", "on"];
    assert_eq!(
        refused(&aws, home, &plain).await,
        "broker.example/home has no service ssh\n\
         To add it: zae-tunnel service add broker.example/home ssh TARGET\n"
    );
    assert_eq!(
        refused(&aws, home, &["set", "home", "web"]).await,
        "nothing to change: give the service another TARGET, --plain-access on|off, or both\n"
    );
    for arguments in [
        &["set", "home", "web", "--plain-access"][..],
        &["set", "home", "web", "--plain-access", "yes"],
    ] {
        refused(&aws, home, arguments).await;
    }
    assert_eq!(
        refused(
            &aws,
            home,
            &["add", "home", "db", "5432", "--plain-access", "on"]
        )
        .await,
        "service add sets no plain access, and nothing is changed: add the service, then \
         zae-tunnel service set broker.example/home db --plain-access on\n"
    );

    assert_eq!(show(&aws, home, "home").await, web);
}

#[tokio::test]
async fn service_remove_removes_a_service_on_this_machine() {
    let aws = Aws::replay(&["register"]).await;
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    register(&aws, home, TUNNEL, "home").await;
    said(&aws, home, &["add", "home", "web", "8080"]).await;
    said(&aws, home, &["add", "home", "six", "[::1]:80"]).await;
    let asked = aws.state().asked.len();

    let removed = said(&aws, home, &["remove", "home", "web"]).await;

    assert_eq!(
        removed,
        "Removed web from broker.example/home on this machine, which led to 127.0.0.1:8080.\n\
         No agent runs on this machine.\n"
    );
    let six = shown("home", "  six  [::1]:80  plain access off\n");
    assert_eq!(show(&aws, home, "home").await, six);
    assert_eq!(
        refused(&aws, home, &["remove", "home", "web"]).await,
        "broker.example/home has no service web\n"
    );
    assert_eq!(show(&aws, home, "home").await, six);
    assert_eq!(aws.state().asked.len(), asked);
}

#[tokio::test]
async fn service_allow_and_disallow_keep_the_targets_that_may_be_added_from_elsewhere() {
    let aws = Aws::replay(&["register"]).await;
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    register(&aws, home, TUNNEL, "home").await;
    let asked = aws.state().asked.len();
    // None at first.
    assert_eq!(
        show(&aws, home, "home").await,
        shown("home", "  no services\n")
    );

    let allowed = said(&aws, home, &["allow", "home", "8080"]).await;

    assert_eq!(
        allowed,
        "Allowed 127.0.0.1:8080 for broker.example/home on this machine: its owner may add a \
         service to it from elsewhere.\n"
    );
    said(&aws, home, &["allow", "broker.example/home", "NAS:9090"]).await;
    assert_eq!(
        said(&aws, home, &["allow", "home", "127.0.0.1:8080"]).await,
        "127.0.0.1:8080 is allowed for broker.example/home already.\n"
    );
    assert_eq!(
        show(&aws, home, "home").await,
        allowing("home", "  no services\n", "127.0.0.1:8080, nas:9090")
    );

    let disallowed = said(&aws, home, &["disallow", "home", "8080"]).await;

    assert_eq!(
        disallowed,
        "Disallowed 127.0.0.1:8080 for broker.example/home on this machine: its owner may add no \
         service to it from elsewhere.\n"
    );
    assert_eq!(
        refused(&aws, home, &["disallow", "home", "8080"]).await,
        "127.0.0.1:8080 is not allowed for broker.example/home: nothing is changed\n"
    );
    assert_eq!(
        show(&aws, home, "home").await,
        allowing("home", "  no services\n", "nas:9090")
    );
    // Somewhere else, which is no device of it, each is refused.
    for arguments in [
        &["allow", "third.example/home", "8080"][..],
        &["disallow", "third.example/home", "8080"],
    ] {
        assert_eq!(
            refused(&aws, home, arguments).await,
            "third.example/home is not registered on this machine: the targets that its owner \
             may add a service to from elsewhere are allowed at its device alone\n",
            "{arguments:?}"
        );
    }
    for target in ["0", "http://localhost:8080"] {
        let why = refused(&aws, home, &["allow", "home", target]).await;
        assert!(why.contains("as in 8080, localhost:3000"), "{why}");
    }
    // Nothing of it is asked of anybody.
    assert_eq!(aws.state().asked.len(), asked);
}

#[tokio::test]
async fn service_disallow_removes_the_services_from_elsewhere_that_lead_to_it_and_says_so() {
    let aws = Aws::replay(&["register", "online", "report"]).await;
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    register(&aws, home, TUNNEL, "home").await;
    said(&aws, home, &["allow", "home", "8080"]).await;
    said(&aws, home, &["allow", "home", "3000"]).await;
    // One set on the device leads there too, and stays.
    said(&aws, home, &["add", "home", "db", "8080"]).await;
    for (id, name, port) in [
        ("asked-1", "web", 8080),
        ("asked-2", "api", 8080),
        ("asked-3", "ui", 3000),
    ] {
        aws.ask(
            json!({"id": id, "change": "add", "name": name, "host": "127.0.0.1", "port": port}),
        );
    }
    let mut agent = Agent::start(&aws, home);
    let reported = |names: &'static [&'static str]| {
        move |state: &replay::Inner| {
            let reports = state.asked("POST report");
            reports.last().is_some_and(|it| {
                let services = it.body["services"].as_array().unwrap();
                let all: Vec<_> = services
                    .iter()
                    .map(|it| it["name"].as_str().unwrap())
                    .collect();
                all == names
            })
        }
    };
    aws.until(
        "it reports what was added from elsewhere",
        reported(&["api", "db", "ui", "web"]),
    )
    .await;

    let disallowed = said(&aws, home, &["disallow", "home", "8080"]).await;

    assert_eq!(
        disallowed,
        "Disallowed 127.0.0.1:8080 for broker.example/home on this machine: its owner may add no \
         service to it from elsewhere.\n\
         Removed api and web, which were added from elsewhere and led to it.\n\
         The agent that runs on this machine stops serving them within seconds.\n"
    );
    aws.until(
        "it reports them gone at its next look",
        reported(&["db", "ui"]),
    )
    .await;
    assert_eq!(
        show(&aws, home, "home").await,
        allowing(
            "home",
            "  db  127.0.0.1:8080  plain access off\n  \
             ui  127.0.0.1:3000  added from elsewhere  plain access off\n",
            "127.0.0.1:3000"
        )
    );
    agent.program.kill().await.unwrap();
    aws.assert_as_recorded();
}

#[tokio::test]
async fn a_service_command_names_the_tunnel_as_broker_tunnel_and_a_bare_name_is_the_one_here() {
    let aws = Aws::replay(&["register"]).await;
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    for (broker, id, name) in [
        ("https://broker.example", TUNNEL, "home"),
        ("https://other.example", "id-of-other-home", "home"),
        ("https://broker.example", "id-of-desk", "desk"),
    ] {
        let run = register_at(&aws, home, broker, id, name).await;
        assert!(run.succeeded, "{run:?}");
    }
    let asked = aws.state().asked.len();

    // With nobody signed in, a bare name is the one tunnel of that name registered here.
    let added = said(&aws, home, &["add", "desk", "web", "8080"]).await;

    assert!(
        added.starts_with("Added web to broker.example/desk on this machine"),
        "{added}"
    );
    // Two of one name, from two brokers, are each named in full.
    let several = "more than one tunnel named home is registered on this machine: name it in \
                   full, as one of:\n  broker.example/home\n  other.example/home\n";
    for arguments in [
        &["add", "home", "web", "8080"][..],
        &["set", "home", "web", "8081"],
        &["remove", "home", "web"],
    ] {
        assert_eq!(
            refused(&aws, home, arguments).await,
            several,
            "{arguments:?}"
        );
    }
    let other = said(&aws, home, &["add", "other.example/home", "ssh", "22"]).await;
    assert!(
        other.starts_with("Added ssh to other.example/home on this machine"),
        "{other}"
    );
    let url = said(
        &aws,
        home,
        &["set", "https://other.example/home", "ssh", "2222"],
    )
    .await;
    assert!(
        url.starts_with("Changed ssh of other.example/home on this machine"),
        "{url}"
    );
    assert_eq!(
        show(&aws, home, "other.example/home").await,
        "other.example/home  registered on this machine, its state unknown\n  \
         ssh  127.0.0.1:2222  plain access off\n\
         Encryption: any\nTargets its owner may add a service to from elsewhere: none\n"
    );
    assert_eq!(
        show(&aws, home, "broker.example/home").await,
        shown("home", "  no services\n")
    );
    // None of that name here, and one of a broker that registered none here.
    let none = "no tunnel named shed is registered on this machine, and you are signed in to \
                no broker\nTo sign in: zae-tunnel auth login BROKER\n";
    for arguments in [
        &["add", "shed", "web", "8080"][..],
        &["set", "shed", "web", "8080"],
        &["set", "shed", "web", "--plain-access", "on"],
        &["remove", "shed", "web"],
    ] {
        assert_eq!(refused(&aws, home, arguments).await, none, "{arguments:?}");
    }
    // One registered elsewhere is asked of its broker, as the person signed in there.
    for arguments in [
        &["add", "third.example/home", "web", "8080"][..],
        &["set", "third.example/home", "web", "8080"],
        &["remove", "third.example/home", "web"],
    ] {
        assert_eq!(
            refused(&aws, home, arguments).await,
            "sign-in needed: not signed in to https://third.example\n\
             To sign in: zae-tunnel auth login third.example\n",
            "{arguments:?}"
        );
    }
    // A device asks nobody for any of it.
    assert_eq!(aws.state().asked.len(), asked);
}

/// What `show` says of a tunnel.
async fn show(aws: &Aws, home: &Path, tunnel: &str) -> String {
    let run = command(aws, home, &["show", tunnel]).await;
    assert!(run.succeeded && run.stderr.is_empty(), "{run:?}");
    run.stdout
}

#[tokio::test]
async fn what_is_no_name_or_no_target_is_refused_with_what_one_is() {
    let aws = Aws::replay(&["register"]).await;
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    register(&aws, home, TUNNEL, "home").await;

    for name in ["Web", "my_app", "", "a b"] {
        let why = refused(&aws, home, &["add", "home", name, "8080"]).await;
        assert!(why.contains("up to 63 lower case letters"), "{why}");
    }
    for target in ["0", "nas", "http://localhost:8080", "::1:80", "127.1:80"] {
        let why = refused(&aws, home, &["add", "home", "web", target]).await;
        assert!(why.contains("as in 8080, localhost:3000"), "{why}");
        let why = refused(&aws, home, &["set", "home", "web", target]).await;
        assert!(why.contains("as in 8080, localhost:3000"), "{why}");
    }
    // Many at once, as from as many terminals.
    for at in (0..64).step_by(8) {
        let names: Vec<_> = (at..at + 8).map(|at| format!("m{at}")).collect();
        let runs = names.iter().map(|name| {
            let arguments = ["service", "add", "home", name, "8080"];
            program(&aws, home, &arguments).spawn().unwrap()
        });
        for run in runs.collect::<Vec<_>>() {
            let run = run.wait_with_output().await.unwrap();
            assert!(run.status.success(), "{run:?}");
        }
    }
    assert_eq!(
        refused(&aws, home, &["add", "home", "one-more", "8080"]).await,
        "a tunnel has at most 64 services\n"
    );
    // None of those at the same time was lost.
    let shown = show(&aws, home, "home").await;
    // Its name, its services, the encryption it requires, and the targets that may be
    // added from elsewhere.
    assert_eq!(shown.lines().count(), 1 + 64 + 2, "{shown}");
}

#[tokio::test]
async fn a_service_that_is_added_or_removed_while_the_agent_runs_is_reported_with_no_restart() {
    let aws = Aws::replay(&["register", "online", "report"]).await;
    let home = tempfile::tempdir().unwrap();
    register(&aws, home.path(), TUNNEL, "home").await;
    let mut agent = Agent::start(&aws, home.path());
    agent.until("home: online").await;

    let added = said(&aws, home.path(), &["add", "home", "web", "8080"]).await;

    assert_eq!(
        added,
        "Added web to broker.example/home on this machine, to 127.0.0.1:8080.\n\
         The agent that runs on this machine takes it up within seconds.\n"
    );
    aws.until("it is reported", |state| {
        let web = serde_json::json!([{"name": "web", "host": "127.0.0.1", "port": 8080}]);
        let reports = state.asked("POST report");
        reports.iter().any(|it| it.body["services"] == web)
    })
    .await;
    let removed = said(&aws, home.path(), &["remove", "home", "web"]).await;
    assert_eq!(
        removed,
        "Removed web from broker.example/home on this machine, which led to 127.0.0.1:8080.\n\
         The agent that runs on this machine stops serving it within seconds.\n"
    );
    aws.until("its removal is reported", |state| {
        let reports = state.asked("POST report");
        reports
            .last()
            .is_some_and(|it| it.body["services"] == json!([]))
    })
    .await;
    agent.program.kill().await.unwrap();
    aws.assert_as_recorded();
}

#[tokio::test]
async fn set_encryption_while_the_agent_runs_is_taken_up_and_reported_with_no_restart() {
    let aws = Aws::replay(&["register", "online", "report"]).await;
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    register(&aws, home, TUNNEL, "home").await;
    let mut agent = Agent::start(&aws, home);
    agent.until("home: online").await;
    let reported = |protocols: serde_json::Value| {
        move |state: &replay::Inner| {
            let reports = state.asked("POST report");
            let last = reports.last();
            last.is_some_and(|it| it.body["protocols"] == protocols)
        }
    };
    let first = "Noise_IK_25519_ChaChaPoly_SHA256";
    let second = "Noise_IKhfs_25519+MLKEM768_ChaChaPoly_SHA256";
    aws.until("it is reported", reported(json!([second, first])))
        .await;

    let hybrid = command(&aws, home, &["set", "home", "--encryption", "hybrid"]).await;
    assert!(hybrid.succeeded && hybrid.stderr.is_empty(), "{hybrid:?}");
    let hybrid = hybrid.stdout;

    assert!(
        hybrid.starts_with(
            "Set broker.example/home on this machine to require the hybrid key exchange: "
        ),
        "{hybrid}"
    );
    assert!(
        hybrid.ends_with("\nThe agent that runs on this machine takes it up within seconds.\n"),
        "{hybrid}"
    );
    agent
        .until("home: requires the hybrid key exchange of every session with the tunnel layer, as its broker now knows; a plain session has no encryption, whatever it requires")
        .await;
    aws.until("hybrid is reported", reported(json!([second])))
        .await;
    let serves = "It serves:\n  broker.example/home  encryption hybrid\n    no services\n";
    status_when(&aws, home, |said| said.ends_with(serves)).await;
    let any = command(&aws, home, &["set", "home", "--encryption", "any"]).await;
    assert!(any.succeeded && any.stderr.is_empty(), "{any:?}");
    let any = any.stdout;
    assert!(
        any.starts_with("Set broker.example/home on this machine to take "),
        "{any}"
    );
    agent
        .until("home: takes a session of either encryption protocol, as its broker now knows")
        .await;
    aws.until("any is reported", reported(json!([second, first])))
        .await;
    agent.program.kill().await.unwrap();
    aws.assert_as_recorded();
}

#[tokio::test]
async fn a_list_that_is_broken_by_hand_is_not_written_over() {
    let aws = Aws::replay(&["register"]).await;
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    register(&aws, home, TUNNEL, "home").await;
    register(&aws, home, "id-of-desk", "desk").await;
    said(&aws, home, &["add", "home", "web", "8080"]).await;
    let file = home.join("tunnels").join(TUNNEL).join("services.json");
    let broken = fs::read_to_string(&file)
        .unwrap()
        .replace("web", "We\\u001bb");
    fs::write(&file, &broken).unwrap();

    for arguments in [
        &["add", "home", "ssh", "22"][..],
        &["set", "home", "web", "22"],
        &["set", "home", "web", "--plain-access", "on"],
        &["remove", "home", "web"],
    ] {
        let why = refused(&aws, home, arguments).await;

        assert!(why.starts_with("nothing is changed: "), "{why}");
        assert!(why.contains("services.json"), "{why}");
        assert!(why.contains("a service's name is"), "{why}");
        assert!(
            why.ends_with("\nMend the file, or remove it to start with no services.\n"),
            "{why}"
        );
        assert!(!why.contains('\u{1b}'), "{why}");
        assert_eq!(fs::read_to_string(&file).unwrap(), broken);
    }
    let run = command(&aws, home, &["show", "home"]).await;
    assert!(run.succeeded, "{run:?}");
    assert!(
        run.stdout.starts_with(
            "broker.example/home  registered on this machine, its state unknown\n  \
             not readable: "
        ),
        "{run:?}"
    );
}

#[tokio::test]
async fn the_agent_reads_the_machines_configuration_and_takes_up_a_change() {
    let aws = Aws::replay(&[]).await;
    let home = tempfile::tempdir().unwrap();
    let file = home.path().join("agent.json");
    std::fs::write(&file, r#"{"rate_cap": 1000000}"#).unwrap();

    let mut agent = Agent::start(&aws, home.path());

    let says = "this machine: sends at most 1000000 bytes a second in a session";
    agent.until(says).await;
    std::fs::remove_file(&file).unwrap();
    agent.until("this machine: sends with no rate cap").await;
}

#[tokio::test]
async fn agent_set_sets_what_the_agent_sends_and_the_agent_that_runs_takes_it_up() {
    let aws = Aws::replay(&[]).await;
    let home = tempfile::tempdir().unwrap();
    let file = home.path().join("agent.json");

    let set = command(&aws, home.path(), &["agent", "set", "--rate-cap", "250000"]).await;
    assert!(set.succeeded, "{set:?}");
    assert_eq!(
        set.stdout,
        "The agent of this machine sends at most 250000 bytes a second in each session.\n\
         It takes this up when it runs: zae-tunnel agent run\n"
    );
    let mut agent = Agent::start(&aws, home.path());
    agent
        .until("this machine: sends at most 250000 bytes a second in a session")
        .await;

    let set = command(
        &aws,
        home.path(),
        &["agent", "set", "--rate-cap", "1000000"],
    )
    .await;
    assert!(set.succeeded, "{set:?}");
    assert_eq!(
        set.stdout,
        "The agent of this machine sends at most 1000000 bytes a second in each session.\n\
         The agent that runs takes this up within seconds, in its open sessions too.\n"
    );
    agent
        .until("this machine: sends at most 1000000 bytes a second in a session")
        .await;

    let off = command(&aws, home.path(), &["agent", "set", "--rate-cap", "off"]).await;
    assert!(off.succeeded, "{off:?}");
    assert!(
        off.stdout
            .starts_with("The agent of this machine sends with no rate cap.\n"),
        "{off:?}"
    );
    agent.until("this machine: sends with no rate cap").await;
    let kept = fs::read_to_string(&file).unwrap();

    for bad in ["0", "-1", "1MB", "OFF", ""] {
        let given = format!("--rate-cap={bad}");
        let refused = command(&aws, home.path(), &["agent", "set", &given]).await;
        assert!(!refused.succeeded, "{bad}: {refused:?}");
        let said = format!("error: invalid value '{bad}' for '--rate-cap <BYTES|off>'");
        assert!(refused.stderr.starts_with(&said), "{bad}: {refused:?}");
    }
    let nothing = command(&aws, home.path(), &["agent", "set"]).await;
    assert!(!nothing.succeeded, "{nothing:?}");
    assert_eq!(fs::read_to_string(&file).unwrap(), kept);

    // What a person broke by hand is theirs to mend.
    fs::write(&file, "{\"rate_cap\": 1000").unwrap();
    let refused = command(&aws, home.path(), &["agent", "set", "--rate-cap", "5"]).await;
    assert!(!refused.succeeded, "{refused:?}");
    assert!(
        refused.stderr.starts_with(&format!("{}: ", file.display())),
        "{refused:?}"
    );
    assert!(
        refused.stderr.ends_with(
            "\nIt is left as it is: mend it, or remove it, and set the rate cap again.\n"
        ),
        "{refused:?}"
    );
    assert_eq!(fs::read_to_string(&file).unwrap(), "{\"rate_cap\": 1000");

    // A name the agent does not know, it refuses, and with it the whole file.
    fs::write(&file, "{\"ratecap\": 5}").unwrap();
    let refused = command(&aws, home.path(), &["agent", "set", "--rate-cap", "5"]).await;
    assert!(!refused.succeeded, "{refused:?}");
    assert!(
        refused.stderr.contains("unknown field `ratecap`"),
        "{refused:?}"
    );
    assert_eq!(fs::read_to_string(&file).unwrap(), "{\"ratecap\": 5}");
}

/// Runs the program, with nothing on its standard input.
async fn command(aws: &Aws, home: &Path, arguments: &[&str]) -> Run {
    with_input(program(aws, home, arguments), "").await
}

/// What `agent status` says, in a home of its own where nothing is installed.
async fn status(aws: &Aws, home: &Path) -> String {
    let mut status = program(aws, home, &["agent", "status"]);
    // Where Linux and macOS look for what is installed.
    status.env("HOME", home);
    let run = with_input(status, "").await;
    assert!(run.succeeded && run.stderr.is_empty(), "{run:?}");
    run.stdout
}

/// What it says of an agent that is installed nowhere.
const NOT_INSTALLED: &str = "It is not installed, so it does not start when you log in. \
                             To install it: zae-tunnel agent install\n";

#[tokio::test]
async fn agent_status_with_no_agent_running_says_so_and_that_nothing_is_registered() {
    let aws = Aws::replay(&[]).await;
    let home = tempfile::tempdir().unwrap();

    let said = status(&aws, home.path()).await;

    assert_eq!(
        said,
        format!(
            "The agent of this machine does not run. To run it: zae-tunnel agent run\n\
             {NOT_INSTALLED}\
             It sends with no rate cap.\n\
             No tunnel is registered on this machine.\n"
        )
    );
    // Whoever asks is no agent.
    assert!(!home.path().join("agent-status.json").exists());
    assert!(aws.state().asked.is_empty());

    // What the agent would refuse is no cap it sends at.
    let file = home.path().join("agent.json");
    fs::write(&file, "{\"rate_cap\": 1000, \"x\": 1}").unwrap();
    let said = status(&aws, home.path()).await;
    let unread = format!(
        "Its rate cap cannot be read: {}: unknown field `x`",
        file.display()
    );
    assert!(said.contains(&unread), "{said}");
}

#[tokio::test]
async fn agent_status_says_what_the_agent_serves_once_it_can_write_it() {
    let aws = Aws::replay(&["register", "online", "report"]).await;
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    register(&aws, home, TUNNEL, "home").await;
    // Where the status file goes, something else is, so that the agent cannot write it.
    let file = home.join("agent-status.json");
    fs::create_dir(&file).unwrap();
    let mut agent = Agent::start(&aws, home);
    agent
        .until_start("this machine: what it serves cannot be written: ")
        .await;

    fs::remove_dir(&file).unwrap();

    let runs = format!("The agent of this machine runs.\n{NOT_INSTALLED}");
    let serves = "It sends with no rate cap.\nIt serves:\n  broker.example/home  encryption any\n    no services\n";
    status_until(&aws, home, &format!("{runs}{serves}")).await;
}

#[tokio::test]
async fn agent_status_with_no_agent_running_lists_what_is_registered_here_by_full_name() {
    let aws = Aws::replay(&["register"]).await;
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    for (broker, id, name) in [
        ("https://other.example", "id-of-other-home", "home"),
        ("https://broker.example", TUNNEL, "home"),
        ("https://broker.example", "id-of-desk", "desk"),
    ] {
        let run = register_at(&aws, home, broker, id, name).await;
        assert!(run.succeeded, "{run:?}");
    }
    said(&aws, home, &["add", "broker.example/home", "web", "8080"]).await;
    let set = command(&aws, home, &["agent", "set", "--rate-cap", "250000"]).await;
    assert!(set.succeeded, "{set:?}");
    let asked = aws.state().asked.len();

    let said = status(&aws, home).await;

    assert_eq!(
        said,
        format!(
            "The agent of this machine does not run. To run it: zae-tunnel agent run\n\
             {NOT_INSTALLED}\
             It sends at most 250000 bytes a second in each session.\n\
             Registered on this machine, which it serves when it runs:\n  \
             broker.example/desk  encryption any\n    no services\n  \
             broker.example/home  encryption any\n    web  127.0.0.1:8080\n  \
             other.example/home  encryption any\n    no services\n"
        )
    );
    assert_eq!(aws.state().asked.len(), asked);
}

/// Long enough for the agent's next two looks, at the period that the program takes from
/// `zae_tunnel_agent::Settings::default().look`, and a second more for what a run of the
/// program does before them.
fn two_looks() -> Duration {
    2 * zae_tunnel_agent::Settings::default().look + Duration::from_secs(1)
}

/// What `agent status` says once it says what is looked for.
async fn status_when(aws: &Aws, home: &Path, looked_for: impl Fn(&str) -> bool) -> String {
    let mut said = status(aws, home).await;
    let found = timeout(Duration::from_secs(20), async {
        while !looked_for(&said) {
            tokio::time::sleep(Duration::from_millis(200)).await;
            said = status(aws, home).await;
        }
    });
    assert!(found.await.is_ok(), "{said}");
    said
}

/// Waits until `agent status` says this, which it does after the agent's next look.
async fn status_until(aws: &Aws, home: &Path, expected: &str) {
    let mut said = String::new();
    let found = timeout(Duration::from_secs(20), async {
        while said != expected {
            tokio::time::sleep(Duration::from_millis(200)).await;
            said = status(aws, home).await;
        }
    });
    assert!(found.await.is_ok(), "{said}\nis not\n{expected}");
}

#[tokio::test]
async fn agent_status_says_what_the_running_agent_serves_as_of_its_last_look() {
    let aws = Aws::replay(&["register", "online", "report"]).await;
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    register(&aws, home, TUNNEL, "home").await;
    said(&aws, home, &["add", "home", "web", "8080"]).await;
    command(&aws, home, &["agent", "set", "--rate-cap", "250000"]).await;
    let mut agent = Agent::start(&aws, home);
    agent.until("home: online").await;
    let runs = format!("The agent of this machine runs.\n{NOT_INSTALLED}");
    let capped = "It sends at most 250000 bytes a second in each session.\n";
    let home_web = "  broker.example/home  encryption any\n    web  127.0.0.1:8080\n";

    status_until(&aws, home, &format!("{runs}{capped}It serves:\n{home_web}")).await;

    // What is registered meanwhile, it serves from its next look.
    register(&aws, home, "id-of-desk", "desk").await;
    agent.until("desk: online").await;
    let desk = "  broker.example/desk  encryption any\n    no services\n";
    status_until(
        &aws,
        home,
        &format!("{runs}{capped}It serves:\n{desk}{home_web}"),
    )
    .await;

    // A list broken by hand is not what it serves: it serves the last one it read.
    let file = home.join("tunnels").join(TUNNEL).join("services.json");
    fs::write(&file, "[{").unwrap();
    agent
        .until_start(
            "home: serves the services it had, if any, and requires of their encryption what it \
             did, or the hybrid key exchange where it had read none: ",
        )
        .await;
    command(&aws, home, &["agent", "set", "--rate-cap", "off"]).await;
    agent.until("this machine: sends with no rate cap").await;
    let uncapped = "It sends with no rate cap.\n";
    status_until(
        &aws,
        home,
        &format!("{runs}{uncapped}It serves:\n{desk}{home_web}"),
    )
    .await;

    // What an agent that has stopped wrote is no longer so.
    agent.program.kill().await.unwrap();
    agent.program.wait().await.unwrap();
    let stopped = status(&aws, home).await;
    assert!(
        stopped.starts_with(&format!(
            "The agent of this machine does not run. To run it: zae-tunnel agent run\n\
             {NOT_INSTALLED}{uncapped}\
             Registered on this machine, which it serves when it runs:\n{desk}  \
             broker.example/home\n    not readable: "
        )),
        "{stopped}"
    );
}

#[tokio::test]
async fn with_nobody_signed_in_a_bare_name_is_the_one_tunnel_of_that_name_registered_here() {
    let aws = Aws::replay(&["register"]).await;
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    let nothing = command(&aws, home, &["list"]).await;
    assert!(nothing.succeeded, "{nothing:?}");
    assert_eq!(
        nothing.stdout,
        "You are signed in to no broker, and no tunnel is registered on this machine.\n\
         To sign in: zae-tunnel auth login BROKER\n"
    );
    let none = "no tunnel named home is registered on this machine, and you are signed in to \
                no broker\nTo sign in: zae-tunnel auth login BROKER\n";
    assert_eq!(command(&aws, home, &["show", "home"]).await.stderr, none);
    for (broker, id, name) in [
        ("https://broker.example", TUNNEL, "home"),
        ("https://other.example", "id-of-other-home", "home"),
        ("https://broker.example", "id-of-desk", "desk"),
    ] {
        let run = register_at(&aws, home, broker, id, name).await;
        assert!(run.succeeded, "{run:?}");
    }
    said(&aws, home, &["add", "desk", "web", "8080"]).await;
    said(&aws, home, &["set", "desk", "web", "--plain-access", "on"]).await;
    let asked = aws.state().asked.len();

    let shown = command(&aws, home, &["show", "desk"]).await;

    assert!(shown.succeeded, "{shown:?}");
    assert_eq!(
        shown.stdout,
        "broker.example/desk  registered on this machine, its state unknown\n  \
         web  127.0.0.1:8080  plain access on\n\
         Encryption: any\nTargets its owner may add a service to from elsewhere: none\n"
    );
    let full = command(&aws, home, &["show", "broker.example/desk"]).await;
    assert_eq!(full.stdout, shown.stdout);
    // Two of one name, from two brokers.
    let several = command(&aws, home, &["show", "home"]).await;
    assert!(!several.succeeded, "{several:?}");
    assert_eq!(
        several.stderr,
        "more than one tunnel named home is registered on this machine: name it in full, as \
         one of:\n  broker.example/home\n  other.example/home\n"
    );
    let other = command(&aws, home, &["show", "https://other.example/home"]).await;
    assert_eq!(
        other.stdout,
        "other.example/home  registered on this machine, its state unknown\n  no services\n\
         Encryption: any\nTargets its owner may add a service to from elsewhere: none\n"
    );
    let barn = command(&aws, home, &["show", "barn"]).await;
    assert_eq!(barn.stderr, none.replace("home", "barn"));
    let listed = command(&aws, home, &["list"]).await;
    assert!(listed.succeeded, "{listed:?}");
    assert_eq!(
        listed.stdout,
        "  broker.example/desk  registered on this machine, its state unknown\n    \
         web  127.0.0.1:8080\n  \
         broker.example/home  registered on this machine, its state unknown\n    \
         no services\n  \
         other.example/home  registered on this machine, its state unknown\n    \
         no services\n"
    );
    // A device asks nobody for any of it.
    assert_eq!(aws.state().asked.len(), asked);
}

#[tokio::test]
async fn a_tunnel_is_named_by_any_address_of_its_broker_on_a_device_with_no_sign_in() {
    let aws = Aws::replay(&["register", "online", "report"]).await;
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    let aws_own = "https://abcde12345.execute-api.us-east-1.amazonaws.com";
    // Each address serves the broker's document, which lists them all.
    let all = ["https://broker.example", aws_own, "https://tunnel.example"];
    for address in &all[1..] {
        aws.document_at(address, &all);
    }
    let mut code = code(TUNNEL, "desk");
    code.addresses = vec!["https://broker.example".into(), aws_own.into()];
    let input = format!("{}\n", code.secret());
    let run = with_input(program(&aws, home, &["create"]), &input).await;
    assert!(run.succeeded, "{run:?}");

    // Under the host it was registered through, whatever it is named by.
    let shown = SHOWN_DESK;
    for name in [
        "desk",
        "broker.example/desk",
        "abcde12345.execute-api.us-east-1.amazonaws.com/desk",
        &format!("{aws_own}/desk"),
    ] {
        let run = command(&aws, home, &["show", name]).await;
        assert!(run.succeeded, "{name}: {run:?}");
        assert_eq!(run.stdout, shown, "{name}");
    }
    // An address that the broker did not name is another broker's.
    let custom = "tunnel.example/desk";
    let unknown = command(&aws, home, &["show", custom]).await;
    assert!(!unknown.succeeded, "{unknown:?}");

    // One that the broker names since is known once the agent reports to it.
    aws.broker_addresses(&all);
    let mut agent = Agent::start(&aws, home);
    agent.until("desk: online").await;
    aws.until("it is reported", |state| {
        !state.asked("POST report").is_empty()
    })
    .await;
    let known = timeout(Duration::from_secs(20), async {
        loop {
            let run = command(&aws, home, &["show", custom]).await;
            if run.succeeded {
                return run;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    });
    let known = known.await.expect("the address is never known");
    assert_eq!(known.stdout, shown);
    // And listed once, under the host it was registered through.
    let listed = command(&aws, home, &["list"]).await;
    assert_eq!(
        listed.stdout,
        "  broker.example/desk  registered on this machine, its state unknown\n    no services\n"
    );
    agent.program.kill().await.unwrap();
    aws.assert_as_recorded();
}

/// What `show` says of a tunnel registered here under `broker.example`, whatever it is
/// named by.
const SHOWN_DESK: &str = "broker.example/desk  registered on this machine, its state unknown\n  \
                          no services\nEncryption: any\nTargets its owner may add a service to from elsewhere: none\n";

#[tokio::test]
async fn a_device_keeps_an_address_its_code_gives_only_where_that_address_lists_its_broker() {
    let aws = Aws::replay(&["register"]).await;
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    // An address of the broker, whose own document lists it back; another broker's, whose
    // document lists that broker alone; and one that serves no document.
    let own = ["https://broker.example", "https://tunnel.example"];
    aws.document_at("https://tunnel.example", &own);
    aws.document_at("https://other.example", &["https://other.example"]);
    let mut code = code(TUNNEL, "desk");
    let named = [&own[..], &["https://other.example", "https://none.example"]].concat();
    code.addresses = named.iter().map(|it| it.to_string()).collect();
    let input = format!("{}\n", code.secret());

    let run = with_input(program(&aws, home, &["create"]), &input).await;

    assert!(run.succeeded, "{run:?}");
    let known = command(&aws, home, &["show", "tunnel.example/desk"]).await;
    assert!(known.succeeded, "{known:?}");
    assert_eq!(known.stdout, SHOWN_DESK);
    // A name under an address whose document does not list the broker is not its tunnel.
    for claimed in ["other.example/desk", "none.example/desk"] {
        let run = command(&aws, home, &["show", claimed]).await;
        assert!(!run.succeeded, "{claimed}: {run:?}");
        assert!(
            !run.stdout.contains("broker.example/desk"),
            "{claimed}: {run:?}"
        );
    }
    aws.assert_as_recorded();
}

/// A broker of this release, at an issuer outside the deployment or at the construct's own
/// pool, serves its document at the standard path at each address, which a device reads
/// first (spec #360, decision 57).
#[tokio::test]
async fn a_device_confirms_its_brokers_addresses_at_the_standard_path() {
    for own_pool in [false, true] {
        let aws = Aws::replay(&["register"]).await;
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        let own = ["https://broker.example", "https://tunnel.example"];
        aws.resource_document_at("https://tunnel.example", &own);
        // The construct's own pool serves release 0.1.0's document beside it; an outside
        // issuer's broker serves none there.
        if own_pool {
            aws.document_at("https://tunnel.example", &own);
        }
        let mut code = code(TUNNEL, "desk");
        code.addresses = own.iter().map(|it| it.to_string()).collect();
        let input = format!("{}\n", code.secret());

        let run = with_input(program(&aws, home, &["create"]), &input).await;

        assert!(run.succeeded, "own pool {own_pool}: {run:?}");
        let known = command(&aws, home, &["show", "tunnel.example/desk"]).await;
        assert!(known.succeeded, "own pool {own_pool}: {known:?}");
        assert_eq!(known.stdout, SHOWN_DESK, "own pool {own_pool}");
        let state = aws.state();
        let asked = |what: &str| state.asked(what).len();
        assert_eq!(asked("GET oauth-protected-resource at tunnel.example"), 1);
        // A document at the standard path is the address's, and the old one is not read.
        assert_eq!(asked("GET zae-tunnel at tunnel.example"), 0);
        // The broker's own URL is kept with no request.
        for at in ["oauth-protected-resource", "zae-tunnel"] {
            assert_eq!(asked(&format!("GET {at} at broker.example")), 0);
        }
        drop(state);
        aws.assert_as_recorded();
    }
}

#[tokio::test]
async fn an_address_that_serves_the_standard_path_is_judged_by_that_document_alone() {
    let aws = Aws::replay(&["register", "online", "report"]).await;
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    assert!(register(&aws, home, TUNNEL, "desk").await.succeeded);
    // At an issuer outside the deployment: an address of the broker; another broker's,
    // whose document at the old path would list this one; and one that serves nothing.
    let own = ["https://broker.example", "https://tunnel.example"];
    aws.resource_document_at("https://tunnel.example", &own);
    aws.resource_document_at("https://other.example", &["https://other.example"]);
    aws.document_at("https://other.example", &own);
    let named = [&own[..], &["https://other.example", "https://none.example"]].concat();
    aws.broker_addresses(&named);

    let mut agent = Agent::start(&aws, home);
    agent.until("desk: online").await;

    let known = until_shown(&aws, home, "tunnel.example/desk").await;
    assert_eq!(known.stdout, SHOWN_DESK);
    for claimed in ["other.example/desk", "none.example/desk"] {
        let run = command(&aws, home, &["show", claimed]).await;
        assert!(!run.succeeded, "{claimed}: {run:?}");
    }
    let asked = |what: &str| aws.state().asked(what).len();
    assert_eq!(asked("GET zae-tunnel at other.example"), 0);
    // One that gives no document at the standard path is read at the old one.
    assert!(asked("GET zae-tunnel at none.example") > 0);
    agent.program.kill().await.unwrap();
    aws.assert_as_recorded();
}

/// Waits until `show` knows a name, as it does once the agent has kept an address.
async fn until_shown(aws: &Aws, home: &Path, name: &str) -> Run {
    let shown = timeout(Duration::from_secs(20), async {
        loop {
            let run = command(aws, home, &["show", name]).await;
            if run.succeeded {
                return run;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    });
    shown.await.expect("the address is never known")
}

#[tokio::test]
async fn a_device_keeps_an_address_a_report_is_answered_with_only_where_it_lists_its_broker() {
    let aws = Aws::replay(&["register", "online", "report"]).await;
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    assert!(register(&aws, home, TUNNEL, "desk").await.succeeded);
    let own = ["https://broker.example", "https://tunnel.example"];
    aws.document_at("https://tunnel.example", &own);
    aws.document_at("https://other.example", &["https://other.example"]);
    let named = [&own[..], &["https://other.example", "https://none.example"]].concat();
    aws.broker_addresses(&named);

    let mut agent = Agent::start(&aws, home);
    agent.until("desk: online").await;

    let known = until_shown(&aws, home, "tunnel.example/desk").await;
    assert_eq!(known.stdout, SHOWN_DESK);
    // Kept with it, in one write, were those that are the broker's, and no other.
    for claimed in ["other.example/desk", "none.example/desk"] {
        let run = command(&aws, home, &["show", claimed]).await;
        assert!(!run.succeeded, "{claimed}: {run:?}");
        assert!(
            !run.stdout.contains("broker.example/desk"),
            "{claimed}: {run:?}"
        );
    }
    agent.program.kill().await.unwrap();
    aws.assert_as_recorded();
}

#[tokio::test]
async fn an_address_whose_document_cannot_be_read_at_one_report_is_checked_again_at_the_next() {
    let aws = Aws::replay(&["register", "online", "report"]).await;
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    assert!(register(&aws, home, TUNNEL, "desk").await.succeeded);
    let own = ["https://broker.example", "https://tunnel.example"];
    // Its address serves no document yet, as a new custom domain's may not.
    aws.broker_addresses(&own);
    let mut agent = Agent::start(&aws, home);
    agent.until("desk: online").await;
    let asked = |state: &replay::Inner| state.asked("GET zae-tunnel at tunnel.example").len();
    aws.until("its document is asked for", |state| asked(state) == 1)
        .await;
    assert!(
        !command(&aws, home, &["show", "tunnel.example/desk"])
            .await
            .succeeded
    );

    // It serves one since, and the broker names the same addresses: the next report, which
    // a service added here brings at once, asks again and keeps it.
    aws.document_at("https://tunnel.example", &own);
    said(&aws, home, &["add", "desk", "web", "8080"]).await;
    let known = until_shown(&aws, home, "tunnel.example/desk").await;
    assert!(
        known.stdout.starts_with("broker.example/desk  "),
        "{known:?}"
    );
    agent.program.kill().await.unwrap();
}

#[tokio::test]
async fn an_address_that_never_answers_holds_up_a_registration_and_a_report_only_briefly() {
    let aws = Aws::replay(&["register", "online", "report"]).await;
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    let own = ["https://broker.example", "https://tunnel.example"];
    aws.document_at("https://tunnel.example", &own);
    // A retired address that still takes a request, and never answers it.
    let silent = "https://silent.example";
    aws.silent_document_at(silent);
    let mut code = code(TUNNEL, "desk");
    code.addresses = [&own[..], &[silent]]
        .concat()
        .iter()
        .map(|it| it.to_string())
        .collect();
    let input = format!("{}\n", code.secret());
    let started = Instant::now();

    let run = with_input(program(&aws, home, &["create"]), &input).await;

    // The registration waits once for the silent address, at most CONFIRMING, since the
    // addresses are read side by side; the rest, the program's start and its calls to the
    // stand-in on loopback, about 0.4 s: it ran in 3.45 s and 3.34 s. One CONFIRMING more
    // is the margin.
    let took = started.elapsed();
    assert!(run.succeeded, "{run:?}");
    assert!(took < 2 * CONFIRMING, "{took:?}");
    // Asked at the standard path, which never answers, and so never at the old one.
    let asked = |what: &str| aws.state().asked(what).len();
    assert_eq!(asked("GET oauth-protected-resource at silent.example"), 1);
    assert_eq!(asked("GET zae-tunnel at silent.example"), 0);
    assert!(
        command(&aws, home, &["show", "tunnel.example/desk"])
            .await
            .succeeded
    );
    assert!(
        !command(&aws, home, &["show", "silent.example/desk"])
            .await
            .succeeded
    );

    // An address that the broker names since is kept after a report, beside the silent one.
    let later = "https://later.example";
    aws.document_at(later, &[own[0], later]);
    aws.broker_addresses(&[own[0], later, silent]);
    let mut agent = Agent::start(&aws, home);
    agent.until("desk: online").await;
    let reported = |state: &replay::Inner| !state.asked("POST report").is_empty();
    aws.until("it is reported", reported).await;
    let started = Instant::now();
    until_shown(&aws, home, "later.example/desk").await;
    // As above: one CONFIRMING for the silent address, and the rest is a run of `show`
    // every 50 ms until one knows the address: this took 3.05 s and 3.09 s. One
    // CONFIRMING more is the margin.
    let took = started.elapsed();
    assert!(took < 2 * CONFIRMING, "{took:?}");
    assert!(
        !command(&aws, home, &["show", "silent.example/desk"])
            .await
            .succeeded
    );
    agent.program.kill().await.unwrap();
    aws.assert_as_recorded();
}

/// Two registrations of one name with one broker, as a stale one leaves, are told apart by
/// the start of each one's id (#178): a command of the name alone changes neither, and says
/// what each is named, and one of that form changes that one alone.
#[tokio::test]
async fn two_registrations_of_one_name_here_are_each_named_by_the_start_of_its_id() {
    let aws = Aws::replay(&["register", "node-removed"]).await;
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    register(&aws, home, "id-of-mine", "home").await;
    register(&aws, home, "id-of-yours", "home").await;

    for arguments in [
        &["add", "broker.example/home", "web", "8080"][..],
        &["set", "broker.example/home", "web", "8081"],
        &["remove", "broker.example/home", "web"],
    ] {
        assert_eq!(
            refused(&aws, home, arguments).await,
            "more than one tunnel named broker.example/home is registered on this machine: \
             name it with the start of its id, as one of:\n  broker.example/home@id-of-mi\n  \
             broker.example/home@id-of-yo\n"
        );
    }
    let added = said(
        &aws,
        home,
        &["add", "broker.example/home@id-of-mi", "web", "8080"],
    )
    .await;
    assert!(added.contains("broker.example/home@id-of-mi"), "{added}");
    let services =
        |id: &str| fs::read_to_string(home.join("tunnels").join(id).join("services.json"));
    assert!(services("id-of-mine").unwrap().contains("8080"));
    assert!(!services("id-of-yours").unwrap_or_default().contains("8080"));

    let run = command(&aws, home, &["delete", "broker.example/home@id-of-yo"]).await;
    assert!(run.succeeded, "{run:?}");
    assert!(
        run.stdout
            .starts_with("Deleted broker.example/home@id-of-yo on this machine."),
        "{run:?}"
    );
    assert!(!home.join("tunnels/id-of-yours").exists());
    // The one left is named as before.
    said(&aws, home, &["remove", "broker.example/home", "web"]).await;
    assert!(!services("id-of-mine").unwrap().contains("8080"));
}

/// The port a test takes for a listener is none that the system gives a socket that asks
/// for any port, and none that another test of the run was given: so a port that a test's
/// agent closed is given to nobody else while the test expects it closed (#324).
#[test]
fn a_port_for_a_listener_is_none_the_system_hands_out_and_none_given_twice() {
    let any = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let handed = any.local_addr().unwrap().port();
    // Each port taken is a file held open until the program ends: few are drawn.
    let ports: Vec<u16> = (0..50).map(|_| free_port()).collect();

    let given: std::collections::BTreeSet<_> = ports.iter().collect();
    assert_eq!(given.len(), ports.len(), "a port given twice: {ports:?}");
    let first = ports::FIRST_HANDED_OUT;
    assert!(ports.iter().all(|it| *it < first), "{ports:?}");
    // What this system gives a socket that asks for any port is above them.
    assert!(handed >= first, "{handed}");
}

/// A port that a test of another process holds is given to no test of this one: a test
/// runner that runs each test in a process of its own runs them side by side (#324).
#[test]
fn a_port_that_another_test_program_holds_is_not_given() {
    use std::io::{BufRead, Read, Write};
    const HOLDER: &str = "ZAE_TUNNEL_TEST_HOLD_PORTS";
    const HELD: usize = 20;
    let held = |line: &str| -> std::collections::BTreeSet<u16> {
        line.split_whitespace()
            .map(|it| it.parse().unwrap())
            .collect()
    };
    if std::env::var_os(HOLDER).is_some() {
        // This is the other process: it holds its ports until it is told to let them go.
        let ports: Vec<String> = (0..HELD).map(|_| free_port().to_string()).collect();
        println!("held {}", ports.join(" "));
        std::io::stdout().flush().unwrap();
        std::io::stdin().read_to_end(&mut Vec::new()).unwrap();
        return;
    }
    let name = "a_port_that_another_test_program_holds_is_not_given";
    let mut other = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", name, "--nocapture", "--test-threads", "1"])
        .env(HOLDER, "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut said = std::io::BufReader::new(other.stdout.take().unwrap());
    let theirs = loop {
        let mut line = String::new();
        assert_ne!(
            said.read_line(&mut line).unwrap(),
            0,
            "the other said nothing"
        );
        // The runner may have begun the line with the test's name.
        if let Some((_, ports)) = line.split_once("held ") {
            break held(ports);
        }
    };
    assert_eq!(theirs.len(), HELD);
    let taken: Vec<_> = theirs.iter().filter(|it| ports::take(**it)).collect();
    assert!(taken.is_empty(), "taken from the other: {taken:?}");

    drop(other.stdin.take());
    std::io::copy(&mut said, &mut std::io::sink()).unwrap();
    assert!(other.wait().unwrap().success());
}

/// What the echo service sends back of a line, through a port.
async fn echoed(port: u16, line: &str) -> String {
    let mut connection = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    connection.write_all(line.as_bytes()).await.unwrap();
    let mut back = vec![0; line.len()];
    let read = timeout(Duration::from_secs(20), connection.read_exact(&mut back));
    read.await.expect("no echo").unwrap();
    String::from_utf8(back).unwrap()
}

/// Somebody signed in to a deployment whose tunnel `home` has these services, which an agent
/// of its own serves at the other end.
async fn signed_in_with_an_agent(aws: &Aws, home: &Path, services: &[&str]) -> (Deployment, Ends) {
    let deployment = Deployment::start().await;
    sign_in(aws, home, &deployment.url).await;
    let ends = Ends::start().await;
    for service in services {
        ends.add_app_service(service).await;
    }
    let broker = ends.client.broker().to_owned();
    deployment.state().sessions = Some((broker, "the-access-token"));
    let services: Vec<_> = (services.iter().enumerate())
        .map(|(at, name)| json!({"name": name, "host": "127.0.0.1", "port": 9000 + at}))
        .collect();
    let tunnel = json!({"name": "home", "services": services});
    deployment.state().tunnels.push(tunnel);
    (deployment, ends)
}

#[tokio::test]
async fn an_agent_with_saved_listeners_and_no_tunnel_opens_them_and_closes_those_forgotten() {
    let aws = Aws::replay(&[]).await;
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    let (deployment, ends) = signed_in_with_an_agent(&aws, home, &["echo", "http"]).await;
    let url = &*deployment.url;
    let (echo, http) = (free_port(), free_port());
    let saved = command(
        &aws,
        home,
        &["connect", "home", &format!("echo:{echo}"), "--save"],
    )
    .await;
    assert!(saved.succeeded, "{saved:?}");

    let mut agent = Agent::start(&aws, home);

    agent
        .until(&format!("{url}/home echo: listening at 127.0.0.1:{echo}"))
        .await;
    assert_eq!(echoed(echo, "saved\n").await, "saved\n");
    let runs = format!("The agent of this machine runs.\n{NOT_INSTALLED}");
    let listening = format!("  127.0.0.1:{echo}  echo of {url}/home  listening\n");
    status_until(
        &aws,
        home,
        &format!("{runs}It sends with no rate cap.\nIt serves no tunnel.\nSaved on this machine:\n{listening}"),
    )
    .await;

    // What is saved while it runs, it opens at its next look.
    let more = command(
        &aws,
        home,
        &["connect", "home", &format!("http:{http}"), "--save"],
    )
    .await;
    assert!(more.succeeded, "{more:?}");
    assert!(
        more.stdout
            .ends_with("The agent that runs on this machine opens them within seconds.\n"),
        "{more:?}"
    );
    assert_eq!(more.stderr, "");
    agent
        .until(&format!("{url}/home http: listening at 127.0.0.1:{http}"))
        .await;

    // And what is forgotten, it closes.
    let forgot = command(&aws, home, &["disconnect", "home", "echo"]).await;
    assert!(forgot.succeeded, "{forgot:?}");
    assert!(
        forgot
            .stdout
            .ends_with("The agent that runs on this machine closes their ports within seconds.\n"),
        "{forgot:?}"
    );
    agent.until(&format!("{url}/home echo: closed")).await;
    TcpStream::connect(("127.0.0.1", echo)).await.unwrap_err();
    let answer = {
        let mut connection = TcpStream::connect(("127.0.0.1", http)).await.unwrap();
        let request = "GET /source/24 HTTP/1.1\r\nhost: app\r\nconnection: close\r\n\r\n";
        connection.write_all(request.as_bytes()).await.unwrap();
        let mut answer = String::new();
        let read = connection.read_to_string(&mut answer);
        timeout(Duration::from_secs(20), read)
            .await
            .unwrap()
            .unwrap();
        answer
    };
    assert!(answer.starts_with("HTTP/1.1 200 OK"), "{answer}");
    // One session, which both used, and no AWS of a device's.
    assert_eq!(ends.state().asked.len(), 1);
    assert!(aws.state().asked.is_empty());
}

#[tokio::test]
async fn an_agent_with_a_tunnel_registered_and_saved_listeners_serves_both() {
    let aws = Aws::replay(&["register", "online", "report"]).await;
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    register(&aws, home, TUNNEL, "desk").await;
    let (deployment, _ends) = signed_in_with_an_agent(&aws, home, &["echo"]).await;
    let url = &*deployment.url;
    let echo = free_port();
    let saved = command(
        &aws,
        home,
        &["connect", "home", &format!("echo:{echo}"), "--save"],
    )
    .await;
    assert!(saved.succeeded, "{saved:?}");

    let mut agent = Agent::start(&aws, home);

    let mut lines = vec![
        "desk: online".to_owned(),
        format!("{url}/home echo: listening at 127.0.0.1:{echo}"),
    ];
    while !lines.is_empty() {
        let line = timeout(Duration::from_secs(20), agent.printed.next_line()).await;
        let line = line.expect("it says no more").unwrap().expect("it is gone");
        lines.retain(|it| *it != line);
    }
    assert_eq!(echoed(echo, "both\n").await, "both\n");
    aws.until("its control channel is open", |state| {
        !state.online.is_empty()
    })
    .await;
    let runs = format!("The agent of this machine runs.\n{NOT_INSTALLED}");
    status_until(
        &aws,
        home,
        &format!(
            "{runs}It sends with no rate cap.\nIt serves:\n  broker.example/desk  encryption any\n    no services\n\
             Saved on this machine:\n  127.0.0.1:{echo}  echo of {url}/home  listening\n"
        ),
    )
    .await;
}

/// Sends so many bytes to the test app's sink through a port, and reads what the sink
/// reports of them.
async fn sunk(port: u16, bytes: usize) -> String {
    let mut connection = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let sent = format!("{bytes}\n");
    connection.write_all(sent.as_bytes()).await.unwrap();
    connection.write_all(&vec![7; bytes]).await.unwrap();
    let mut report = String::new();
    let read = connection.read_to_string(&mut report);
    timeout(Duration::from_secs(20), read)
        .await
        .unwrap()
        .unwrap();
    report
}

#[tokio::test]
async fn a_saved_listener_whose_port_is_taken_is_tried_again_and_sends_at_its_cap() {
    let aws = Aws::replay(&[]).await;
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    let (deployment, ends) = signed_in_with_an_agent(&aws, home, &["sink"]).await;
    let url = &*deployment.url;
    let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let sink = taken.local_addr().unwrap().port();
    let at = format!("sink:{sink}");
    let saved = command(
        &aws,
        home,
        &["connect", "home", &at, "--rate-cap", "200000", "--save"],
    )
    .await;
    assert!(saved.succeeded, "{saved:?}");

    let mut agent = Agent::start(&aws, home);

    let unavailable =
        format!("{url}/home sink: not listening: port unavailable: 127.0.0.1:{sink}: ");
    agent.until_start(&unavailable).await;
    let line = format!(
        "  127.0.0.1:{sink}  sink of {url}/home, at most 200000 bytes a second  not listening: port unavailable: "
    );
    let found = timeout(Duration::from_secs(20), async {
        while !status(&aws, home).await.contains(&line) {
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    });
    assert!(found.await.is_ok(), "{}", status(&aws, home).await);

    drop(taken);
    agent
        .until(&format!("{url}/home sink: listening at 127.0.0.1:{sink}"))
        .await;
    let began = tokio::time::Instant::now();
    let report = sunk(sink, 300_000).await;
    assert!(report.starts_with("300000 "), "{report}");
    let took = began.elapsed();
    assert!(took > ends::least_at_the_cap(300_000, 200_000), "{took:?}");
    assert_eq!(ends.state().asked.len(), 1);
}

#[tokio::test]
async fn a_saved_listeners_session_starts_at_its_first_connection_and_ends_when_idle() {
    let aws = Aws::replay(&[]).await;
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    let (deployment, ends) = signed_in_with_an_agent(&aws, home, &["echo"]).await;
    let url = &*deployment.url;
    let echo = free_port();
    let at = format!("echo:{echo}");
    let saved = command(&aws, home, &["connect", "home", &at, "--save"]).await;
    assert!(saved.succeeded, "{saved:?}");
    let mut command = program(&aws, home, &["agent", "run"]);
    command.env("ZAE_TUNNEL_IDLE", "1");

    let mut agent = Agent::of(&mut command);

    // Its port is open, and it holds no session.
    agent
        .until(&format!("{url}/home echo: listening at 127.0.0.1:{echo}"))
        .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(ends.state().asked.is_empty());
    assert_eq!(echoed(echo, "first\n").await, "first\n");
    assert_eq!(ends.state().asked.len(), 1);
    // A second after its last stream, its session is ended, and its port stays open.
    ends.until("ended", |state| !state.terminated.is_empty())
        .await;
    assert_eq!(echoed(echo, "again\n").await, "again\n");
    assert_eq!(ends.state().asked.len(), 2);
    let runs = format!("The agent of this machine runs.\n{NOT_INSTALLED}");
    status_until(
        &aws,
        home,
        &format!(
            "{runs}It sends with no rate cap.\nIt serves no tunnel.\nSaved on this machine:\n  \
             127.0.0.1:{echo}  echo of {url}/home  listening\n"
        ),
    )
    .await;
}

#[tokio::test]
async fn a_saved_listener_with_no_working_sign_in_says_so_while_the_tunnels_are_served_until_auth_login()
 {
    let aws = Aws::replay(&["register", "online", "report"]).await;
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    register(&aws, home, TUNNEL, "desk").await;
    let (deployment, _ends) = signed_in_with_an_agent(&aws, home, &["echo"]).await;
    let url = &*deployment.url;
    let echo = free_port();
    let at = format!("echo:{echo}");
    let saved = command(&aws, home, &["connect", "home", &at, "--save"]).await;
    assert!(saved.succeeded, "{saved:?}");
    // The sign-in no longer holds, as one that ran out.
    deployment.state().refresh_tokens.clear();

    let mut agent = Agent::start(&aws, home);

    let needed = format!("{url}/home echo: sign-in needed: ");
    let mut online = false;
    let found = timeout(Duration::from_secs(20), async {
        let mut needed_said = false;
        while !(online && needed_said) {
            let line = agent
                .printed
                .next_line()
                .await
                .unwrap()
                .expect("it is gone");
            online |= line == "desk: online";
            needed_said |= line.starts_with(&needed)
                && line.ends_with(&format!("; to sign in: zae-tunnel auth login {url}"));
        }
    });
    assert!(found.await.is_ok(), "online: {online}");
    TcpStream::connect(("127.0.0.1", echo)).await.unwrap_err();
    let runs = format!("The agent of this machine runs.\n{NOT_INSTALLED}");
    let serves = "It sends with no rate cap.\nIt serves:\n  broker.example/desk  encryption any\n    no services\n";
    // The status file is written after the line is said.
    let listed =
        format!("Saved on this machine:\n  127.0.0.1:{echo}  echo of {url}/home  sign-in needed: ");
    let said = status_when(&aws, home, |said| said.contains(&listed)).await;
    let (before, after) = said.split_once(&listed).unwrap();
    assert_eq!(before, format!("{runs}{serves}"));
    assert!(
        after.ends_with(&format!("\n    To sign in: zae-tunnel auth login {url}\n")),
        "{said}"
    );
    // It asks nobody again at each look, while the sign-in is as it was.
    let asked = deployment.state().token_requests.len();
    tokio::time::sleep(two_looks()).await;
    assert_eq!(deployment.state().token_requests.len(), asked);

    sign_in(&aws, home, url).await;

    agent
        .until(&format!("{url}/home echo: listening at 127.0.0.1:{echo}"))
        .await;
    assert_eq!(echoed(echo, "back\n").await, "back\n");
    status_until(
        &aws,
        home,
        &format!(
            "{runs}{serves}Saved on this machine:\n  127.0.0.1:{echo}  echo of {url}/home  listening\n"
        ),
    )
    .await;
}

#[tokio::test]
async fn agent_status_with_an_agent_running_says_what_it_has_not_yet_taken_up_of_the_saved_listeners()
 {
    let aws = Aws::replay(&[]).await;
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    let (deployment, _ends) = signed_in_with_an_agent(&aws, home, &["echo", "http"]).await;
    let url = &*deployment.url;
    let (echo, http) = (free_port(), free_port());
    let at = format!("echo:{echo}");
    assert!(
        command(&aws, home, &["connect", "home", &at, "--save"])
            .await
            .succeeded
    );
    let mut agent = Agent::start(&aws, home);
    agent
        .until(&format!("{url}/home echo: listening at 127.0.0.1:{echo}"))
        .await;

    // Saved since its last look.
    let at = format!("http:{http}");
    assert!(
        command(&aws, home, &["connect", "home", &at, "--save"])
            .await
            .succeeded
    );
    let said = status(&aws, home).await;
    assert!(
        said.contains(&format!("127.0.0.1:{http}  http of {url}/home")),
        "{said}"
    );

    // A file that it cannot read, while those that listen go on.
    std::fs::write(home.join("listeners.json"), "not a list").unwrap();
    agent
        .until_start("this machine: its saved listeners cannot be read")
        .await;
    let said = status(&aws, home).await;
    assert!(
        said.contains("Its saved listeners cannot be read: "),
        "{said}"
    );
}

#[tokio::test]
async fn a_saved_listener_whose_sign_in_stops_holding_is_closed_until_auth_login() {
    let aws = Aws::replay(&[]).await;
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    let (deployment, _ends) = signed_in_with_an_agent(&aws, home, &["echo"]).await;
    let url = &*deployment.url;
    let echo = free_port();
    let at = format!("echo:{echo}");
    let saved = command(&aws, home, &["connect", "home", &at, "--save"]).await;
    assert!(saved.succeeded, "{saved:?}");
    // The agent's access tokens are renewed whenever they are used: they expire within
    // the minute before their expiry in which a sign-in renews them.
    deployment.state().expires_in = 30;
    let mut agent = Agent::start(&aws, home);
    let listening = format!("{url}/home echo: listening at 127.0.0.1:{echo}");
    agent.until(&listening).await;

    // The sign-in no longer holds, as one that ran out, and the next connection finds it.
    deployment.state().refresh_tokens.clear();
    let mut connection = TcpStream::connect(("127.0.0.1", echo)).await.unwrap();
    let mut nothing = Vec::new();
    let read = timeout(
        Duration::from_secs(20),
        connection.read_to_end(&mut nothing),
    );
    assert!(read.await.unwrap().is_err() || nothing.is_empty());

    let said = agent
        .until(&format!(
            "{url}/home echo: sign-in needed: invalid_grant; to sign in: zae-tunnel auth login {url}"
        ))
        .await;
    // Once, with the command.
    let needed = said.iter().filter(|it| it.contains("sign-in needed"));
    assert_eq!(needed.count(), 1, "{said:?}");
    TcpStream::connect(("127.0.0.1", echo)).await.unwrap_err();
    let runs = format!("The agent of this machine runs.\n{NOT_INSTALLED}");
    let serves = "It sends with no rate cap.\nIt serves no tunnel.\n";
    status_until(
        &aws,
        home,
        &format!(
            "{runs}{serves}Saved on this machine:\n  127.0.0.1:{echo}  echo of {url}/home  \
             sign-in needed: invalid_grant\n    To sign in: zae-tunnel auth login {url}\n"
        ),
    )
    .await;

    sign_in(&aws, home, url).await;

    agent.until(&listening).await;
    assert_eq!(echoed(echo, "back\n").await, "back\n");
}

/// Signs out with `auth logout` and these arguments, going to each sign-out page it
/// prints, as a browser does, and gives what it printed.
async fn sign_out(aws: &Aws, home: &Path, arguments: &[&str]) -> String {
    let mut program = program(aws, home, &[&["auth", "logout"], arguments].concat());
    program.env("ZAE_TUNNEL_BROWSER", home.join("no-such-browser"));
    let signed_out = async {
        let mut program = program.spawn().unwrap();
        let mut lines = BufReader::new(program.stderr.take().unwrap()).lines();
        while let Some(line) = lines.next_line().await.unwrap() {
            if line.starts_with("http") {
                assert_eq!(sign_out_at(&line).await.status, 200);
            }
        }
        program.wait_with_output().await.unwrap()
    };
    let output = timeout(Duration::from_secs(20), signed_out)
        .await
        .expect("the program does not end");
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).unwrap()
}

#[tokio::test]
async fn a_saved_listener_that_is_open_is_closed_at_auth_logout_of_its_broker_until_auth_login() {
    let aws = Aws::replay(&[]).await;
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    let (work, _ends) = signed_in_with_an_agent(&aws, home, &["echo"]).await;
    let (own, _own_ends) = signed_in_with_an_agent(&aws, home, &["echo"]).await;
    let (url, own_url) = (&*work.url, &*own.url);
    let (echo, kept) = (free_port(), free_port());
    let at = format!("echo:{echo}");
    let saved = command(&aws, home, &["connect", "home", &at, "--save"]).await;
    assert!(saved.succeeded, "{saved:?}");
    let (of_own, at) = (format!("{own_url}/home"), format!("echo:{kept}"));
    let saved = command(&aws, home, &["connect", &of_own, &at, "--save"]).await;
    assert!(saved.succeeded, "{saved:?}");
    let mut agent = Agent::start(&aws, home);
    let listening = format!("{url}/home echo: listening at 127.0.0.1:{echo}");
    let mut lines = vec![
        listening.clone(),
        format!("{own_url}/home echo: listening at 127.0.0.1:{kept}"),
    ];
    while !lines.is_empty() {
        let line = timeout(Duration::from_secs(20), agent.printed.next_line()).await;
        let line = line.expect("it says no more").unwrap().expect("it is gone");
        lines.retain(|it| *it != line);
    }
    assert_eq!(echoed(echo, "open\n").await, "open\n");

    let signed_out = sign_out(&aws, home, &[url]).await;
    assert!(
        signed_out.starts_with(&format!("Signed out of {url}.")),
        "{signed_out}"
    );

    let needed = format!(
        "{url}/home echo: sign-in needed: signed out of {url} on this machine; to sign in: \
         zae-tunnel auth login {url}"
    );
    let said = agent.until(&needed).await;
    assert!(!said.iter().any(|it| it.contains(own_url)), "{said:?}");
    TcpStream::connect(("127.0.0.1", echo)).await.unwrap_err();
    let listed = format!(
        "  127.0.0.1:{echo}  echo of {url}/home  sign-in needed: signed out of {url} on this \
         machine\n    To sign in: zae-tunnel auth login {url}\n"
    );
    let said = status_when(&aws, home, |said| said.contains(&listed)).await;
    assert!(
        said.contains(&format!(
            "  127.0.0.1:{kept}  echo of {own_url}/home  listening\n"
        )),
        "{said}"
    );
    // The other broker's listener is open throughout.
    assert_eq!(echoed(kept, "kept\n").await, "kept\n");
    // It asks nobody again at each look, while the sign-ins are as they were.
    let asked = work.state().token_requests.len();
    tokio::time::sleep(two_looks()).await;
    assert_eq!(work.state().token_requests.len(), asked);

    sign_in(&aws, home, url).await;

    agent.until(&listening).await;
    assert_eq!(echoed(echo, "back\n").await, "back\n");
}

#[tokio::test]
async fn a_saved_listener_of_a_broker_signed_out_of_stays_closed_while_its_sign_in_is_left_behind()
{
    let aws = Aws::replay(&[]).await;
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    let (work, _ends) = signed_in_with_an_agent(&aws, home, &["echo"]).await;
    let url = &*work.url;
    let echo = free_port();
    let at = format!("echo:{echo}");
    let saved = command(&aws, home, &["connect", "home", &at, "--save"]).await;
    assert!(saved.succeeded, "{saved:?}");
    let mut agent = Agent::start(&aws, home);
    agent
        .until(&format!("{url}/home echo: listening at 127.0.0.1:{echo}"))
        .await;
    // What a sign-out that could neither revoke the sign-in nor remove its file leaves:
    // the broker is off the list of those signed in to, and the sign-in still works.
    let tokens = work.state().refresh_tokens.clone();
    let folder = home.join("sign-in");
    let files: Vec<_> = std::fs::read_dir(&folder)
        .unwrap()
        .map(|it| {
            let path = it.unwrap().path();
            let text = std::fs::read(&path).unwrap();
            (path, text)
        })
        .collect();
    sign_out(&aws, home, &[url]).await;
    agent
        .until_start(&format!(
            "{url}/home echo: sign-in needed: signed out of {url}"
        ))
        .await;

    work.state().refresh_tokens = tokens;
    for (path, text) in &files {
        std::fs::write(path, text).unwrap();
    }

    // The sign-ins changed, and it is tried again at the next looks, and stays closed.
    let mut said = Vec::new();
    let _ = timeout(two_looks(), async {
        while let Ok(Some(line)) = agent.printed.next_line().await {
            said.push(line);
        }
    })
    .await;
    assert!(
        !said.iter().any(|it| it.contains("listening at")),
        "{said:?}"
    );
    TcpStream::connect(("127.0.0.1", echo)).await.unwrap_err();
}

#[tokio::test]
async fn the_saved_listeners_that_are_open_are_closed_at_auth_logout_all() {
    let aws = Aws::replay(&[]).await;
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    let (work, _ends) = signed_in_with_an_agent(&aws, home, &["echo"]).await;
    let (own, _own_ends) = signed_in_with_an_agent(&aws, home, &["echo"]).await;
    let (url, own_url) = (&*work.url, &*own.url);
    let (echo, other) = (free_port(), free_port());
    let at = format!("echo:{echo}");
    let saved = command(&aws, home, &["connect", "home", &at, "--save"]).await;
    assert!(saved.succeeded, "{saved:?}");
    let (of_own, at) = (format!("{own_url}/home"), format!("echo:{other}"));
    let saved = command(&aws, home, &["connect", &of_own, &at, "--save"]).await;
    assert!(saved.succeeded, "{saved:?}");
    let mut agent = Agent::start(&aws, home);
    let listening = [
        format!("{url}/home echo: listening at 127.0.0.1:{echo}"),
        format!("{own_url}/home echo: listening at 127.0.0.1:{other}"),
    ];
    let mut lines = listening.to_vec();
    while !lines.is_empty() {
        let line = timeout(Duration::from_secs(20), agent.printed.next_line()).await;
        let line = line.expect("it says no more").unwrap().expect("it is gone");
        lines.retain(|it| *it != line);
    }

    let signed_out = sign_out(&aws, home, &["--all"]).await;
    assert_eq!(
        signed_out,
        format!("Signed out of {url}.\nSigned out of {own_url}.\n")
    );

    let needed = |url: &str| {
        format!(
            "{url}/home echo: sign-in needed: signed out of {url} on this machine; to sign \
             in: zae-tunnel auth login {url}"
        )
    };
    let mut lines = vec![needed(url), needed(own_url)];
    while !lines.is_empty() {
        let line = timeout(Duration::from_secs(20), agent.printed.next_line()).await;
        let line = line.expect("it says no more").unwrap().expect("it is gone");
        lines.retain(|it| *it != line);
    }
    for port in [echo, other] {
        TcpStream::connect(("127.0.0.1", port)).await.unwrap_err();
    }
    let listed = |port: u16, url: &str| {
        format!(
            "  127.0.0.1:{port}  echo of {url}/home  sign-in needed: signed out of {url} on \
             this machine\n    To sign in: zae-tunnel auth login {url}\n"
        )
    };
    let (work_listed, own_listed) = (listed(echo, url), listed(other, own_url));
    let said = status_when(&aws, home, |said| {
        said.contains(&work_listed) && said.contains(&own_listed)
    })
    .await;
    assert!(said.contains("Saved on this machine:\n"), "{said}");

    sign_in(&aws, home, own_url).await;

    agent.until(&listening[1]).await;
    assert_eq!(echoed(other, "back\n").await, "back\n");
    TcpStream::connect(("127.0.0.1", echo)).await.unwrap_err();
}
