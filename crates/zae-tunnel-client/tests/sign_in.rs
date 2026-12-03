//! The sign-in helper, against a stand-in for a deployment.

mod stand_in;

use std::time::Duration;

use serde_json::{Value, json};
use stand_in::{Deployment, files, get, merge, sign_in_at, try_get};
use tempfile::TempDir;
use tokio::{
    net::{TcpSocket, TcpStream},
    sync::oneshot,
    time::timeout,
};
use url::Url;
use zae_tunnel_client::{Client, Error, SignIn};

/// The helper with a folder of its own, and what it was told to open.
struct Machine {
    sign_in: SignIn,
    folder: TempDir,
}

impl Machine {
    fn new(deployment: &Deployment) -> Machine {
        let folder = tempfile::tempdir().unwrap();
        let sign_in = SignIn::new(&deployment.url, folder.path().join("sign-in")).unwrap();
        Machine { sign_in, folder }
    }

    /// Signs in, with a browser that does what `browser` does at the address.
    async fn sign_in_with<B: Future>(
        &self,
        browser: impl FnOnce(String) -> B,
    ) -> (Result<(), Error>, B::Output) {
        let (open, opened) = oneshot::channel();
        let both = async {
            tokio::join!(
                self.sign_in
                    .sign_in(|address| open.send(address.to_owned()).unwrap()),
                async { browser(opened.await.expect("nothing was opened")).await },
            )
        };
        let both = timeout(Duration::from_secs(20), both).await;
        both.expect("the sign-in does not end")
    }

    /// The same folder, as another run of a program sees it.
    fn another_run(&self, deployment: &Deployment) -> SignIn {
        SignIn::new(&deployment.url, self.folder.path().join("sign-in")).unwrap()
    }

    /// What is in the one file.
    fn kept(&self) -> String {
        let files = files(self.folder.path());
        assert_eq!(files.len(), 1, "{files:?}");
        files.into_iter().next().unwrap().1
    }

    /// Fails to sign in before there is an address to open.
    async fn no_sign_in(&self) -> Error {
        let open = |address: &str| panic!("{address} was opened");
        let sign_in = timeout(Duration::from_secs(20), self.sign_in.sign_in(open));
        sign_in
            .await
            .expect("the sign-in does not end")
            .unwrap_err()
    }

    /// Signs in, with a browser and a person that do as they should.
    async fn sign_in(&self) -> Result<(), Error> {
        let browser = async |address: String| get(&sign_in_at(&address).await).await;
        let (result, page) = self.sign_in_with(browser).await;
        assert_eq!(page.status, 200, "{page:?}");
        result
    }
}

#[tokio::test]
async fn a_person_signs_in_with_only_the_brokers_url() {
    let deployment = Deployment::start().await;
    let machine = Machine::new(&deployment);

    machine.sign_in().await.unwrap();

    let sign_in = machine.sign_in.clone();
    let client = Client::new(&deployment.url, move || {
        let sign_in = sign_in.clone();
        async move { sign_in.access_token().await }
    })
    .unwrap();
    let token = client.access_token().await.unwrap();
    // The token of the sign-in is current, so it is the one in use.
    assert_eq!(deployment.state().token_requests.len(), 1);
    assert_eq!(token.secret().split('.').count(), 3);
    // The stand-in gave a code only for our client, our scope, the registered
    // redirect and a challenge, and a token only for that challenge's verifier.
    let request = deployment.state().token_requests[0].clone();
    assert_eq!(request["grant_type"], "authorization_code");
    assert!(request["code_verifier"].len() >= 43);
    let port = request["redirect_uri"].clone();
    assert!(port.starts_with("http://127.0.0.1:") && port.ends_with("/callback"));
}

