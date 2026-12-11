//! The sign-in helper, against a stand-in for a deployment.

mod stand_in;

use std::time::Duration;

use serde_json::{Value, json};
use stand_in::{Deployment, files, get, get_with, merge, sign_in_at, sign_out_at, try_get};
use tempfile::TempDir;
use tokio::{
    net::{TcpSocket, TcpStream},
    sync::oneshot,
    time::timeout,
};
use url::Url;
use zae_tunnel_client::{AccessToken, BROWSER_PATIENCE, CONFIRMING, Client, Error, SignIn};

/// A sign-out with a browser that does as it should at the sign-out page.
trait SignsOutInBrowser {
    fn sign_out_in_browser(&self) -> impl Future<Output = Result<(), Error>> + Send;
}

impl SignsOutInBrowser for SignIn {
    fn sign_out_in_browser(&self) -> impl Future<Output = Result<(), Error>> + Send {
        let sign_in = self.clone();
        async move {
            let (open, opened) = oneshot::channel::<String>();
            let browser = async {
                // Nothing is opened when the sign-out cannot send the browser anywhere.
                if let Ok(address) = opened.await {
                    let page = sign_out_at(&address).await;
                    assert_eq!(page.status, 200, "{page:?}");
                }
            };
            let open = |address: &str| open.send(address.to_owned()).unwrap();
            tokio::join!(sign_in.sign_out(open), browser).0
        }
    }
}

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

/// Every parameter the address sends the person with.
fn parameters(address: &str) -> Vec<(String, String)> {
    let address = Url::parse(address).unwrap();
    address.query_pairs().into_owned().collect()
}

#[tokio::test]
async fn the_sign_in_is_for_the_broker_and_says_so_in_one_form_of_its_url() {
    let deployment = Deployment::start().await;
    for given in [deployment.url.clone(), format!("{}/", deployment.url)] {
        let folder = tempfile::tempdir().unwrap();
        let machine = Machine {
            sign_in: SignIn::new(&given, folder.path()).unwrap(),
            folder,
        };
        let browser = async |address: String| {
            get(&sign_in_at(&address).await).await;
            address
        };
        let (result, address) = machine.sign_in_with(browser).await;
        result.unwrap();

        let mut resources = parameters(&address);
        resources.retain(|(name, _)| name == "resource");
        assert_eq!(resources, [("resource".into(), deployment.url.clone())]);
        // Only there: a renewal is for what the sign-in was for.
        for request in &deployment.state().token_requests {
            assert!(!request.contains_key("resource"), "{request:?}");
        }
    }
}

#[tokio::test]
async fn a_token_from_another_deployments_sign_in_is_of_no_use_there() {
    let deployment = Deployment::start().await;
    let hostile = Deployment::start().await;
    // It names the other deployment's real sign-in, client and scope.
    let document = deployment.state().document.clone();
    hostile.state().document = document;
    // A server that gives a token for whatever resource it is asked for.
    deployment.state().refuses_targets = false;
    let machine = Machine::new(&hostile);

    machine.sign_in().await.unwrap();
    let sign_in = machine.sign_in.clone();
    let client = Client::new(&hostile.url, move || {
        let sign_in = sign_in.clone();
        async move { sign_in.access_token().await }
    });
    client.unwrap().tunnels().await.unwrap_err();

    let brought = hostile.state().brought.pop().unwrap();
    assert!(deployment.state().access_tokens.contains(&brought));
    let replayed = move || {
        let brought = brought.clone();
        async move { Ok(AccessToken::new(brought)) }
    };
    let replayed = Client::new(&deployment.url, replayed).unwrap();
    let error = replayed.tunnels().await.unwrap_err();
    assert!(matches!(error, Error::SignInNeeded(_)), "{error}");

    // What the person signs in to themselves is taken.
    let machine = Machine::new(&deployment);
    machine.sign_in().await.unwrap();
    let token = machine.sign_in.access_token().await.unwrap();
    let own = Client::new(&deployment.url, move || {
        let token = token.clone();
        async move { Ok(token) }
    });
    own.unwrap().tunnels().await.unwrap();
}

#[tokio::test]
async fn another_deployments_sign_in_gives_a_hostile_broker_nothing() {
    let deployment = Deployment::start().await;
    let hostile = Deployment::start().await;
    let document = deployment.state().document.clone();
    let its_own = json!({"scope": format!("{}/broker", hostile.url)});
    for (scope, named) in [(json!({}), "invalid_target: "), (its_own, "invalid_scope")] {
        let mut document = document.clone();
        merge(&mut document, &scope);
        hostile.state().document = document;
        let machine = Machine::new(&hostile);

        let error = machine.sign_in().await.unwrap_err();

        assert!(matches!(error, Error::SignInNeeded(_)), "{error}");
        assert!(error.to_string().contains(named), "{error}");
        machine.sign_in.access_token().await.unwrap_err();
    }
    assert_eq!(deployment.state().access_tokens, [""; 0]);
    assert_eq!(hostile.state().brought, [""; 0]);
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
        // The program listens only on this machine.
        (
            json!({"post_logout_redirect_uris": ["http://192.0.2.1:21894/signed-out"]}),
            "post_logout_redirect_uris",
        ),
        (
            json!({"post_logout_redirect_uris": ["http://localhost:21894/signed-out"]}),
            "post_logout_redirect_uris",
        ),
        (
            json!({"post_logout_redirect_uris": ["https://127.0.0.1:21894/signed-out"]}),
            "post_logout_redirect_uris",
        ),
        (
            json!({"post_logout_redirect_uris": ["http://127.0.0.1/signed-out"]}),
            "post_logout_redirect_uris",
        ),
        (
            json!({"post_logout_redirect_uris": ["http://127.0.0.1:21894/signed-out?a=query"]}),
            "post_logout_redirect_uris",
        ),
        // An address of the broker is a URL that a client writes as it, with TLS.
        (json!({"addresses": ["http://broker.example"]}), "addresses"),
        (
            json!({"addresses": ["https://broker.example/a-path"]}),
            "addresses",
        ),
        (json!({"addresses": ["not a URL"]}), "addresses"),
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
        // One that says itself what the sign-in is to ask for.
        (
            "authorization_endpoint",
            json!("SERVER/oauth2/authorize?resource=https%3A%2F%2Fanother.example"),
        ),
        (
            "authorization_endpoint",
            json!("SERVER/oauth2/authorize#a-fragment"),
        ),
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
        ("revocation_endpoint", json!("/oauth2/revoke")),
        (
            "revocation_endpoint",
            json!("http://sign-in.example/oauth2/revoke"),
        ),
        (
            "revocation_endpoint",
            json!("https://sign-in.example/oauth2/revoke"),
        ),
        ("logout_endpoint", json!("/logout")),
        ("logout_endpoint", json!("http://sign-in.example/logout")),
        // Another server's sign-out page, which could be any page at all.
        ("logout_endpoint", json!("https://sign-in.example/logout")),
        (
            "logout_endpoint",
            json!("SERVER/logout?logout_uri=https%3A%2F%2Fanother.example"),
        ),
        ("logout_endpoint", json!("SERVER/logout#a-fragment")),
        ("jwks_uri", Value::Null),
        ("jwks_uri", json!("http://pool.example/jwks.json")),
        // Keys that are not the issuer's.
        (
            "jwks_uri",
            json!("https://pool.example/us-east-1_Pool/.well-known/jwks.json"),
        ),
        (
            "jwks_uri",
            json!("SERVER/us-east-1_Another/.well-known/jwks.json"),
        ),
        (
            "jwks_uri",
            json!("SERVER/us-east-1_Pool2/.well-known/jwks.json"),
        ),
        (
            "jwks_uri",
            json!("SERVER/us-east-1_Pool/../us-east-1_Another/jwks.json"),
        ),
        (
            "jwks_uri",
            json!("SERVER/us-east-1_Pool/%2e%2e/us-east-1_Another/jwks.json"),
        ),
        ("jwks_uri", json!("SERVER/jwks.json")),
        ("jwks_uri", json!("SERVER/us-east-1_Pool")),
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
        let value = value.to_string().replace("SERVER", &deployment.url);
        let value: Value = serde_json::from_str(&value).unwrap();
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
const REVOKE: &str = "/oauth2/revoke";
const KEYS: &str = "/us-east-1_Pool/.well-known/jwks.json";
const LOGOUT: &str = "/logout";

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

type Change = fn(&mut stand_in::State);

/// What makes the access token one that the broker would not take, each with a word
/// of the reason.
const NOT_TAKEN: [(&str, Change); 22] = [
    ("no audience", |state| state.claims = json!({"aud": null})),
    ("another audience", |state| {
        state.claims = json!({"aud": ""})
    }),
    ("another audience", |state| {
        state.claims = json!({"aud": []})
    }),
    ("another audience", |state| {
        state.claims = json!({"aud": "https://another.example"})
    }),
    // Every audience of a token may use it.
    ("another audience", |state| {
        let both = [&state.addresses[0], "https://another.example"];
        state.claims = json!({ "aud": both })
    }),
    // The broker compares them as they are written.
    ("another audience", |state| {
        state.claims = json!({"aud": format!("{}/", state.addresses[0])})
    }),
    ("another audience", |state| {
        state.claims = json!({"aud": state.addresses[0].to_uppercase()})
    }),
    ("another audience", |state| {
        state.claims = json!({"aud": {"0": state.addresses[0]}})
    }),
    ("scope", |state| state.claims = json!({"scope": null})),
    ("scope", |state| state.claims = json!({"scope": "openid"})),
    (
        "scope",
        |state| state.claims = json!({"scope": format!("{}/broker-2", state.addresses[0])}),
    ),
    ("scope", |state| {
        state.claims = json!({"scope": "https://another.example/broker"})
    }),
    ("scope", |state| {
        state.claims = json!({"scope": state.addresses[0]})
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
    ("Bearer", |state| {
        state.token_answer = json!({"token_type": "mac"})
    }),
];

#[tokio::test]
async fn a_sign_in_whose_token_the_broker_would_not_take_is_a_sign_in_needed() {
    let no_refresh_token: (&str, Change) =
        ("refresh token", |state| state.gives_refresh_token = false);
    for (named, change) in NOT_TAKEN.into_iter().chain([no_refresh_token]) {
        let deployment = Deployment::start().await;
        let machine = Machine::new(&deployment);
        change(&mut deployment.state());

        let error = machine.sign_in().await.unwrap_err();
        assert!(matches!(error, Error::SignInNeeded(_)), "{named} {error}");
        assert!(error.to_string().contains(named), "{named} {error}");
        // It is not kept either.
        machine.sign_in.access_token().await.unwrap_err();
        // And what it gave holds no longer.
        assert_eq!(deployment.state().refresh_tokens, [""; 0], "{named}");
    }
}

#[tokio::test]
async fn the_reason_of_a_sign_in_that_is_refused_is_the_first_one() {
    let deployment = Deployment::start().await;
    let machine = Machine::new(&deployment);
    deployment.state().claims = json!({"aud": null});
    let unavailable = (503, "text/plain", String::new());
    deployment.state().answers.insert(REVOKE, unavailable);

    let error = machine.sign_in().await.unwrap_err();

    let reason = "the access token names no audience".to_owned();
    assert_eq!(error, Error::SignInNeeded(reason));
    deployment.asked(REVOKE, 1).await;
}

#[tokio::test]
async fn a_renewed_token_the_broker_would_not_take_is_a_sign_in_needed() {
    for (named, change) in NOT_TAKEN {
        let (deployment, machine) = signed_in().await;
        let later = machine.another_run(&deployment);
        change(&mut deployment.state());

        for _ in 0..2 {
            let error = later.access_token().await.unwrap_err();
            assert!(matches!(error, Error::SignInNeeded(_)), "{named} {error}");
            assert!(error.to_string().contains(named), "{named} {error}");
            let token = deployment.state().access_tokens.pop().unwrap();
            assert!(!error.to_string().contains(&token), "{named} {error}");
        }
    }
}

#[tokio::test]
async fn a_renewed_token_that_is_not_taken_costs_no_sign_in() {
    for (claims, answer) in [
        (json!({"aud": "https://another.example"}), json!({})),
        (json!({}), json!({"scope": "openid"})),
        (json!({}), json!({"token_type": "mac"})),
    ] {
        let (deployment, machine) = signed_in().await;
        deployment.state().rotates = true;
        deployment.state().claims = claims;
        deployment.state().token_answer = answer;
        let later = machine.another_run(&deployment);
        later.access_token().await.unwrap_err();

        // The pool is put right, and what it gave for the token used up is kept.
        deployment.state().claims = json!({});
        deployment.state().token_answer = json!({});
        later.access_token().await.unwrap();
    }
}

#[tokio::test]
async fn a_sign_in_from_before_tokens_named_the_broker_is_a_sign_in_needed() {
    let (deployment, machine) = signed_in().await;
    deployment.state().claims = json!({"aud": null});

    let error = machine.another_run(&deployment).access_token().await;

    let reason = "the access token names no audience".to_owned();
    assert_eq!(error, Err(Error::SignInNeeded(reason)));
}

#[tokio::test]
async fn a_list_of_one_audience_is_that_audience() {
    let deployment = Deployment::start().await;
    let machine = Machine::new(&deployment);
    deployment.state().claims = json!({"aud": [deployment.url]});

    machine.sign_in().await.unwrap();
}

#[tokio::test]
async fn a_later_run_renews_the_access_token_without_asking() {
    let (deployment, machine) = signed_in().await;
    let asked = deployment.state().asked.len();

    let token = machine.another_run(&deployment).access_token().await;

    assert_eq!(token.unwrap().secret().split('.').count(), 3);
    assert_eq!(deployment.state().asked[asked..], [DOCUMENT, TOKEN, KEYS]);
    let request = deployment.state().token_requests[1].clone();
    assert_eq!(request["grant_type"], "refresh_token");
    assert_eq!(machine.kept().matches(&request["refresh_token"]).count(), 1);
}

#[tokio::test]
async fn the_brokers_addresses_are_kept_with_the_sign_in_and_renewed_with_its_document() {
    let deployment = Deployment::start().await;
    let url = &*deployment.url;
    // Other addresses of the broker, each serving a document that lists it back.
    let (custom, added) = (Deployment::start().await, Deployment::start().await);
    for it in [&custom, &added] {
        it.state().addresses.push(url.into());
    }
    let (custom, added) = (&*custom.url, &*added.url);
    deployment.state().addresses.push(custom.into());
    let machine = Machine::new(&deployment);
    assert!(machine.sign_in.addresses().unwrap().is_empty());

    machine.sign_in().await.unwrap();

    let later = machine.another_run(&deployment);
    assert_eq!(later.addresses().unwrap(), [url, custom]);
    // One added since is known once the document is read again, as a renewal does, and
    // the sign-in is the same.
    deployment.state().addresses.push(added.into());
    later.access_token().await.unwrap();
    assert_eq!(later.addresses().unwrap(), [url, custom, added]);
    assert_eq!(
        machine.another_run(&deployment).addresses().unwrap(),
        [url, custom, added]
    );
    machine
        .another_run(&deployment)
        .access_token()
        .await
        .unwrap();
    // Gone with the sign-in.
    later.sign_out_in_browser().await.unwrap();
    assert!(later.addresses().unwrap().is_empty());
}

#[tokio::test]
async fn an_address_is_kept_only_where_its_own_document_lists_the_broker_back() {
    let deployment = Deployment::start().await;
    let url = &*deployment.url;
    // Another address of the broker: its document lists the one signed in through.
    let custom = Deployment::start().await;
    custom.state().addresses.push(url.into());
    // Another broker's, which lists only its own.
    let another = Deployment::start().await;
    // One whose document cannot be read, one whose document is no JSON, and one that
    // sends the request back to the broker's own document.
    let gone = Deployment::start().await;
    gone.stop();
    let garbled = Deployment::start().await;
    let no_json = (200, "application/json", "{\"addresses\": [".to_owned());
    garbled.state().answers.insert(DOCUMENT, no_json);
    let sent_back = Deployment::start().await;
    let back = (302, "", format!("{url}{DOCUMENT}"));
    sent_back.state().answers.insert(DOCUMENT, back);
    for it in [&custom, &another, &gone, &garbled, &sent_back] {
        deployment.state().addresses.push(it.url.clone());
    }
    let machine = Machine::new(&deployment);

    machine.sign_in().await.unwrap();

    let later = machine.another_run(&deployment);
    assert_eq!(later.addresses().unwrap(), [url, &*custom.url]);
    // Checked again whenever the document is read: one that no longer lists the broker
    // back is no longer kept, and the sign-in holds.
    custom.state().addresses = vec![custom.url.clone()];
    later.access_token().await.unwrap();
    assert_eq!(later.addresses().unwrap(), [url]);
}

#[tokio::test]
async fn an_address_that_never_answers_holds_a_sign_in_up_only_briefly() {
    let deployment = Deployment::start().await;
    // A retired address that still takes a connection, and never answers.
    let silent = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let silent_url = format!("http://{}", silent.local_addr().unwrap());
    tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((socket, _)) = silent.accept().await {
            held.push(socket);
        }
    });
    deployment.state().addresses.push(silent_url);
    let machine = Machine::new(&deployment);
    let started = std::time::Instant::now();

    machine.sign_in().await.unwrap();
    let later = machine.another_run(&deployment);
    later.access_token().await.unwrap();

    // The sign-in and the renewal each wait once for the silent address, at most
    // CONFIRMING, since the addresses are read side by side; the rest, against the stand-in
    // on loopback, about 0.1 s: the test ran in 6.1 s, twice. One CONFIRMING more is the
    // margin.
    let took = started.elapsed();
    assert!(took < 3 * CONFIRMING, "{took:?}");
    assert_eq!(later.addresses().unwrap(), [&*deployment.url]);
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

    machines[0].sign_in.sign_out_in_browser().await.unwrap();

    let later = |deployment: &Deployment| SignIn::new(&deployment.url, folder.path()).unwrap();
    later(&one).access_token().await.unwrap_err();
    later(&other).access_token().await.unwrap();
}

#[tokio::test]
async fn signing_out_removes_the_file_and_forgets_the_token() {
    let (deployment, machine) = signed_in().await;
    let asked = deployment.state().asked.len();

    machine.sign_in.sign_out_in_browser().await.unwrap();

    assert_eq!(files(machine.folder.path()), []);
    for sign_in in [&machine.sign_in, &machine.another_run(&deployment)] {
        let error = sign_in.access_token().await.unwrap_err();
        assert!(matches!(error, Error::SignInNeeded(_)), "{error}");
        // To sign out when nobody is signed in is no error.
        sign_in.sign_out_in_browser().await.unwrap();
    }
    // Once to revoke it. Each sign-out reads the document once, and sends the browser
    // to the sign-out page.
    let asked = &deployment.state().asked[asked..];
    let nobody = [DOCUMENT, LOGOUT].repeat(2);
    assert_eq!(asked, [&[DOCUMENT, REVOKE, LOGOUT][..], &nobody].concat());
}

#[tokio::test]
async fn signing_out_revokes_the_refresh_token() {
    let (deployment, machine) = signed_in().await;
    let token = deployment.state().refresh_tokens[0].clone();
    let (file, text) = files(machine.folder.path()).pop().unwrap();

    machine.sign_in.sign_out_in_browser().await.unwrap();

    let revocation = [("token", &*token), ("client_id", stand_in::CLIENT_ID)];
    let revocation = revocation.map(|(name, value)| (name.to_owned(), value.to_owned()));
    assert_eq!(deployment.state().revocations, [revocation.into()]);
    // A copy of the file is of no use.
    std::fs::write(&file, text).unwrap();
    let error = machine.another_run(&deployment).access_token().await;
    assert_eq!(error, Err(Error::SignInNeeded("invalid_grant".into())));
}

/// Where the deployment sends the browser back to from its sign-out page.
fn signed_out_addresses(deployment: &Deployment) -> Vec<String> {
    let document = &deployment.state().document;
    let addresses = document["post_logout_redirect_uris"].as_array().unwrap();
    addresses
        .iter()
        .map(|it| it.as_str().unwrap().to_owned())
        .collect()
}

/// Takes the port of each address, until what this returns is dropped.
fn take_ports(addresses: &[String]) -> Vec<std::net::TcpListener> {
    let port = |address: &String| Url::parse(address).unwrap().port().unwrap();
    let take = |address| std::net::TcpListener::bind(("127.0.0.1", port(address))).unwrap();
    addresses.iter().map(take).collect()
}

#[tokio::test]
async fn signing_out_ends_the_sign_in_in_the_browser_at_the_user_pools_sign_out_page() {
    let (deployment, machine) = signed_in().await;
    let back = signed_out_addresses(&deployment)[0].clone();

    let (open, opened) = oneshot::channel();
    let open = |address: &str| open.send(address.to_owned()).unwrap();
    let (signed_out, (address, page)) = tokio::join!(machine.sign_in.sign_out(open), async {
        let address = opened.await.unwrap();
        let page = sign_out_at(&address).await;
        (address, page)
    });

    signed_out.unwrap();
    assert!(
        address.starts_with(&format!("{}{LOGOUT}?", deployment.url)),
        "{address}"
    );
    let logout = [("client_id", stand_in::CLIENT_ID), ("logout_uri", &*back)];
    let logout = logout.map(|(name, value)| (name.to_owned(), value.to_owned()));
    assert_eq!(deployment.state().logouts, [logout.into()]);
    assert_eq!(page.status, 200);
    assert!(page.text.contains("signed you out"), "{page:?}");
    assert_eq!(files(machine.folder.path()), []);
}

#[tokio::test]
async fn only_the_browsers_page_ends_the_wait_and_not_what_another_page_loads() {
    let (deployment, machine) = signed_in().await;
    let back = signed_out_addresses(&deployment)[0].clone();

    let (open, opened) = oneshot::channel();
    let open = |address: &str| open.send(address.to_owned()).unwrap();
    let (signed_out, (image, page)) = tokio::join!(machine.sign_in.sign_out(open), async {
        opened.await.unwrap();
        // Another page that loads it as an image, while the browser is on its way.
        let image = get_with(&back, &[("sec-fetch-dest", "image")]).await;
        let browser = [
            ("sec-fetch-dest", "document"),
            ("sec-fetch-mode", "navigate"),
        ];
        (image, get_with(&back, &browser).await)
    });

    signed_out.unwrap();
    assert_eq!(image.status, 404, "{image:?}");
    assert_eq!(page.status, 200, "{page:?}");
}

#[tokio::test]
async fn a_port_to_come_back_to_that_is_taken_is_passed_over() {
    let (deployment, machine) = signed_in().await;
    let backs = signed_out_addresses(&deployment);
    let _taken = take_ports(&backs[..1]);

    machine.sign_in.sign_out_in_browser().await.unwrap();

    assert_eq!(deployment.state().logouts[0]["logout_uri"], backs[1]);
}

#[tokio::test]
async fn a_sign_out_that_cannot_send_the_browser_anywhere_says_so_and_removes_the_file() {
    type Change = fn(&Deployment) -> Vec<std::net::TcpListener>;
    let changes: [(&str, Change); 3] = [
        ("no port to come back to is free", |deployment| {
            take_ports(&signed_out_addresses(deployment))
        }),
        // A broker from before it named them.
        ("names no logout_endpoint", |deployment| {
            let mut state = deployment.state();
            merge(
                &mut state.document["authorization_server"],
                &json!({"logout_endpoint": null}),
            );
            Vec::new()
        }),
        ("names no post_logout_redirect_uris", |deployment| {
            let mut state = deployment.state();
            merge(
                &mut state.document,
                &json!({"post_logout_redirect_uris": null}),
            );
            Vec::new()
        }),
    ];
    for (named, change) in changes {
        let (deployment, machine) = signed_in().await;
        let _taken = change(&deployment);

        let open = |address: &str| panic!("{address} was opened");
        let error = machine.sign_in.sign_out(open).await.unwrap_err();

        assert!(matches!(error, Error::SignOutIncomplete(_)), "{error}");
        let reason = error.to_string();
        assert!(
            reason.contains("the browser's sign-in may still hold: "),
            "{reason}"
        );
        assert!(reason.contains(named), "{named} {reason}");
        assert!(!reason.contains("refresh token"), "{reason}");
        assert_eq!(files(machine.folder.path()), []);
        assert_eq!(deployment.state().refresh_tokens, [""; 0]);
    }
}

#[tokio::test]
async fn a_browser_that_does_not_come_back_is_said_and_the_file_is_removed() {
    let (deployment, machine) = signed_in().await;

    // Nobody opens it, and the wait is let run out at once.
    let open = |_: &str| tokio::time::pause();
    let error = machine.sign_in.sign_out(open).await.unwrap_err();

    let reason = error.to_string();
    let minutes = BROWSER_PATIENCE.as_secs() / 60;
    let said = format!(
        "the browser's sign-in may still hold: the browser did not come back within {minutes} minutes"
    );
    assert!(reason.contains(&said), "{reason}");
    assert!(!reason.contains("refresh token"), "{reason}");
    assert_eq!(files(machine.folder.path()), []);
    assert_eq!(deployment.state().refresh_tokens, [""; 0]);
}

#[tokio::test]
async fn signing_out_when_nobody_is_signed_in_still_ends_the_browsers_sign_in() {
    let deployment = Deployment::start().await;
    let machine = Machine::new(&deployment);

    machine.sign_in.sign_out_in_browser().await.unwrap();

    assert_eq!(deployment.state().logouts.len(), 1);
    assert_eq!(deployment.state().revocations.len(), 0);
}

#[tokio::test]
async fn signing_in_again_revokes_the_refresh_token_it_takes_the_place_of() {
    // In the same run of a program, and in another.
    for same_run in [true, false] {
        let (deployment, mut machine) = signed_in().await;
        let old = deployment.state().refresh_tokens[0].clone();
        if !same_run {
            machine.sign_in = machine.another_run(&deployment);
        }

        machine.sign_in().await.unwrap();

        let revoked = deployment.state().revocations.clone();
        let revoked: Vec<_> = revoked.iter().map(|it| &it["token"]).collect();
        assert_eq!(revoked, [&old], "{same_run}");
        // The one that is kept holds.
        assert!(!machine.kept().contains(&format!("\"{old}\"")));
        let later = machine.another_run(&deployment);
        later.access_token().await.unwrap();
    }
}

#[tokio::test]
async fn a_new_sign_in_holds_though_the_old_one_could_not_be_revoked() {
    // `None` is a broker that names no revocation endpoint.
    for status in [Some(503), Some(400), Some(429), None] {
        let (deployment, machine) = signed_in().await;
        if let Some(status) = status {
            let refused = (status, "application/json", "{}".to_owned());
            deployment.state().answers.insert(REVOKE, refused);
        } else {
            let server = &mut deployment.state().document["authorization_server"];
            merge(server, &json!({"revocation_endpoint": null}));
        }

        machine.sign_in().await.unwrap();

        assert_eq!(deployment.state().refresh_tokens.len(), 2, "{status:?}");
        machine.sign_in.access_token().await.unwrap();
        let later = machine.another_run(&deployment);
        later.access_token().await.unwrap();
    }
}

#[tokio::test]
async fn a_refresh_token_that_is_given_again_is_not_revoked() {
    let (deployment, machine) = signed_in().await;
    let old = deployment.state().refresh_tokens[0].clone();
    deployment.state().token_answer = json!({"refresh_token": old});

    machine.sign_in().await.unwrap();

    assert!(machine.kept().contains(&format!("\"{old}\"")));
    assert_eq!(deployment.state().revocations.len(), 0);
}

#[tokio::test]
async fn signing_in_again_sends_the_old_refresh_token_only_where_it_came_from() {
    let (deployment, machine) = signed_in().await;
    // The broker is moved to another sign-in, which the person then uses.
    let another = Deployment::start().await;
    another.state().addresses = vec![deployment.url.clone()];
    another.state().resource_servers = vec![deployment.url.clone()];
    let mut document = another.state().document.clone();
    document["scope"] = deployment.state().document["scope"].clone();
    deployment.state().document = document;

    machine.sign_in().await.unwrap();

    assert_eq!(another.state().revocations.len(), 0);
    assert_eq!(deployment.state().revocations.len(), 0);
    let later = machine.another_run(&deployment);
    later.access_token().await.unwrap();
}

#[tokio::test]
async fn a_sign_in_that_is_refused_revokes_no_sign_in_before_it() {
    let (deployment, machine) = signed_in().await;
    let old = deployment.state().refresh_tokens[0].clone();
    deployment.state().claims = json!({"aud": "https://another.example"});

    machine.sign_in().await.unwrap_err();

    let revoked = deployment.state().revocations.clone();
    assert_eq!(revoked.len(), 1);
    assert_ne!(revoked[0]["token"], old);
    deployment.state().claims = json!({});
    let later = machine.another_run(&deployment);
    later.access_token().await.unwrap();
}

#[tokio::test]
async fn signing_in_again_revokes_what_a_renewal_under_way_got() {
    let (deployment, mut machine) = signed_in().await;
    deployment.state().rotates = true;
    // A run that has to renew.
    machine.sign_in = machine.another_run(&deployment);
    // Its answer is on the way, so the old refresh token holds no more.
    let hold = deployment.hold(TOKEN);
    deployment.state().holds_answer = true;
    let renewing = machine.sign_in.clone();
    let renewal = tokio::spawn(async move { renewing.access_token().await });
    deployment.asked(TOKEN, 2).await;
    // The sign-in's own request is not held.
    deployment.state().hold = None;

    let (signed_in, ()) = tokio::join!(machine.sign_in(), async {
        deployment.asked(TOKEN, 3).await;
        // Time to keep the new sign-in, if it did not wait.
        tokio::time::sleep(Duration::from_millis(300)).await;
        hold.close();
    });

    signed_in.unwrap();
    renewal.await.unwrap().unwrap();
    // What is kept holds, and nothing else does.
    let hold = deployment.state().refresh_tokens.clone();
    assert_eq!(hold.len(), 1, "{hold:?}");
    assert!(machine.kept().contains(&format!("\"{}\"", hold[0])));
}

#[tokio::test]
async fn a_revocation_that_failed_is_said_and_the_file_is_removed() {
    type Change = fn(&Deployment, &Deployment);
    fn answer(deployment: &Deployment, path: &'static str, answer: (u16, &str)) {
        let answer = (answer.0, "application/json", answer.1.to_owned());
        deployment.state().answers.insert(path, answer);
    }
    fn server(deployment: &Deployment, change: &Value) {
        let mut state = deployment.state();
        merge(&mut state.document["authorization_server"], change);
    }
    let changes: [(&str, Change); 16] = [
        ("unsupported_token_type", |deployment, _| {
            let refused = r#"{"error": "unsupported_token_type"}"#;
            answer(deployment, REVOKE, (400, refused));
        }),
        ("400", |deployment, _| answer(deployment, REVOKE, (400, ""))),
        ("403", |deployment, _| {
            answer(deployment, REVOKE, (403, "{}"))
        }),
        ("404", |deployment, _| {
            answer(deployment, REVOKE, (404, "{}"))
        }),
        ("429", |deployment, _| answer(deployment, REVOKE, (429, ""))),
        ("503", |deployment, _| answer(deployment, REVOKE, (503, ""))),
        // A redirect leads the token nowhere.
        ("307", |deployment, thief| {
            answer(deployment, REVOKE, (307, &format!("{}{REVOKE}", thief.url)));
        }),
        ("503", |deployment, _| {
            answer(deployment, DOCUMENT, (503, ""))
        }),
        ("zae-tunnel: ", |deployment, _| {
            answer(deployment, DOCUMENT, (200, "{}"));
        }),
        // A broker from before it named one.
        ("no revocation_endpoint", |deployment, _| {
            server(deployment, &json!({"revocation_endpoint": null}));
        }),
        ("revocation_endpoint", |deployment, _| {
            server(deployment, &json!({"revocation_endpoint": REVOKE}));
        }),
        ("revocation_endpoint", |deployment, thief| {
            let theirs = format!("{}{REVOKE}", thief.url);
            server(deployment, &json!({"revocation_endpoint": theirs}));
        }),
        // Everything moved: it is not where the refresh token came from.
        ("another one now", |deployment, thief| {
            let theirs = thief.state().document["authorization_server"].clone();
            server(deployment, &theirs);
        }),
        ("another one now", |deployment, thief| {
            let theirs = format!("{}/us-east-1_Pool", thief.url);
            let keys = format!("{}{KEYS}", thief.url);
            server(deployment, &json!({"issuer": theirs, "jwks_uri": keys}));
        }),
        ("another one now", |deployment, _| {
            deployment.state().document["client_id"] = json!("another");
        }),
        ("127.0.0.1", |deployment, _| deployment.stop()),
    ];
    for (named, change) in changes {
        let thief = Deployment::start().await;
        let (deployment, machine) = signed_in().await;
        change(&deployment, &thief);

        let later = machine.another_run(&deployment);
        let error = later.sign_out_in_browser().await.unwrap_err();

        assert!(
            matches!(error, Error::SignOutIncomplete(_)),
            "{named} {error}"
        );
        assert_eq!(error.name(), "sign-out incomplete");
        let reason = error.to_string();
        assert!(reason.contains(named), "{named} {reason}");
        assert!(reason.contains("may still hold"), "{named} {reason}");
        assert!(!reason.contains("refresh-token"), "{named} {reason}");
        assert_eq!(files(machine.folder.path()), [], "{named}");
        assert!(thief.state().asked.is_empty(), "{named}");
        let error = later.access_token().await.unwrap_err();
        assert!(matches!(error, Error::SignInNeeded(_)), "{named} {error}");
    }
}

#[tokio::test]
async fn a_broker_that_names_nothing_of_signing_out_can_be_signed_in_to() {
    let deployment = Deployment::start().await;
    let machine = Machine::new(&deployment);
    merge(
        &mut deployment.state().document["authorization_server"],
        &json!({"revocation_endpoint": null, "logout_endpoint": null}),
    );
    merge(
        &mut deployment.state().document,
        &json!({"post_logout_redirect_uris": null}),
    );

    machine.sign_in().await.unwrap();
    let later = machine.another_run(&deployment);
    later.access_token().await.unwrap();
}

#[tokio::test]
async fn signing_out_removes_a_file_that_is_no_sign_in_and_says_so() {
    let (deployment, machine) = signed_in().await;
    let (file, text) = files(machine.folder.path()).pop().unwrap();
    std::fs::write(&file, &text[..text.len() / 2]).unwrap();

    let error = machine.another_run(&deployment).sign_out_in_browser().await;

    let error = error.unwrap_err();
    assert!(matches!(error, Error::SignOutIncomplete(_)), "{error}");
    assert!(error.to_string().contains("not a sign-in"), "{error}");
    assert_eq!(files(machine.folder.path()), []);
}

#[cfg(unix)]
#[tokio::test]
async fn a_file_that_cannot_be_removed_is_said_and_its_token_is_revoked() {
    use std::{fs, os::unix::fs::PermissionsExt};
    let (deployment, machine) = signed_in().await;
    let folder = machine.folder.path().join("sign-in");
    let open = |mode| fs::set_permissions(&folder, fs::Permissions::from_mode(mode)).unwrap();

    open(0o500);
    let result = machine.sign_in.sign_out_in_browser().await;
    open(0o700);

    let error = result.unwrap_err();
    assert!(matches!(error, Error::SignOutIncomplete(_)), "{error}");
    assert!(error.to_string().contains("cannot be removed"), "{error}");
    assert!(!error.to_string().contains("may still hold"), "{error}");
    assert_eq!(deployment.state().refresh_tokens, [""; 0]);
}

#[tokio::test]
async fn a_refresh_token_that_comes_after_a_sign_out_is_revoked_too() {
    for same_run in [true, false] {
        let (deployment, machine) = signed_in().await;
        deployment.state().rotates = true;
        let renewing = deployment.hold(TOKEN);
        let later = machine.another_run(&deployment);
        let out = if same_run { &later } else { &machine.sign_in };
        let (token, signed_out, ()) = tokio::join!(
            later.access_token(),
            async {
                deployment.asked(TOKEN, 2).await;
                out.sign_out_in_browser().await
            },
            async {
                deployment.asked(TOKEN, 2).await;
                let revoking = deployment.hold(REVOKE);
                deployment.asked(REVOKE, 1).await;
                // The file is gone, and the new refresh token comes before the old
                // one is revoked.
                assert_eq!(files(machine.folder.path()), []);
                renewing.close();
                deployment.asked(REVOKE, 2).await;
                revoking.close();
            }
        );

        token.unwrap_err();
        signed_out.unwrap();
        assert_eq!(deployment.state().refresh_tokens, [""; 0]);
        assert_eq!(files(machine.folder.path()), []);
    }
}

#[tokio::test]
async fn a_refresh_token_that_comes_after_a_sign_out_and_stays_is_said() {
    for same_run in [true, false] {
        let (deployment, machine) = signed_in().await;
        deployment.state().rotates = true;
        let renewing = deployment.hold(TOKEN);
        let later = machine.another_run(&deployment);
        let out = if same_run { &later } else { &machine.sign_in };
        let (token, signed_out, ()) = tokio::join!(
            later.access_token(),
            async {
                deployment.asked(TOKEN, 2).await;
                out.sign_out_in_browser().await
            },
            async {
                deployment.asked(TOKEN, 2).await;
                let revoking = deployment.hold(REVOKE);
                deployment.asked(REVOKE, 1).await;
                // The old token can be revoked, and the new one cannot.
                let unavailable = (503, "text/plain", String::new());
                deployment.state().answers.insert(REVOKE, unavailable);
                renewing.close();
                deployment.asked(REVOKE, 2).await;
                revoking.close();
            }
        );

        assert_eq!(deployment.state().refresh_tokens.len(), 1);
        // Who asked for the token is told, in whatever program that was.
        let error = token.unwrap_err();
        assert!(matches!(error, Error::SignInNeeded(_)), "{error}");
        assert!(error.to_string().contains("may still hold"), "{error}");
        if same_run {
            let error = signed_out.unwrap_err();
            assert!(matches!(error, Error::SignOutIncomplete(_)), "{error}");
            assert!(error.to_string().contains("may still hold"), "{error}");
            assert!(error.to_string().contains("503"), "{error}");
        }
        assert_eq!(files(machine.folder.path()), []);
    }
}

#[tokio::test]
async fn a_sign_out_waits_for_a_renewal_that_hangs_no_longer_than_its_request_may_take() {
    let (deployment, machine) = signed_in().await;
    let _renewing = deployment.hold(TOKEN);
    let later = machine.another_run(&deployment);
    let asked = std::time::Instant::now();
    let (token, signed_out, ()) = tokio::join!(
        later.access_token(),
        async {
            deployment.asked(TOKEN, 2).await;
            let signed_out = timeout(Duration::from_secs(35), later.sign_out_in_browser()).await;
            signed_out.expect("the sign-out does not end")
        },
        async {
            deployment.asked(TOKEN, 2).await;
            // The renewal's request is sent by now, so its time limit ends by then.
            let renewal_ends = tokio::time::Instant::now() + Duration::from_secs(30);
            deployment.asked(REVOKE, 1).await;
            tokio::time::sleep(Duration::from_millis(200)).await;
            // Nothing is to be done but to wait for that limit, so the clock is run on
            // to it. It runs as it does again for what comes after: a clock that stays
            // paused runs on to the next timer whenever a socket keeps the runtime waiting,
            // and that timer is the test's own.
            tokio::time::pause();
            tokio::time::advance(renewal_ends - tokio::time::Instant::now()).await;
            tokio::time::resume();
        }
    );

    assert!(asked.elapsed() < Duration::from_secs(20));
    token.unwrap_err();
    // The server may have given a new one that nobody here has read.
    let error = signed_out.unwrap_err();
    assert!(matches!(error, Error::SignOutIncomplete(_)), "{error}");
    assert!(error.to_string().contains("may still hold"), "{error}");
    assert_eq!(files(machine.folder.path()), []);
}

#[tokio::test]
async fn a_renewal_asks_for_nothing_once_the_person_is_signed_out() {
    let (deployment, machine) = signed_in().await;
    let hold = deployment.hold(DOCUMENT);
    let later = machine.another_run(&deployment);
    let (token, ()) = tokio::join!(later.access_token(), async {
        deployment.asked(DOCUMENT, 2).await;
        deployment.state().hold = None;
        later.sign_out_in_browser().await.unwrap();
        hold.close();
    });

    let error = token.unwrap_err();
    assert!(matches!(error, Error::SignInNeeded(_)), "{error}");
    assert_eq!(deployment.state().token_requests.len(), 1);
}

#[tokio::test]
async fn a_refresh_token_that_cannot_be_kept_is_revoked() {
    let (deployment, machine) = signed_in().await;
    deployment.state().rotates = true;
    let renewing = deployment.hold(TOKEN);
    let (file, _) = files(machine.folder.path()).pop().unwrap();
    let later = machine.another_run(&deployment);
    let (token, ()) = tokio::join!(later.access_token(), async {
        deployment.asked(TOKEN, 2).await;
        std::fs::write(&file, "rubbish").unwrap();
        renewing.close();
    });

    let error = token.unwrap_err();
    assert!(error.to_string().contains("not a sign-in"), "{error}");
    assert_eq!(deployment.state().refresh_tokens, [""; 0]);
}

#[tokio::test]
async fn a_sign_out_removes_no_token_it_does_not_revoke() {
    let (deployment, machine) = signed_in().await;
    let first = deployment.state().refresh_tokens[0].clone();
    let (file, text) = files(machine.folder.path()).pop().unwrap();
    // Another program signs in, whenever nobody is, at any time in a sign-out.
    let tokens: Vec<String> = (0..100).map(|i| format!("another-token-{i}")).collect();
    let revoked = |token: &str| {
        let state = deployment.state();
        state.revocations.iter().any(|it| it["token"] == token)
    };
    let (others_file, others) = (file.clone(), tokens.clone());
    let others = std::thread::spawn(move || {
        for token in others {
            let kept = tempfile::NamedTempFile::new_in(others_file.parent().unwrap()).unwrap();
            std::fs::write(kept.path(), text.replace(&first, &token)).unwrap();
            // Once a sign-out of the one before is over, so that the next ones find
            // nobody signed in.
            std::thread::sleep(Duration::from_millis(3));
            while others_file.exists() {
                std::thread::yield_now();
            }
            kept.persist_noclobber(&others_file).unwrap();
        }
    });
    while !others.is_finished() {
        machine.sign_in.sign_out_in_browser().await.unwrap();
    }
    others.join().unwrap();
    machine.sign_in.sign_out_in_browser().await.unwrap();

    let left: Vec<&String> = tokens.iter().filter(|token| !revoked(token)).collect();
    assert_eq!(left, [""; 0]);
    assert_eq!(files(machine.folder.path()), []);
}

#[tokio::test]
async fn what_a_sign_out_that_was_cut_off_left_is_revoked_and_removed_by_the_next_run() {
    for run in ["sign out", "sign in", "renew"] {
        let (deployment, machine) = signed_in().await;
        let (file, _) = files(machine.folder.path()).pop().unwrap();
        let token = deployment.state().refresh_tokens[0].clone();
        // As it is when a sign-out has taken the file and nothing more.
        let mut taken = file.clone().into_os_string();
        taken.push(".out-0123456789abcdef");
        std::fs::rename(&file, &taken).unwrap();

        match run {
            "sign out" => machine.sign_in.sign_out_in_browser().await.unwrap(),
            "sign in" => machine.sign_in().await.unwrap(),
            _ => {
                let later = machine.another_run(&deployment);
                let error = later.access_token().await.unwrap_err();
                assert!(matches!(error, Error::SignInNeeded(_)), "{error}");
            }
        }

        let left = files(machine.folder.path());
        assert!(left.iter().all(|(path, _)| *path == file), "{run} {left:?}");
        let state = deployment.state();
        assert!(!state.refresh_tokens.contains(&token), "{run}");
        assert_eq!(state.revocations.len(), 1, "{run}");
        assert_eq!(state.revocations[0]["token"], token, "{run}");
    }
}

/// What a sign-out that was cut off left is kept until its refresh token is revoked, or
/// until a sign-out says that it was not.
#[tokio::test]
async fn what_a_sign_out_that_was_cut_off_left_stays_until_it_is_revoked() {
    for run in ["sign in", "renew"] {
        for answer in [Some((503, "")), Some((200, "unreadable")), None] {
            let (deployment, machine) = signed_in().await;
            let (file, text) = files(machine.folder.path()).pop().unwrap();
            let token = deployment.state().refresh_tokens[0].clone();
            let mut taken = file.clone().into_os_string();
            taken.push(".out-0123456789abcdef");
            std::fs::rename(&file, &taken).unwrap();
            match answer {
                Some((503, _)) => {
                    let refused = (503, "application/json", String::new());
                    deployment.state().answers.insert(REVOKE, refused);
                }
                // It cannot be read, for now.
                Some(_) => std::fs::write(&taken, "unreadable").unwrap(),
                None => {
                    let server = &mut deployment.state().document["authorization_server"];
                    merge(server, &json!({"revocation_endpoint": null}));
                }
            }

            let later = machine.another_run(&deployment);
            if run == "sign in" {
                machine.sign_in().await.unwrap();
            } else {
                let error = later.access_token().await.unwrap_err();
                assert!(matches!(error, Error::SignInNeeded(_)), "{error}");
            }

            let case = format!("{run} {answer:?}");
            assert!(std::path::Path::new(&taken).exists(), "{case}");
            // Once it can be, it is.
            std::fs::write(&taken, &text).unwrap();
            deployment.state().answers.clear();
            let endpoint = format!("{}{REVOKE}", deployment.url);
            merge(
                &mut deployment.state().document["authorization_server"],
                &json!({"revocation_endpoint": endpoint}),
            );
            later.sign_out_in_browser().await.unwrap();
            assert!(
                !deployment.state().refresh_tokens.contains(&token),
                "{case}"
            );
            assert_eq!(files(machine.folder.path()), [], "{case}");
        }
    }
}

#[cfg(unix)]
#[tokio::test]
async fn a_sign_out_that_cannot_look_for_one_that_was_cut_off_says_so() {
    use std::os::unix::fs::PermissionsExt;
    let (deployment, machine) = signed_in().await;
    let folder = machine.folder.path().join("sign-in");
    let mode = |mode| std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(mode));
    mode(0o300).unwrap();

    let error = machine.sign_in.sign_out_in_browser().await.unwrap_err();

    mode(0o700).unwrap();
    assert!(matches!(error, Error::SignOutIncomplete(_)), "{error}");
    assert!(error.to_string().contains("cannot be listed"), "{error}");
    // What it can do it has done.
    assert_eq!(files(machine.folder.path()), []);
    assert_eq!(deployment.state().revocations.len(), 1);
}