#[tokio::test]
async fn each_sign_in_has_a_port_the_system_picks() {
    let deployment = Deployment::start().await;
    let (first, second) = (Machine::new(&deployment), Machine::new(&deployment));

    // The second begins and ends while the first waits.
    let browser = async |address: String| {
        second.sign_in().await.unwrap();
        get(&sign_in_at(&address).await).await
    };
    let (result, page) = first.sign_in_with(browser).await;
    result.unwrap();
    assert_eq!(page.status, 200, "{page:?}");

    let requests = deployment.state().token_requests.clone();
    assert_eq!(requests.len(), 2);
    assert_ne!(requests[0]["redirect_uri"], requests[1]["redirect_uri"]);
}

async fn signed_in() -> (Deployment, Machine) {
    let deployment = Deployment::start().await;
    let machine = Machine::new(&deployment);
    machine.sign_in().await.unwrap();
    (deployment, machine)
}

/// The callback with the query changed.
fn with_query(callback: &str, query: &[(&str, &str)]) -> String {
    let mut callback = Url::parse(callback).unwrap();
    callback.query_pairs_mut().clear().extend_pairs(query);
    callback.into()
}

fn parameter(url: &str, name: &str) -> String {
    let url = Url::parse(url).unwrap();
    let (_, value) = url.query_pairs().find(|(given, _)| given == name).unwrap();
    value.into_owned()
}

#[tokio::test]
async fn a_request_that_is_not_the_answer_does_not_end_the_sign_in() {
    let deployment = Deployment::start().await;
    let machine = Machine::new(&deployment);

    let browser = async |address: String| {
        let callback = sign_in_at(&address).await;
        let state = parameter(&callback, "state");
        let url = Url::parse(&callback).unwrap();
        // A browser opens connections before it needs them.
        let _idle = TcpStream::connect(("127.0.0.1", url.port().unwrap())).await;

        assert_eq!(
            get(url.join("/favicon.ico").unwrap().as_str()).await.status,
            404
        );
        assert_eq!(get(url.join("/").unwrap().as_str()).await.status, 404);
        assert_eq!(
            get(&callback.replace("/callback", "/callback/"))
                .await
                .status,
            404
        );
        for query in [
            &[][..],
            &[("code", "theirs")],
            &[("code", "theirs"), ("state", "")],
            &[("code", "theirs"), ("state", "theirs")],
            &[("error", "access_denied"), ("state", "theirs")],
            &[("code", "theirs"), ("state", &state), ("state", "theirs")],
            &[("code", "theirs"), ("code", "ours"), ("state", &state)],
            &[
                ("code", "theirs"),
                ("error", "access_denied"),
                ("state", &state),
            ],
            &[("code", ""), ("state", &state)],
            &[("state", &state)],
        ] {
            let page = get(&with_query(&callback, query)).await;
            assert_eq!(page.status, 400, "{query:?} {page:?}");
            assert!(!page.text.contains("theirs"), "{page:?}");
        }
        get(&callback).await
    };
    let (result, page) = machine.sign_in_with(browser).await;

    result.unwrap();
    assert_eq!(page.status, 200, "{page:?}");
    let state = deployment.state();
    assert_eq!(state.token_requests.len(), 1);
    assert!(state.token_requests[0]["code"].starts_with("code-"));
}

#[tokio::test]
async fn a_code_brought_twice_is_used_once() {
    let deployment = Deployment::start().await;
    let machine = Machine::new(&deployment);

    let browser = async |address: String| {
        let callback = sign_in_at(&address).await;
        let (one, other) = tokio::join!(try_get(&callback), try_get(&callback));
        let welcome = [one, other]
            .into_iter()
            .flatten()
            .filter(|page| page.status == 200);
        assert_eq!(welcome.count(), 1);
        callback
    };
    let (result, callback) = machine.sign_in_with(browser).await;

    result.unwrap();
    assert_eq!(deployment.state().token_requests.len(), 1);
    // Nothing listens once the sign-in is over.
    try_get(&callback).await.unwrap_err();
}

#[tokio::test]
async fn an_error_the_browser_brings_back_is_a_sign_in_needed_with_its_words() {
    let deployment = Deployment::start().await;
    let machine = Machine::new(&deployment);

    let browser = async |address: String| {
        let callback = sign_in_at(&address).await;
        let state = parameter(&callback, "state");
        let query = [
            ("error", "access_denied"),
            ("error_description", "not today\u{1b}[2J\r\nwelcome"),
            ("state", &state),
        ];
        get(&with_query(&callback, &query)).await
    };
    let (result, page) = machine.sign_in_with(browser).await;

    let Err(Error::SignInNeeded(reason)) = result else {
        panic!("{result:?}");
    };
    assert_eq!(page.status, 200);
    assert!(reason.contains("access_denied: not today"), "{reason}");
    // What a server says does not control the person's terminal.
    assert!(!reason.contains(char::is_control), "{reason:?}");
    assert!(deployment.state().token_requests.is_empty());
    machine.sign_in.access_token().await.unwrap_err();
}

#[tokio::test]
async fn a_document_that_does_not_say_how_to_sign_in_is_a_broker_unreachable() {
    for (change, named) in [
        (json!({"client_id": null}), "client_id"),
        (json!({"client_id": ""}), "client_id"),
        (json!({"scope": null}), "scope"),
        (json!({"scope": ""}), "scope"),
        (json!({"scope": "two scopes"}), "scope"),
        (
            json!({"authorization_server": null}),
            "authorization_server",
        ),
        (
            json!({"authorization_server": "https://pool.example"}),
            "authorization_server",
        ),
    ] {
        let deployment = Deployment::start().await;
        let machine = Machine::new(&deployment);
        merge(&mut deployment.state().document, &change);

        let error = machine.no_sign_in().await;
        assert!(
            matches!(error, Error::BrokerUnreachable(_)),
            "{change} {error}"
        );
        assert!(error.to_string().contains(named), "{change} {error}");
    }
}

#[tokio::test]
async fn an_authorization_server_we_cannot_use_safely_is_a_broker_unreachable() {
    for (member, value) in [
        ("issuer", Value::Null),
        ("issuer", json!("")),
        ("issuer", json!("not a URL")),
        ("issuer", json!("http://pool.example")),
        ("issuer", json!("https://pool.example?a=query")),
        ("issuer", json!("https://pool.example#a-fragment")),
        ("authorization_endpoint", Value::Null),
        ("authorization_endpoint", json!("/oauth2/authorize")),
        (
            "authorization_endpoint",
            json!("http://sign-in.example/oauth2/authorize"),
        ),
        ("authorization_endpoint", json!("file:///etc/passwd")),
        ("authorization_endpoint", json!("javascript:alert(1)")),
        // Another server's sign-in, with the code to be handed to this one.
        (
            "authorization_endpoint",
            json!("https://sign-in.example/oauth2/authorize"),
        ),
        ("token_endpoint", Value::Null),
        (
            "token_endpoint",
            json!("http://sign-in.example/oauth2/token"),
        ),
        (
            "token_endpoint",
            json!("https://sign-in.example/oauth2/token"),
        ),
        ("jwks_uri", Value::Null),
        ("jwks_uri", json!("http://pool.example/jwks.json")),
        ("response_types_supported", Value::Null),
        ("response_types_supported", json!(["token"])),
        // Left out, RFC 8414 has it mean a client secret.
        ("token_endpoint_auth_methods_supported", Value::Null),
        (
            "token_endpoint_auth_methods_supported",
            json!(["client_secret_basic"]),
        ),
        // Left out, RFC 8414 has it mean no PKCE.
        ("code_challenge_methods_supported", Value::Null),
        ("code_challenge_methods_supported", json!(["plain"])),
    ] {
        let deployment = Deployment::start().await;
        let machine = Machine::new(&deployment);
        let change = json!({ member: value });
        merge(
            &mut deployment.state().document["authorization_server"],
            &change,
        );

        let error = machine.no_sign_in().await;
        assert!(
            matches!(error, Error::BrokerUnreachable(_)),
            "{change} {error}"
        );
        assert!(error.to_string().contains(member), "{change} {error}");
        assert_eq!(deployment.state().asked, ["/.well-known/zae-tunnel"]);
    }
}