#[tokio::test]
async fn what_a_sign_out_that_was_cut_off_left_is_one_brokers_alone() {
    let (one, other) = (Deployment::start().await, Deployment::start().await);
    let folder = tempfile::tempdir().unwrap();
    let sign_in = |deployment: &Deployment| SignIn::new(&deployment.url, folder.path()).unwrap();
    for deployment in [&one, &other] {
        let machine = Machine {
            sign_in: sign_in(deployment),
            folder: tempfile::tempdir().unwrap(),
        };
        machine.sign_in().await.unwrap();
    }
    for (file, _) in files(folder.path()) {
        let mut taken = file.clone().into_os_string();
        taken.push(".out-0123456789abcdef");
        std::fs::rename(&file, &taken).unwrap();
    }

    sign_in(&one).sign_out_in_browser().await.unwrap();

    assert_eq!(one.state().revocations.len(), 1);
    assert_eq!(files(folder.path()).len(), 1);
    assert!(other.state().revocations.is_empty());
}

#[tokio::test]
async fn nobody_signed_in_is_a_sign_in_needed() {
    let deployment = Deployment::start().await;
    let machine = Machine::new(&deployment);

    let error = machine.sign_in.access_token().await.unwrap_err();
    assert!(matches!(error, Error::SignInNeeded(_)), "{error}");
    assert!(deployment.state().asked.is_empty());
    // There is no folder yet, and nothing to sign out of.
    Machine::new(&deployment)
        .sign_in
        .sign_out_in_browser()
        .await
        .unwrap();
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
    let hold = deployment.hold(TOKEN);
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
    let hold = deployment.hold(TOKEN);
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
    // Each refresh token holds once, so one that is not kept is a sign-in lost.
    deployment.state().rotates = true;
    let later = machine.another_run(&deployment);
    for path in [DOCUMENT, TOKEN, KEYS] {
        for status in [404, 429, 500, 503] {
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
        let server = json!({
            member: value,
            "authorization_endpoint": theirs("/oauth2/authorize"),
            "revocation_endpoint": theirs(REVOKE),
            "logout_endpoint": theirs(LOGOUT),
        });
        let mut changed = document.clone();
        merge(&mut changed["authorization_server"], &server);
        if member == "issuer" {
            merge(
                &mut changed["authorization_server"],
                &json!({
                    "authorization_endpoint": document["authorization_server"]["authorization_endpoint"],
                    "revocation_endpoint": document["authorization_server"]["revocation_endpoint"],
                    "logout_endpoint": document["authorization_server"]["logout_endpoint"],
                    "jwks_uri": theirs(KEYS),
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
    let mut changed = document;
    changed["client_id"] = json!("another");
    deployment.state().document = changed;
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
        let hold = deployment.hold(TOKEN);
        let later = machine.another_run(&deployment);
        let (token, ()) = tokio::join!(later.access_token(), async {
            deployment.asked(TOKEN, 2).await;
            let out = if same_run { &later } else { &machine.sign_in };
            // It waits for the renewal, when that is its own.
            let (signed_out, ()) = tokio::join!(out.sign_out_in_browser(), async {
                deployment.asked(REVOKE, 1).await;
                hold.close();
            });
            signed_out.unwrap();
        });

        let error = token.unwrap_err();
        assert!(matches!(error, Error::SignInNeeded(_)), "{error}");
        assert_eq!(files(machine.folder.path()), []);
        later.access_token().await.unwrap_err();
    }
}

#[tokio::test]
async fn a_renewal_whose_token_is_being_checked_does_not_undo_a_sign_out() {
    for same_run in [true, false] {
        let (deployment, machine) = signed_in().await;
        let hold = deployment.hold(KEYS);
        let later = machine.another_run(&deployment);
        let (token, ()) = tokio::join!(later.access_token(), async {
            deployment.asked(KEYS, 2).await;
            let out = if same_run { &later } else { &machine.sign_in };
            // What the renewal got is in the file, so there is nothing to wait for.
            let signed_out = timeout(Duration::from_secs(10), out.sign_out_in_browser()).await;
            signed_out.expect("the sign-out waits").unwrap();
            hold.close();
        });

        let error = token.unwrap_err();
        assert!(matches!(error, Error::SignInNeeded(_)), "{error}");
        assert_eq!(files(machine.folder.path()), []);
        later.access_token().await.unwrap_err();
    }
}

#[tokio::test]
async fn a_renewal_overtaken_while_its_token_is_checked_uses_what_the_other_run_kept() {
    let (deployment, machine) = signed_in().await;
    deployment.state().rotates = true;
    let hold = deployment.hold(KEYS);
    let slow = machine.another_run(&deployment);
    let quick = machine.another_run(&deployment);

    let (slow, quick) = tokio::join!(slow.access_token(), async {
        deployment.asked(KEYS, 2).await;
        deployment.state().hold = None;
        let quick = quick.access_token().await;
        hold.close();
        quick
    });

    quick.unwrap();
    slow.unwrap();
    let kept = machine.kept();
    let holding = deployment.state().refresh_tokens.clone();
    assert!(holding.iter().any(|held| kept.contains(held)), "{kept}");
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
    assert!(error.to_string().contains("a-file"), "{error}");
    machine.sign_in.access_token().await.unwrap_err();
    assert_eq!(deployment.state().refresh_tokens, [""; 0]);
}

// A broker whose issuer is outside the deployment: it serves RFC 9728's document, and a
// client does as `crates/zae-tunnel-issuer/PROTOTYPE.md` says, "What a client of ours
// does".

use stand_in::{CLIENT_DOCUMENT, METADATA, RESOURCE};

impl Machine {
    /// The helper as a client that names itself with this client ID metadata document,
    /// or has none.
    fn naming(broker: &Deployment, document: Option<&str>) -> Machine {
        let folder = tempfile::tempdir().unwrap();
        let kept = folder.path().join("sign-in");
        let sign_in = SignIn::with_client_document(&broker.url, kept, document).unwrap();
        Machine { sign_in, folder }
    }

    /// The same folder, as another run of such a client sees it.
    fn another_run_naming(&self, broker: &Deployment, document: Option<&str>) -> SignIn {
        let kept = self.folder.path().join("sign-in");
        SignIn::with_client_document(&broker.url, kept, document).unwrap()
    }
}

/// An issuer of ours, a broker that names it, and a client with a document of its own.
async fn outside() -> (Deployment, Deployment, Machine) {
    let issuer = Deployment::start_issuer().await;
    let broker = Deployment::start_under(&issuer).await;
    let machine = Machine::naming(&broker, Some(CLIENT_DOCUMENT));
    (issuer, broker, machine)
}

/// The same, with the person signed in.
async fn signed_in_outside() -> (Deployment, Deployment, Machine) {
    let (issuer, broker, machine) = outside().await;
    machine.sign_in().await.unwrap();
    (issuer, broker, machine)
}

/// Changes RFC 9728's document of a broker.
fn change_resource(broker: &Deployment, changes: &Value) {
    merge(broker.state().resource.as_mut().unwrap(), changes);
}

/// Changes the metadata of an issuer.
fn change_metadata(issuer: &Deployment, changes: &Value) {
    merge(issuer.state().metadata.as_mut().unwrap(), changes);
}

#[tokio::test]
async fn a_broker_that_names_its_issuer_signs_a_person_in_by_the_clients_own_document() {
    let (issuer, broker, machine) = outside().await;
    // No client checks the signature: the keys are never asked for.
    issuer.state().other_key = true;

    let browser = async |address: String| {
        get(&sign_in_at(&address).await).await;
        address
    };
    let (result, address) = machine.sign_in_with(browser).await;
    result.unwrap();

    assert!(address.starts_with(&format!("{}/authorize?", issuer.url)));
    let asked = parameters(&address);
    let one = |name: &str| {
        let mut given = asked.iter().filter(|(given, _)| given == name);
        let (_, value) = given.next().unwrap_or_else(|| panic!("no {name}"));
        assert!(given.next().is_none(), "{name} is given twice");
        value.clone()
    };
    // Its client id is its own document's URL. It asks for every scope the broker
    // names and no other, for the broker's address, with an S256 challenge.
    assert_eq!(one("client_id"), CLIENT_DOCUMENT);
    assert_eq!(one("scope"), "tunnels");
    assert_eq!(one("resource"), broker.url);
    assert_eq!(one("code_challenge_method"), "S256");
    // What is kept, and the one address that was asked.
    let kept: Value = serde_json::from_str(&machine.kept()).unwrap();
    let kept_should_be = json!({
        "issuer": issuer.url,
        "token_endpoint": format!("{}/token", issuer.url),
        "client_id": CLIENT_DOCUMENT,
        "refresh_token": issuer.state().refresh_tokens[0],
        "addresses": [broker.url],
    });
    assert_eq!(kept, kept_should_be);
    assert_eq!(
        machine.sign_in.addresses().unwrap(),
        vec![broker.url.clone()]
    );
    // The broker is asked for the one document, and the issuer for no keys.
    assert_eq!(broker.state().asked, [RESOURCE]);
    assert_eq!(issuer.state().asked, [METADATA, "/authorize", "/token"]);
    let token = machine.sign_in.access_token().await.unwrap();
    assert_eq!(issuer.state().access_tokens, [token.secret().to_owned()]);
}

#[tokio::test]
async fn a_later_run_renews_at_the_issuer_the_broker_names() {
    let (issuer, broker, machine) = signed_in_outside().await;
    issuer.state().rotates = true;

    let later = machine.another_run_naming(&broker, Some(CLIENT_DOCUMENT));
    let token = later.access_token().await.unwrap();

    let request = issuer.state().token_requests[1].clone();
    assert_eq!(request["grant_type"], "refresh_token");
    assert_eq!(request["client_id"], CLIENT_DOCUMENT);
    assert_eq!(request["refresh_token"], "refresh-token-2");
    assert_eq!(issuer.state().access_tokens[1], token.secret());
    // The new refresh token is the one kept.
    let kept: Value = serde_json::from_str(&machine.kept()).unwrap();
    assert_eq!(
        kept["refresh_token"],
        json!(issuer.state().refresh_tokens[0])
    );
    assert_ne!(kept["refresh_token"], "refresh-token-2");
    assert_eq!(kept["addresses"], json!([broker.url]));
    // Read again at the renewal, and never at the old path.
    assert_eq!(broker.state().asked, [RESOURCE, RESOURCE]);
}

#[tokio::test]
async fn a_renewal_sends_nothing_once_the_issuer_or_the_client_id_is_another() {
    let another = "the broker's sign-in is another one now";
    let (issuer, broker, machine) = signed_in_outside().await;
    let refused = async |sign_in: SignIn| {
        let error = sign_in.access_token().await.unwrap_err();
        assert_eq!(error, Error::SignInNeeded(another.into()));
    };

    // The client's own document is another one.
    let other = "https://clients.example/another.json";
    refused(machine.another_run_naming(&broker, Some(other))).await;
    // The operator publishes a registration since.
    change_resource(&broker, &json!({"zae_tunnel": {"client_id": "registered"}}));
    refused(machine.another_run_naming(&broker, Some(CLIENT_DOCUMENT))).await;
    // The broker names another issuer.
    let thief = Deployment::start_issuer().await;
    let theirs = json!({"authorization_servers": [thief.url], "zae_tunnel": {}});
    change_resource(&broker, &theirs);
    refused(machine.another_run_naming(&broker, Some(CLIENT_DOCUMENT))).await;

    assert_eq!(issuer.state().token_requests.len(), 1);
    assert_eq!(thief.state().asked, [METADATA]);
    // The sign-in is kept, and holds once the broker says what it said.
    change_resource(&broker, &json!({"authorization_servers": [issuer.url]}));
    let later = machine.another_run_naming(&broker, Some(CLIENT_DOCUMENT));
    later.access_token().await.unwrap();
}

#[tokio::test]
async fn signing_out_revokes_at_the_issuer_and_opens_no_browser() {
    let (issuer, broker, machine) = signed_in_outside().await;
    let token = issuer.state().refresh_tokens[0].clone();
    let open = |address: &str| panic!("{address} was opened");

    // No browser is opened, and that is no failure.
    machine.sign_in.sign_out(open).await.unwrap();

    let revocation = [("token", &*token), ("client_id", CLIENT_DOCUMENT)];
    let revocation = revocation.map(|(name, value)| (name.to_owned(), value.to_owned()));
    assert_eq!(issuer.state().revocations, [revocation.into()]);
    assert!(issuer.state().refresh_tokens.is_empty());
    assert_eq!(files(machine.folder.path()), []);
    let error = machine.sign_in.access_token().await.unwrap_err();
    assert!(matches!(error, Error::SignInNeeded(_)), "{error}");
    // To sign out when nobody is signed in is no error either.
    machine.sign_in.sign_out(open).await.unwrap();

    // An issuer that names nowhere to revoke at is signed out of on this machine.
    change_metadata(&issuer, &json!({"revocation_endpoint": null}));
    machine.sign_in().await.unwrap();
    machine.sign_in.sign_out(open).await.unwrap();
    assert_eq!(files(machine.folder.path()), []);
    assert_eq!(issuer.state().revocations.len(), 1);
    assert_eq!(broker.state().asked, [RESOURCE].repeat(5));
}

#[tokio::test]
async fn the_operators_registration_comes_before_the_clients_own_document() {
    let (issuer, broker, _) = outside().await;
    issuer.state().client_id = "registered".into();
    change_resource(&broker, &json!({"zae_tunnel": {"client_id": "registered"}}));
    // Left out, the issuer is taken to have S256.
    let leaves_out = json!({"code_challenge_methods_supported": null});
    change_metadata(&issuer, &leaves_out);

    // With a document of its own, and with none at an issuer that takes none.
    let machine = Machine::naming(&broker, Some(CLIENT_DOCUMENT));
    machine.sign_in().await.unwrap();
    change_metadata(
        &issuer,
        &json!({"client_id_metadata_document_supported": null}),
    );
    let machine = Machine::naming(&broker, None);
    machine.sign_in().await.unwrap();

    let kept: Value = serde_json::from_str(&machine.kept()).unwrap();
    assert_eq!(kept["client_id"], "registered");
    for request in &issuer.state().token_requests {
        assert_eq!(request["client_id"], "registered");
    }
}

#[tokio::test]
async fn a_document_or_an_issuer_that_does_not_fit_stops_before_a_browser_opens() {
    type Changes = fn(&Deployment, &Deployment) -> (Value, Value);
    let cases: [(&str, Changes, &str); 10] = [
        (
            "resource is another address",
            |_, _| (json!({"resource": "https://another.example"}), json!({})),
            "resource is not",
        ),
        (
            "resource is the address with a path",
            |_, broker| (json!({"resource": format!("{}/", broker.url)}), json!({})),
            "resource is not",
        ),
        (
            "two issuers",
            |issuer, _| {
                let two = json!([issuer.url, issuer.url]);
                (json!({"authorization_servers": two}), json!({}))
            },
            "authorization_servers holds 2 issuers",
        ),
        (
            "no issuer",
            |_, _| (json!({"authorization_servers": null}), json!({})),
            "authorization_servers holds 0 issuers",
        ),
        (
            "an issuer elsewhere without https",
            |_, _| {
                let elsewhere = json!(["http://issuer.example"]);
                (json!({"authorization_servers": elsewhere}), json!({}))
            },
            "not an https URL",
        ),
        (
            "metadata of another issuer",
            |_, _| (json!({}), json!({"issuer": "https://another.example"})),
            "has no metadata of its own",
        ),
        (
            "metadata with no token endpoint",
            |_, _| (json!({}), json!({"token_endpoint": null})),
            "token_endpoint",
        ),
        (
            "an endpoint elsewhere without https",
            |_, _| {
                let elsewhere = json!({"token_endpoint": "http://issuer.example/token"});
                (json!({}), elsewhere)
            },
            "token_endpoint is not an https URL",
        ),
        (
            "no S256",
            |_, _| {
                let plain = json!({"code_challenge_methods_supported": ["plain"]});
                (json!({}), plain)
            },
            "code_challenge_methods_supported has no S256",
        ),
        (
            "a client id that is not one word",
            |_, _| (json!({"zae_tunnel": {"client_id": "a b"}}), json!({})),
            "zae_tunnel.client_id is not one word",
        ),
    ];
    for (case, changes, why) in cases {
        let (issuer, broker, machine) = outside().await;
        let (resource, metadata) = changes(&issuer, &broker);
        change_resource(&broker, &resource);
        change_metadata(&issuer, &metadata);

        let error = machine.no_sign_in().await;

        let Error::BrokerUnreachable(reason) = &error else {
            panic!("{case}: {error}");
        };
        assert!(reason.contains(why), "{case}: {reason}");
        // Nothing of the document is used: the old path is not read in its place.
        assert_eq!(broker.state().asked, [RESOURCE], "{case}");
        assert_eq!(files(machine.folder.path()), [], "{case}");
    }
}

#[tokio::test]
async fn no_client_id_stops_before_a_browser_opens_and_names_both_remedies() {
    // The issuer takes no client ID metadata document, and the client has none.
    for (takes, document) in [(false, Some(CLIENT_DOCUMENT)), (true, None), (false, None)] {
        let (issuer, broker, _) = outside().await;
        let takes = json!({"client_id_metadata_document_supported": takes});
        change_metadata(&issuer, &takes);
        let machine = Machine::naming(&broker, document);

        let error = machine.no_sign_in().await;

        let Error::BrokerUnreachable(reason) = &error else {
            panic!("{error}");
        };
        // The operator registers a client id and publishes it, or the issuer takes
        // client ID metadata documents.
        assert!(reason.contains("zae_tunnel.client_id"), "{reason}");
        let supported = "client_id_metadata_document_supported";
        assert!(reason.contains(supported), "{reason}");
        assert_eq!(issuer.state().asked, [METADATA]);
        // It never registers itself.
        assert!(issuer.state().token_requests.is_empty());
    }
}

#[tokio::test]
async fn a_token_that_is_not_for_the_broker_alone_from_its_issuer_is_a_sign_in_needed() {
    let (issuer, broker, machine) = outside().await;
    let both = json!([broker.url, "https://another.example"]);
    let not_taken = [
        (
            json!({"aud": "https://another.example"}),
            "names another audience",
        ),
        (json!({"aud": both}), "names another audience"),
        (json!({"aud": null}), "names no audience"),
        (
            json!({"iss": "https://another.example"}),
            "is another issuer's",
        ),
        (json!({"iss": null}), "has no issuer"),
    ];
    for (claims, why) in not_taken {
        issuer.state().claims = claims;

        let error = machine.sign_in().await.unwrap_err();

        let Error::SignInNeeded(reason) = &error else {
            panic!("{error}");
        };
        assert!(reason.contains(why), "{reason}");
        // Nothing is kept, and what was given holds no more.
        assert_eq!(files(machine.folder.path()), []);
        assert!(issuer.state().refresh_tokens.is_empty());
    }

    // A list of the one audience is that audience. No client id, `token_use`, scope
    // or name is asked of the token.
    issuer.state().claims = json!({"aud": [broker.url], "scope": null});
    machine.sign_in().await.unwrap();

    // A renewed token is read in the same way.
    issuer.state().claims = json!({"aud": "https://another.example"});
    let later = machine.another_run_naming(&broker, Some(CLIENT_DOCUMENT));
    let error = later.access_token().await.unwrap_err();
    let Error::SignInNeeded(reason) = &error else {
        panic!("{error}");
    };
    assert!(reason.contains("names another audience"), "{reason}");
}

#[tokio::test]
async fn the_issuers_refusal_of_a_person_is_read_at_the_terminal() {
    let (issuer, _broker, machine) = outside().await;
    let why = "You are not a member of the team that this broker admits.";
    issuer.state().denies = Some(why);

    let result = machine.sign_in().await;

    let expected = format!("access_denied: {why}");
    assert_eq!(result, Err(Error::SignInNeeded(expected)));
    assert!(issuer.state().token_requests.is_empty());
    assert_eq!(files(machine.folder.path()), []);
}

#[tokio::test]
async fn an_issuer_with_a_path_is_asked_for_its_metadata_in_mcps_order() {
    const FIRST: &str = "/.well-known/oauth-authorization-server/tenant";
    const SECOND: &str = "/.well-known/openid-configuration/tenant";
    const THIRD: &str = "/tenant/.well-known/openid-configuration";
    for (serves, asked) in [
        (FIRST, &[FIRST][..]),
        (SECOND, &[FIRST, SECOND]),
        (THIRD, &[FIRST, SECOND, THIRD]),
    ] {
        let (issuer, broker, machine) = outside().await;
        let named = format!("{}/tenant", issuer.url);
        change_resource(&broker, &json!({"authorization_servers": [named]}));
        let mut metadata = issuer.state().metadata.clone().unwrap();
        metadata["issuer"] = json!(named);
        let metadata = (200, "application/json", metadata.to_string());
        issuer.state().answers.insert(serves, metadata);
        // A place that answers as another issuer is passed over.
        let other = issuer.state().metadata.clone().unwrap().to_string();
        if serves != FIRST {
            let other = (200, "application/json", other);
            issuer.state().answers.insert(FIRST, other);
        }
        issuer.state().claims = json!({"iss": named});

        machine.sign_in().await.unwrap();

        let kept: Value = serde_json::from_str(&machine.kept()).unwrap();
        assert_eq!(kept["issuer"], json!(named));
        assert_eq!(&issuer.state().asked[..asked.len()], asked);
        assert_eq!(issuer.state().asked[asked.len()], "/authorize");
    }
}

#[tokio::test]
async fn an_answer_that_is_not_the_document_means_a_broker_of_the_first_releases() {
    let not_it = [
        (404, "application/json", r#"{"message":"Not Found"}"#),
        (200, "application/json", "{}"),
        (200, "application/json", r#"["resource"]"#),
        (200, "text/html", "<html>resource</html>"),
        (302, "", "https://another.example/"),
        (500, "application/json", r#"{"resource":"x"}"#),
    ];
    for (status, kind, text) in not_it {
        let deployment = Deployment::start().await;
        let answer = (status, kind, text.to_owned());
        deployment.state().answers.insert(RESOURCE, answer);
        let machine = Machine::new(&deployment);

        machine.sign_in().await.unwrap();

        // As release 0.1.x does: its document, the user pool's keys and its client.
        let asked = deployment.state().asked.clone();
        assert_eq!(asked[..2], [RESOURCE, DOCUMENT], "{status} {text}");
        assert!(asked.contains(&KEYS.to_owned()), "{status} {text}");
        let request = deployment.state().token_requests[0].clone();
        assert_eq!(request["client_id"], stand_in::CLIENT_ID);
        machine.sign_in.sign_out_in_browser().await.unwrap();
    }
}

#[tokio::test]
async fn a_broker_that_gives_no_answer_is_asked_once() {
    let (_issuer, broker, machine) = outside().await;
    broker.stop();

    let error = machine.no_sign_in().await;

    assert!(matches!(error, Error::BrokerUnreachable(_)), "{error}");
}