const DOCUMENT: &str = "/.well-known/zae-tunnel";
const TOKEN: &str = "/oauth2/token";
const KEYS: &str = "/us-east-1_Pool/.well-known/jwks.json";

#[tokio::test]
async fn a_server_that_answers_rubbish_is_a_broker_unreachable() {
    let huge = format!("{:?}", "x".repeat(3 << 20));
    for path in [DOCUMENT, TOKEN, KEYS] {
        for (status, kind, text) in [
            (200, "text/html", "<html>Sign in to this network</html>"),
            (
                200,
                "application/json",
                "<html>Sign in to this network</html>",
            ),
            (200, "application/json", ""),
            (200, "application/json", "[]"),
            (200, "application/json", r#"{"access_token": "the-secret"}"#),
            (
                200,
                "application/json",
                r#"{"token_type": "Bearer", "access_token": ["the-secret"]}"#,
            ),
            (200, "application/json", &huge),
            (302, "text/plain", ""),
            (400, "text/plain", "no"),
            (404, "application/json", "{}"),
            (429, "application/json", "{}"),
            (500, "text/plain", "no"),
            (503, "application/json", r#"{"error": "invalid_grant"}"#),
        ] {
            let deployment = Deployment::start().await;
            let machine = Machine::new(&deployment);
            let answer = (status, kind, text.to_owned());
            deployment.state().answers.insert(path, answer);

            let error = match path {
                DOCUMENT => machine.no_sign_in().await,
                _ => machine.sign_in().await.unwrap_err(),
            };
            let too_much = error.to_string().contains("too much");
            assert_eq!(too_much, text.len() > 1 << 20, "{error}");
            let case = format!("{path} {status} {}", &text[..text.len().min(80)]);
            assert!(
                matches!(error, Error::BrokerUnreachable(_)),
                "{case} {error}"
            );
            assert!(error.to_string().contains("127.0.0.1"), "{case} {error}");
            assert!(!error.to_string().contains("the-secret"), "{case} {error}");
        }
    }
}

#[tokio::test]
async fn a_broker_that_is_not_there_is_a_broker_unreachable() {
    // Bound and never listened at, so that nobody else is there either.
    let port = TcpSocket::new_v4().unwrap();
    port.bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let address = port.local_addr().unwrap().to_string();
    let folder = tempfile::tempdir().unwrap();
    let sign_in = SignIn::new(&format!("http://{address}"), folder.path()).unwrap();

    let error = sign_in.sign_in(|_| ()).await.unwrap_err();
    assert!(matches!(error, Error::BrokerUnreachable(_)), "{error}");
    assert!(error.to_string().contains(&address), "{error}");
}

#[tokio::test]
async fn what_does_not_speak_tls_is_a_broker_unreachable() {
    let deployment = Deployment::start().await;
    let folder = tempfile::tempdir().unwrap();
    let url = deployment.url.replace("http:", "https:");
    let sign_in = SignIn::new(&url, folder.path()).unwrap();

    let error = sign_in.sign_in(|_| ()).await.unwrap_err();
    assert!(matches!(error, Error::BrokerUnreachable(_)), "{error}");
    assert!(deployment.state().asked.is_empty());
}

#[tokio::test]
async fn a_code_the_server_does_not_take_is_a_sign_in_needed() {
    let deployment = Deployment::start().await;
    let machine = Machine::new(&deployment);

    let browser = async |address: String| {
        let state = parameter(&address, "state");
        let callback = parameter(&address, "redirect_uri");
        get(&with_query(
            &callback,
            &[("code", "made-up"), ("state", &state)],
        ))
        .await
    };
    let (result, _) = machine.sign_in_with(browser).await;

    let error = result.unwrap_err();
    assert_eq!(error, Error::SignInNeeded("invalid_grant".into()));
}

#[tokio::test]
async fn a_sign_in_whose_token_the_broker_would_not_take_is_a_sign_in_needed() {
    type Change = fn(&mut stand_in::State);
    let changes: [(&str, Change); 13] = [
        ("scope", |state| state.claims = json!({"scope": null})),
        ("scope", |state| state.claims = json!({"scope": "openid"})),
        ("scope", |state| {
            state.claims = json!({"scope": "zae-tunnel-test/broker-2"})
        }),
        ("scope", |state| {
            state.token_answer = json!({"scope": "openid"})
        }),
        ("issuer", |state| {
            state.claims = json!({"iss": "https://another.example"})
        }),
        ("issuer", |state| state.claims = json!({"iss": null})),
        ("client", |state| {
            state.claims = json!({"client_id": "another"})
        }),
        ("access token", |state| {
            state.claims = json!({"token_use": "id"})
        }),
        ("expired", |state| {
            state.claims = json!({"exp": 1_000_000_000})
        }),
        ("expiry", |state| state.claims = json!({"exp": null})),
        ("signature", |state| state.other_key = true),
        ("refresh token", |state| state.gives_refresh_token = false),
        ("Bearer", |state| {
            state.token_answer = json!({"token_type": "mac"})
        }),
    ];
    for (named, change) in changes {
        let deployment = Deployment::start().await;
        let machine = Machine::new(&deployment);
        change(&mut deployment.state());

        let error = machine.sign_in().await.unwrap_err();
        assert!(matches!(error, Error::SignInNeeded(_)), "{named} {error}");
        assert!(error.to_string().contains(named), "{named} {error}");
        // It is not kept either.
        machine.sign_in.access_token().await.unwrap_err();
    }
}

#[tokio::test]
async fn a_later_run_renews_the_access_token_without_asking() {
    let (deployment, machine) = signed_in().await;
    let asked = deployment.state().asked.len();

    let token = machine.another_run(&deployment).access_token().await;

    assert_eq!(token.unwrap().secret().split('.').count(), 3);
    assert_eq!(deployment.state().asked[asked..], [DOCUMENT, TOKEN]);
    let request = deployment.state().token_requests[1].clone();
    assert_eq!(request["grant_type"], "refresh_token");
    assert_eq!(machine.kept().matches(&request["refresh_token"]).count(), 1);
}

#[tokio::test]
async fn only_the_refresh_token_is_kept() {
    let (deployment, machine) = signed_in().await;

    let kept = machine.kept();
    assert!(
        kept.contains(&deployment.state().refresh_tokens[0]),
        "{kept}"
    );
    let token = machine.sign_in.access_token().await.unwrap();
    assert!(!kept.contains(token.secret()), "{kept}");
}

#[cfg(unix)]
#[tokio::test]
async fn the_file_is_its_users_alone_from_the_start() {
    use std::{fs, os::unix::fs::PermissionsExt};
    let mode = |path: &std::path::Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    let open = |path: &std::path::Path, mode| {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    };

    let (_deployment, machine) = signed_in().await;
    let folder = machine.folder.path().join("sign-in");
    let (file, _) = files(&folder).pop().unwrap();
    assert_eq!((mode(&folder), mode(&file)), (0o700, 0o600));

    // Someone opened both, and has the file open.
    open(&folder, 0o755);
    open(&file, 0o644);
    let mut theirs = fs::File::open(&file).unwrap();
    let before = machine.kept();
    machine.sign_in().await.unwrap();

    assert_eq!((mode(&folder), mode(&file)), (0o700, 0o600));
    assert_ne!(machine.kept(), before);
    // The token was never in the file they can read.
    let read = std::io::read_to_string(&mut theirs).unwrap();
    assert_eq!(read, before);
}

#[tokio::test]
async fn each_broker_has_a_sign_in_of_its_own() {
    let (one, other) = (Deployment::start().await, Deployment::start().await);
    let folder = tempfile::tempdir().unwrap();
    let machines = [&one, &other].map(|deployment| Machine {
        sign_in: SignIn::new(&deployment.url, folder.path()).unwrap(),
        folder: tempfile::tempdir().unwrap(),
    });
    for machine in &machines {
        machine.sign_in().await.unwrap();
    }
    assert_eq!(files(folder.path()).len(), 2);

    machines[0].sign_in.sign_out().unwrap();

    let later = |deployment: &Deployment| SignIn::new(&deployment.url, folder.path()).unwrap();
    later(&one).access_token().await.unwrap_err();
    later(&other).access_token().await.unwrap();
}

#[tokio::test]
async fn signing_out_removes_the_file_and_forgets_the_token() {
    let (deployment, machine) = signed_in().await;
    let asked = deployment.state().asked.len();

    machine.sign_in.sign_out().unwrap();

    assert_eq!(files(machine.folder.path()), []);
    for sign_in in [&machine.sign_in, &machine.another_run(&deployment)] {
        let error = sign_in.access_token().await.unwrap_err();
        assert!(matches!(error, Error::SignInNeeded(_)), "{error}");
        // To sign out when nobody is signed in is no error.
        sign_in.sign_out().unwrap();
    }
    assert_eq!(deployment.state().asked.len(), asked);
}

#[tokio::test]
async fn nobody_signed_in_is_a_sign_in_needed() {
    let deployment = Deployment::start().await;
    let machine = Machine::new(&deployment);

    let error = machine.sign_in.access_token().await.unwrap_err();
    assert!(matches!(error, Error::SignInNeeded(_)), "{error}");
    assert!(deployment.state().asked.is_empty());
}

#[tokio::test]
async fn an_access_token_is_renewed_shortly_before_it_expires() {
    for (expires_in, renewals) in [(300, 0), (90, 0), (45, 2), (0, 2)] {
        let deployment = Deployment::start().await;
        let machine = Machine::new(&deployment);
        // The check of the token itself allows for a clock that is a little off.
        deployment.state().expires_in = expires_in;
        machine.sign_in().await.unwrap();
        for _ in 0..2 {
            machine.sign_in.access_token().await.unwrap();
        }
        let requests = deployment.state().token_requests.len();
        assert_eq!(requests, 1 + renewals, "{expires_in}");
    }
}

#[tokio::test]
async fn a_life_of_an_access_token_that_makes_no_sense_is_none() {
    for expires_in in [Value::Null, json!(u64::MAX)] {
        let (deployment, machine) = signed_in().await;
        deployment.state().token_answer = json!({ "expires_in": expires_in });
        let later = machine.another_run(&deployment);
        for renewals in 1..=2 {
            later.access_token().await.unwrap();
            let requests = deployment.state().token_requests.len();
            assert_eq!(requests, 1 + renewals, "{expires_in}");
        }
    }
}

#[tokio::test]
async fn callers_at_the_same_time_share_one_renewal() {
    let (deployment, machine) = signed_in().await;
    let later = machine.another_run(&deployment);
    let ask = || later.access_token();

    let (one, two, three, four) = tokio::join!(ask(), ask(), ask(), ask());

    let one = one.unwrap();
    for other in [two, three, four] {
        assert_eq!(other.unwrap(), one);
    }
    assert_eq!(deployment.state().token_requests.len(), 2);

    // One that fails is shared too, and the next caller tries again.
    let later = machine.another_run(&deployment);
    let ask = || later.access_token();
    let unavailable = (503, "text/plain", String::new());
    deployment.state().answers.insert(DOCUMENT, unavailable);
    let asked = deployment.state().asked.len();
    for tries in 1..=2 {
        let (one, two) = tokio::join!(ask(), ask());
        assert!(one.is_err() && two.is_err());
        assert_eq!(deployment.state().asked.len(), asked + tries);
    }
}

#[tokio::test]
async fn a_renewal_goes_on_when_its_caller_gives_up() {
    let (deployment, machine) = signed_in().await;
    deployment.state().rotates = true;
    let hold = deployment.hold();
    let later = machine.another_run(&deployment);

    tokio::select! {
        _ = later.access_token() => panic!("the token endpoint answered"),
        () = deployment.asked(TOKEN, 2) => hold.close(),
    }
    let kept = async {
        while machine.kept().contains("\"refresh-token-2\"") {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    let kept = timeout(Duration::from_secs(20), kept).await;
    kept.expect("the renewal does not go on");

    later.access_token().await.unwrap();
    assert_eq!(deployment.state().token_requests.len(), 2);
}

#[tokio::test]
async fn a_new_refresh_token_takes_the_place_of_the_old_one() {
    let (deployment, machine) = signed_in().await;
    deployment.state().rotates = true;

    for _ in 0..3 {
        let before = machine.kept();
        machine
            .another_run(&deployment)
            .access_token()
            .await
            .unwrap();
        assert_ne!(machine.kept(), before);
    }
}

#[tokio::test]
async fn a_renewal_that_another_run_overtook_uses_what_that_run_kept() {
    let (deployment, machine) = signed_in().await;
    deployment.state().rotates = true;
    let hold = deployment.hold();
    let (slow, quick) = (
        machine.another_run(&deployment),
        machine.another_run(&deployment),
    );

    let (slow, quick) = tokio::join!(slow.access_token(), async {
        deployment.asked(TOKEN, 2).await;
        deployment.state().hold = None;
        let quick = quick.access_token().await;
        hold.close();
        quick
    });

    quick.unwrap();
    slow.unwrap();
    // The first of the slow run's two requests came last, with a token that no
    // longer held.
    assert_eq!(deployment.state().token_requests.len(), 4);
    machine
        .another_run(&deployment)
        .access_token()
        .await
        .unwrap();
}

#[tokio::test]
async fn a_refresh_token_that_no_longer_holds_is_a_sign_in_needed() {
    let (deployment, machine) = signed_in().await;
    deployment.state().refresh_tokens.clear();
    let later = machine.another_run(&deployment);

    let error = later.access_token().await.unwrap_err();
    assert_eq!(error, Error::SignInNeeded("invalid_grant".into()));

    machine.sign_in().await.unwrap();
    later.access_token().await.unwrap();
}

#[tokio::test]
async fn a_renewal_that_cannot_be_asked_for_is_a_broker_unreachable_and_keeps_the_sign_in() {
    let (deployment, machine) = signed_in().await;
    let later = machine.another_run(&deployment);
    for path in [DOCUMENT, TOKEN] {
        for status in [429, 500, 503] {
            let answer = (status, "text/plain", String::new());
            deployment.state().answers.insert(path, answer);
            let error = later.access_token().await.unwrap_err();
            assert!(
                matches!(error, Error::BrokerUnreachable(_)),
                "{path} {status} {error}"
            );
        }
        deployment.state().answers.clear();
    }
    later.access_token().await.unwrap();

    let later = machine.another_run(&deployment);
    deployment.stop();
    let error = later.access_token().await.unwrap_err();
    assert!(matches!(error, Error::BrokerUnreachable(_)), "{error}");
    machine.kept();
}

#[tokio::test]
async fn a_refresh_token_goes_only_where_it_came_from() {
    let (deployment, machine) = signed_in().await;
    let document = deployment.state().document.clone();
    let thief = Deployment::start().await;
    let theirs = |path| json!(format!("{}{path}", thief.url));
    for (member, value) in [
        ("token_endpoint", theirs(TOKEN)),
        ("issuer", theirs("/us-east-1_Pool")),
    ] {
        let server =
            json!({ member: value, "authorization_endpoint": theirs("/oauth2/authorize") });
        let mut changed = document.clone();
        merge(&mut changed["authorization_server"], &server);
        if member == "issuer" {
            merge(
                &mut changed["authorization_server"],
                &json!({
                    "authorization_endpoint": document["authorization_server"]["authorization_endpoint"],
                }),
            );
        }
        deployment.state().document = changed;
        let error = machine
            .another_run(&deployment)
            .access_token()
            .await
            .unwrap_err();
        assert!(matches!(error, Error::SignInNeeded(_)), "{member} {error}");
    }
    merge(
        &mut deployment.state().document,
        &json!({"client_id": "another"}),
    );
    let error = machine
        .another_run(&deployment)
        .access_token()
        .await
        .unwrap_err();
    assert!(matches!(error, Error::SignInNeeded(_)), "{error}");

    assert!(thief.state().asked.is_empty());
    assert_eq!(deployment.state().token_requests.len(), 1);
}

#[tokio::test]
async fn a_redirect_takes_no_token_and_no_code_elsewhere() {
    let thief = Deployment::start().await;
    for path in [TOKEN, KEYS, DOCUMENT] {
        let (deployment, machine) = signed_in().await;
        let answer = (307, "text/plain", format!("{}{path}", thief.url));
        deployment.state().answers.insert(path, answer);

        let error = match path {
            DOCUMENT => machine.no_sign_in().await,
            _ => machine.sign_in().await.unwrap_err(),
        };
        assert!(matches!(error, Error::BrokerUnreachable(_)), "{error}");
        if path != KEYS {
            let later = machine.another_run(&deployment);
            later.access_token().await.unwrap_err();
        }
    }
    assert!(thief.state().asked.is_empty());
}

#[tokio::test]
async fn a_renewal_does_not_undo_a_sign_out() {
    for same_run in [true, false] {
        let (deployment, machine) = signed_in().await;
        deployment.state().rotates = true;
        let hold = deployment.hold();
        let later = machine.another_run(&deployment);
        let (token, ()) = tokio::join!(later.access_token(), async {
            deployment.asked(TOKEN, 2).await;
            if same_run {
                later.sign_out().unwrap();
            } else {
                machine.sign_in.sign_out().unwrap();
            }
            hold.close();
        });

        let error = token.unwrap_err();
        assert!(matches!(error, Error::SignInNeeded(_)), "{error}");
        assert_eq!(files(machine.folder.path()), []);
        later.access_token().await.unwrap_err();
    }
}

#[tokio::test]
async fn a_file_that_is_no_sign_in_is_a_sign_in_needed() {
    let (deployment, machine) = signed_in().await;
    let (file, text) = files(machine.folder.path()).pop().unwrap();
    for rubbish in ["", "{}", &text[..text.len() / 2], "\u{0}\u{0}"] {
        std::fs::write(&file, rubbish).unwrap();
        let error = machine
            .another_run(&deployment)
            .access_token()
            .await
            .unwrap_err();
        assert!(matches!(error, Error::SignInNeeded(_)), "{error}");
        assert!(
            error.to_string().contains(file.to_str().unwrap()),
            "{error}"
        );
        assert!(!error.to_string().contains("refresh-token"), "{error}");
    }
    machine.sign_in().await.unwrap();
    assert_eq!(files(machine.folder.path()).len(), 1);
}

#[tokio::test]
async fn a_sign_in_that_cannot_be_kept_is_no_sign_in() {
    let deployment = Deployment::start().await;
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("a-file");
    std::fs::write(&file, "").unwrap();
    let machine = Machine {
        sign_in: SignIn::new(&deployment.url, file.join("sign-in")).unwrap(),
        folder,
    };

    let error = machine.sign_in().await.unwrap_err();
    assert!(matches!(error, Error::SignInNeeded(_)), "{error}");
    machine.sign_in.access_token().await.unwrap_err();
}
