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
    /// The client's own client ID metadata document, where it names one.
    document: Option<&'static str>,
}

impl Machine {
    fn new(deployment: &Deployment) -> Machine {
        let folder = tempfile::tempdir().unwrap();
        let sign_in = SignIn::new(&deployment.url, folder.path().join("sign-in")).unwrap();
        Machine {
            sign_in,
            folder,
            document: None,
        }
    }

    /// A client that names its own client document, as the command line does.
    fn outside(deployment: &Deployment) -> Machine {
        let folder = tempfile::tempdir().unwrap();
        let sign_in = SignIn::with_client_document(
            &deployment.url,
            folder.path().join("sign-in"),
            stand_in::CLIENT_DOCUMENT,
        );
        Machine {
            sign_in: sign_in.unwrap(),
            folder,
            document: Some(stand_in::CLIENT_DOCUMENT),
        }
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
        let folder = self.folder.path().join("sign-in");
        match self.document {
            Some(document) => SignIn::with_client_document(&deployment.url, folder, document),
            None => SignIn::new(&deployment.url, folder),
        }
        .unwrap()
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

/// A broker of this release, at an issuer outside the deployment: the person gives the
/// broker's address and nothing else, and the client finds the issuer from RFC 9728's
/// document and names itself by its own client document (spec #360, decisions 46 to 49).
#[tokio::test]
async fn a_person_signs_in_renews_and_signs_out_from_the_brokers_host_alone_at_an_outside_issuer() {
    let deployment = Deployment::outside().await;
    let machine = Machine::outside(&deployment);
    let url = deployment.url.clone();

    let browser = async |address: String| {
        get(&sign_in_at(&address).await).await;
        address
    };
    let (result, address) = machine.sign_in_with(browser).await;
    result.unwrap();

    // Every scope the broker lists, for the broker's address, with an S256 challenge, as
    // the client's own document.
    let asked: std::collections::HashMap<_, _> = parameters(&address).into_iter().collect();
    assert_eq!(asked["client_id"], stand_in::CLIENT_DOCUMENT);
    assert_eq!(asked["scope"], "tunnels profile");
    assert_eq!(asked["resource"], url);
    assert_eq!(asked["code_challenge_method"], "S256");
    assert_eq!(asked["response_type"], "code");
    // Renewed by another run, with nothing asked of the person.
    let later = machine.another_run(&deployment);
    let token = later.access_token().await.unwrap();
    assert!(
        deployment
            .state()
            .access_tokens
            .contains(&token.secret().to_owned())
    );
    let requests = deployment.state().token_requests.clone();
    let grants: Vec<_> = requests
        .iter()
        .map(|it| it["grant_type"].as_str())
        .collect();
    assert_eq!(grants, ["authorization_code", "refresh_token"]);
    for request in &requests {
        assert_eq!(request["resource"], url, "{request:?}");
        assert_eq!(
            request["client_id"],
            stand_in::CLIENT_DOCUMENT,
            "{request:?}"
        );
    }
    // Signed out, with the refresh token revoked and no browser opened: the broker lists
    // nowhere for one to come back to.
    later
        .sign_out(|address| panic!("{address} was opened"))
        .await
        .unwrap();
    assert_eq!(deployment.state().revocations.len(), 1);
    assert_eq!(deployment.state().refresh_tokens, [""; 0]);
    assert_eq!(files(machine.folder.path()), []);
    // A broker that serves RFC 9728's document is never read at the old path.
    assert!(!deployment.state().asked.iter().any(|it| it == DOCUMENT));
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
            document: None,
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
        // And in the token request (spec #360, decision 49, point 5).
        for request in &deployment.state().token_requests {
            assert_eq!(request["resource"], deployment.url, "{request:?}");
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

/// The issuer of a 0.1.x broker is the one its document names, as RFC 8414 wants one.
#[tokio::test]
async fn an_issuer_that_is_no_url_of_an_issuer_is_a_broker_unreachable() {
    for value in [
        Value::Null,
        json!(""),
        json!("not a URL"),
        json!("http://pool.example"),
        json!("https://pool.example?a=query"),
        json!("https://pool.example#a-fragment"),
        json!("https://someone@pool.example"),
    ] {
        let deployment = Deployment::start().await;
        let machine = Machine::new(&deployment);
        let change = json!({ "issuer": value });
        merge(
            &mut deployment.state().document["authorization_server"],
            &change,
        );

        let error = machine.no_sign_in().await;
        assert!(
            matches!(error, Error::BrokerUnreachable(_)),
            "{change} {error}"
        );
        // Refused by what the document says, before any issuer is asked.
        let named = "zae-tunnel: authorization_server";
        assert!(error.to_string().contains(named), "{change} {error}");
        assert_eq!(deployment.state().asked, [RESOURCE, DOCUMENT]);
    }
}

/// The issuer's own metadata says where to sign in, and is refused where it says what
/// cannot be used safely, before a browser opens (spec #360, decisions 49 and 50).
#[tokio::test]
async fn an_issuer_whose_metadata_we_cannot_use_safely_is_a_broker_unreachable() {
    for (member, value, named) in [
        // Without them it is no metadata the SDK reads.
        ("authorization_endpoint", Value::Null, "no metadata"),
        ("token_endpoint", Value::Null, "no metadata"),
        ("issuer", Value::Null, "no metadata"),
        ("issuer", json!("SERVER/us-east-1_Another"), "issuer"),
        ("issuer", json!("SERVER/us-east-1_Pool/"), "issuer"),
        (
            "authorization_endpoint",
            json!("/oauth2/authorize"),
            "authorization_endpoint",
        ),
        (
            "authorization_endpoint",
            json!("http://sign-in.example/oauth2/authorize"),
            "authorization_endpoint",
        ),
        (
            "authorization_endpoint",
            json!("file:///etc/passwd"),
            "authorization_endpoint",
        ),
        (
            "authorization_endpoint",
            json!("javascript:alert(1)"),
            "authorization_endpoint",
        ),
        // One that says itself what the sign-in is to ask for.
        (
            "authorization_endpoint",
            json!("SERVER/oauth2/authorize?resource=https%3A%2F%2Fanother.example"),
            "authorization_endpoint",
        ),
        (
            "authorization_endpoint",
            json!("SERVER/oauth2/authorize#a-fragment"),
            "authorization_endpoint",
        ),
        (
            "token_endpoint",
            json!("http://sign-in.example/oauth2/token"),
            "token_endpoint",
        ),
        (
            "revocation_endpoint",
            json!("/oauth2/revoke"),
            "revocation_endpoint",
        ),
        (
            "revocation_endpoint",
            json!("http://sign-in.example/oauth2/revoke"),
            "revocation_endpoint",
        ),
        (
            "end_session_endpoint",
            json!("/logout"),
            "end_session_endpoint",
        ),
        (
            "end_session_endpoint",
            json!("http://sign-in.example/logout"),
            "end_session_endpoint",
        ),
        (
            "end_session_endpoint",
            json!("SERVER/logout?logout_uri=https%3A%2F%2Fanother.example"),
            "end_session_endpoint",
        ),
        (
            "end_session_endpoint",
            json!("SERVER/logout#a-fragment"),
            "end_session_endpoint",
        ),
        (
            "response_types_supported",
            json!(["token"]),
            "response_types_supported",
        ),
        ("code_challenge_methods_supported", json!(["plain"]), "S256"),
    ] {
        let deployment = Deployment::start().await;
        let machine = Machine::new(&deployment);
        let value = value.to_string().replace("SERVER", &deployment.url);
        let value: Value = serde_json::from_str(&value).unwrap();
        let change = json!({ member: value });
        merge(&mut deployment.state().metadata, &change);

        let error = machine.no_sign_in().await;
        assert!(
            matches!(error, Error::BrokerUnreachable(_)),
            "{change} {error}"
        );
        assert!(error.to_string().contains(named), "{change} {error}");
        assert!(deployment.state().token_requests.is_empty());
    }
}

const DOCUMENT: &str = "/.well-known/zae-tunnel";
const TOKEN: &str = "/oauth2/token";
const REVOKE: &str = "/oauth2/revoke";
const LOGOUT: &str = "/logout";
/// Where the user pool's metadata is looked for, in MCP's order: the SDK asks RFC 8414's
/// place, then OpenID Connect's two, and Cognito serves the last.
const LOOKED_FOR: [&str; 3] = [
    "/.well-known/oauth-authorization-server/us-east-1_Pool",
    "/.well-known/openid-configuration/us-east-1_Pool",
    METADATA,
];
const METADATA: &str = "/us-east-1_Pool/.well-known/openid-configuration";

#[tokio::test]
async fn a_server_that_answers_rubbish_is_a_broker_unreachable() {
    let huge = format!("{:?}", "x".repeat(3 << 20));
    for path in [DOCUMENT, TOKEN, METADATA] {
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
                TOKEN => machine.sign_in().await.unwrap_err(),
                _ => machine.no_sign_in().await,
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
/// of the reason: only its audience and its issuer are read (spec #360, decision 49,
/// point 7), and the answer's token type.
const NOT_TAKEN: [(&str, Change); 12] = [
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
    ("issuer", |state| {
        state.claims = json!({"iss": "https://another.example"})
    }),
    ("issuer", |state| state.claims = json!({"iss": null})),
    ("issuer", |state| {
        state.claims = json!({"iss": format!("{}/", state.issuer)})
    }),
    ("Bearer", |state| {
        state.token_answer = json!({"token_type": "mac"})
    }),
];

/// What a client of this release no longer reads of an access token, which the broker's
/// side checks on every call (spec #360, decisions 5 and 49, point 7): its signature,
/// client, use, scope and life. Each was a refusal of release 0.1.x.
const NOT_READ: [Change; 10] = [
    |state| state.claims = json!({"scope": null}),
    |state| state.claims = json!({"scope": "openid"}),
    |state| state.token_answer = json!({"scope": "openid"}),
    |state| state.claims = json!({"client_id": "another"}),
    |state| state.claims = json!({"client_id": null}),
    |state| state.claims = json!({"token_use": "id"}),
    |state| state.claims = json!({"exp": 1_000_000_000}),
    |state| state.claims = json!({"exp": null}),
    |state| state.other_key = true,
    // A token that is not a JWT the client can read is one for no broker it knows.
    |state| state.claims = json!({"sub": null}),
];

/// Inverted from release 0.1.x, which refused each of these at the sign-in and at a
/// renewal.
#[tokio::test]
async fn a_token_is_taken_whatever_its_signature_client_use_scope_or_life() {
    for change in NOT_READ {
        let deployment = Deployment::start().await;
        let machine = Machine::new(&deployment);
        change(&mut deployment.state());
        machine.sign_in().await.unwrap();
        machine
            .another_run(&deployment)
            .access_token()
            .await
            .unwrap();
    }
    for change in NOT_READ {
        let deployment = Deployment::outside().await;
        let machine = Machine::outside(&deployment);
        change(&mut deployment.state());
        machine.sign_in().await.unwrap();
        machine
            .another_run(&deployment)
            .access_token()
            .await
            .unwrap();
    }
}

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

/// A sign-in that comes with no refresh token is refused at the sign-in, and says what the
/// issuer's operator can do: a machine keeps no access token (spec #360, decision 9).
#[tokio::test]
async fn a_sign_in_with_no_refresh_token_is_refused_with_a_word_for_the_operator() {
    let deployment = Deployment::outside().await;
    let machine = Machine::outside(&deployment);
    deployment.state().gives_refresh_token = false;

    let error = machine.sign_in().await.unwrap_err();

    let issuer = deployment.state().issuer.clone();
    let said = format!(
        "sign-in needed: {issuer} gave no refresh token, and a sign-in is kept only with one: \
         its operator can give the client {} the refresh_token grant",
        stand_in::CLIENT_DOCUMENT
    );
    assert_eq!(error.to_string(), said);
    assert!(files(machine.folder.path()).is_empty());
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
    let read = [&[RESOURCE, DOCUMENT][..], &LOOKED_FOR].concat();
    assert_eq!(
        deployment.state().asked[asked..],
        [&read[..], &[TOKEN]].concat()
    );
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

/// RFC 9728's path, where a broker of this release serves its document at each address.
const RESOURCE: &str = "/.well-known/oauth-protected-resource";

/// A broker's document at the standard path, asked at `address`, which lists `listed` as
/// the broker's addresses, as the broker writes it (`crates/zae-tunnel-broker/src/lib.rs`).
fn standard(address: &str, listed: &[&str]) -> (u16, &'static str, String) {
    let document = json!({
        "resource": address,
        "authorization_servers": ["https://issuer.example"],
        "scopes_supported": ["tunnels"],
        "zae_tunnel": {"addresses": listed},
    });
    (200, "application/json", document.to_string())
}

/// A person's client confirms a broker's addresses by the function a device's agent uses,
/// at the standard path first, at sign-in and before each renewal (spec #360, decision 57).
#[tokio::test]
async fn an_address_is_confirmed_at_the_standard_path_at_sign_in_and_at_each_renewal() {
    let deployment = Deployment::start().await;
    let url = &*deployment.url;
    // Another address of the broker, at an issuer outside the deployment: its document at
    // the standard path lists the broker back, and it serves nothing at the old path.
    let custom = Deployment::start().await;
    let listed = standard(&custom.url, &[&custom.url, url]);
    custom.state().answers.insert(RESOURCE, listed);
    let none = (404, "application/json", "{}".to_owned());
    custom.state().answers.insert(DOCUMENT, none);
    // One whose standard path answers with no document is read at the old path, which
    // lists the broker back.
    let older = Deployment::start().await;
    older.state().addresses.push(url.into());
    let no_document = (200, "application/json", "{\"addresses\": []}".to_owned());
    older.state().answers.insert(RESOURCE, no_document);
    // Another broker's, whose document at the standard path lists itself alone, though
    // its old path lists this broker.
    let another = Deployment::start().await;
    another.state().addresses.push(url.into());
    let listed = standard(&another.url, &[&another.url]);
    another.state().answers.insert(RESOURCE, listed);
    for it in [&custom, &older, &another] {
        deployment.state().addresses.push(it.url.clone());
    }
    let machine = Machine::new(&deployment);

    machine.sign_in().await.unwrap();

    let later = machine.another_run(&deployment);
    assert_eq!(later.addresses().unwrap(), [url, &*custom.url, &*older.url]);
    assert_eq!(custom.state().asked, [RESOURCE]);
    assert_eq!(older.state().asked, [RESOURCE, DOCUMENT]);
    assert_eq!(another.state().asked, [RESOURCE]);
    // Checked again before a renewal, and kept with the sign-in.
    let listed = standard(&custom.url, &[&custom.url]);
    custom.state().answers.insert(RESOURCE, listed);
    later.access_token().await.unwrap();
    assert_eq!(later.addresses().unwrap(), [url, &*older.url]);
    assert_eq!(
        machine.another_run(&deployment).addresses().unwrap(),
        [url, &*older.url]
    );
    assert_eq!(custom.state().asked, [RESOURCE, RESOURCE]);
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
        document: None,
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

/// Two brokers on one issuer are two sign-ins: each keeps a refresh token of its own,
/// which is sent for its own broker's address alone, and signing out of one leaves the
/// other (spec #360, decision 51).
#[tokio::test]
async fn two_brokers_on_one_issuer_are_two_sign_ins_and_a_refresh_token_is_sent_for_its_own_alone()
{
    let (one, other) = (Deployment::outside().await, Deployment::outside().await);
    let issuer = one.state().issuer.clone();
    {
        // The issuer is the first's, which takes the other broker's address as a resource.
        let mut state = one.state();
        state.standard.as_mut().unwrap()["zae_tunnel"]["addresses"] = json!([one.url]);
        state.addresses.push(other.url.clone());
    }
    other.state().standard.as_mut().unwrap()["authorization_servers"] = json!([issuer]);
    one.state().rotates = true;
    let folder = tempfile::tempdir().unwrap();
    let sign_in = |deployment: &Deployment| {
        let document = stand_in::CLIENT_DOCUMENT;
        SignIn::with_client_document(&deployment.url, folder.path(), document).unwrap()
    };
    for deployment in [&one, &other] {
        let machine = Machine {
            sign_in: sign_in(deployment),
            folder: tempfile::tempdir().unwrap(),
            document: Some(stand_in::CLIENT_DOCUMENT),
        };
        machine.sign_in().await.unwrap();
    }
    assert_eq!(files(folder.path()).len(), 2);
    assert!(other.state().token_requests.is_empty());

    for _ in 0..2 {
        // Each broker's refresh token, as its file holds it before the renewals.
        let held: Vec<_> = [&one, &other]
            .map(|deployment| {
                let kept = files(folder.path()).into_iter().find(|(file, _)| {
                    let name = deployment.url.replace("://", "_").replace(':', "-");
                    file.ends_with(format!("{name}.json"))
                });
                let kept: Value = serde_json::from_str(&kept.unwrap().1).unwrap();
                (kept["refresh_token"].clone(), json!(deployment.url))
            })
            .into();
        let asked = one.state().token_requests.len();
        for deployment in [&one, &other] {
            let token = sign_in(deployment).access_token().await.unwrap();
            let claims = token.secret().split('.').nth(1).unwrap();
            let claims = base64_url(claims);
            assert_eq!(claims["aud"], json!(deployment.url));
        }
        let renewals = one.state().token_requests[asked..].to_vec();
        assert_eq!(renewals.len(), 2);
        for renewal in renewals {
            let sent = (json!(renewal["refresh_token"]), json!(renewal["resource"]));
            assert!(held.contains(&sent), "{sent:?} of {held:?}");
        }
    }

    sign_in(&one).sign_out(|_| {}).await.unwrap();
    sign_in(&one).access_token().await.unwrap_err();
    sign_in(&other).access_token().await.unwrap();
}

/// The claims of a JWT's middle part.
fn base64_url(claims: &str) -> Value {
    use base64::{Engine, prelude::BASE64_URL_SAFE_NO_PAD};
    serde_json::from_slice(&BASE64_URL_SAFE_NO_PAD.decode(claims).unwrap()).unwrap()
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
    // Once to revoke it. Each sign-out reads the document and the issuer's metadata once,
    // and sends the browser to the sign-out page.
    let asked = &deployment.state().asked[asked..];
    let read = [&[RESOURCE, DOCUMENT][..], &LOOKED_FOR].concat();
    let nobody = [&read[..], &[LOGOUT]].concat().repeat(2);
    assert_eq!(asked, [&read[..], &[REVOKE, LOGOUT], &nobody].concat());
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
    // One request to the issuer's end_session_endpoint, with the address to come back to
    // as both OpenID's parameter and Cognito's (spec #360, decision 10).
    let logouts = deployment.state().logouts.clone();
    assert_eq!(logouts.len(), 1);
    let mut logout = logouts[0].clone();
    assert!(logout.remove("state").unwrap().len() >= 16);
    let expected = [
        ("client_id", stand_in::CLIENT_ID),
        ("logout_uri", &*back),
        ("post_logout_redirect_uri", &*back),
    ];
    let expected = expected.map(|(name, value)| (name.to_owned(), value.to_owned()));
    assert_eq!(logout, expected.into());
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
    let changes: [(&str, Change); 2] = [
        ("no port to come back to is free", |deployment| {
            take_ports(&signed_out_addresses(deployment))
        }),
        // An issuer whose metadata has no sign-out page, where the broker lists addresses
        // to come back to from one.
        ("names no end_session_endpoint", |deployment| {
            let mut state = deployment.state();
            merge(&mut state.metadata, &json!({"end_session_endpoint": null}));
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
            let metadata = &mut deployment.state().metadata;
            merge(metadata, &json!({"revocation_endpoint": null}));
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
    fn metadata(deployment: &Deployment, change: &Value) {
        merge(&mut deployment.state().metadata, change);
    }
    let changes: [(&str, Change); 13] = [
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
        ("revocation_endpoint", |deployment, _| {
            metadata(deployment, &json!({"revocation_endpoint": REVOKE}));
        }),
        // Everything moved: it is not where the refresh token came from.
        ("another one now", |deployment, thief| {
            let theirs = thief.state().document["authorization_server"].clone();
            merge(
                &mut deployment.state().document["authorization_server"],
                &theirs,
            );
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
        // Another issuer's metadata may be read, and nothing is sent there.
        let sent = {
            let thief = thief.state();
            thief.revocations.len() + thief.token_requests.len()
        };
        assert_eq!(sent, 0, "{named}");
        let error = later.access_token().await.unwrap_err();
        assert!(matches!(error, Error::SignInNeeded(_)), "{named} {error}");
    }
}

#[tokio::test]
async fn a_broker_that_names_nothing_of_signing_out_can_be_signed_in_to() {
    let deployment = Deployment::start().await;
    let machine = Machine::new(&deployment);
    merge(
        &mut deployment.state().metadata,
        &json!({"revocation_endpoint": null, "end_session_endpoint": null}),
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
        for answer in [(503, ""), (200, "unreadable")] {
            let (deployment, machine) = signed_in().await;
            let (file, text) = files(machine.folder.path()).pop().unwrap();
            let token = deployment.state().refresh_tokens[0].clone();
            let mut taken = file.clone().into_os_string();
            taken.push(".out-0123456789abcdef");
            std::fs::rename(&file, &taken).unwrap();
            match answer {
                (503, _) => {
                    let refused = (503, "application/json", String::new());
                    deployment.state().answers.insert(REVOKE, refused);
                }
                // It cannot be read, for now.
                _ => std::fs::write(&taken, "unreadable").unwrap(),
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
            document: None,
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
    // Where the answer has no `expires_in`, the token's `exp` is its life.
    for (expires_in, exp) in [
        (Value::Null, Value::Null),
        (Value::Null, json!(u64::MAX)),
        (Value::Null, json!("1797069145")),
        (json!(u64::MAX), Value::Null),
    ] {
        let (deployment, machine) = signed_in().await;
        deployment.state().token_answer = json!({ "expires_in": expires_in });
        deployment.state().claims = json!({ "exp": exp });
        let later = machine.another_run(&deployment);
        for renewals in 1..=2 {
            later.access_token().await.unwrap();
            let requests = deployment.state().token_requests.len();
            assert_eq!(requests, 1 + renewals, "{expires_in} {exp}");
        }
    }
}

/// An access token lives as the answer's `expires_in` says, and as the token's own `exp`
/// says where the answer has none (spec #360, decision 51).
#[tokio::test]
async fn an_access_token_lives_as_the_answer_says_and_else_as_its_exp_says() {
    let in_a_while = |seconds| {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
        json!({ "exp": now.unwrap().as_secs() + seconds })
    };
    // The client renews a token 60 seconds before it expires (`EARLY` in
    // `src/sign_in/mod.rs`, private to the crate): a life of 30 seconds is renewed at the
    // next call, and one of 3600 is held.
    for (answer, claims, renewals) in [
        (json!({"expires_in": 30}), in_a_while(3600), 2),
        (json!({"expires_in": 3600}), in_a_while(30), 1),
        (json!({"expires_in": null}), in_a_while(3600), 1),
        (json!({"expires_in": null}), in_a_while(30), 2),
    ] {
        let (deployment, machine) = signed_in().await;
        deployment.state().token_answer = answer.clone();
        deployment.state().claims = claims.clone();
        let later = machine.another_run(&deployment);

        for _ in 0..2 {
            later.access_token().await.unwrap();
        }

        let requests = deployment.state().token_requests.len();
        assert_eq!(requests, 1 + renewals, "{answer} {claims}");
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
        // The standard path, which a 0.1.x broker does not serve, and the old one.
        assert_eq!(deployment.state().asked.len(), asked + 2 * tries);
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

/// Writes a member that this client does not know into the one file, as a later release's
/// client would, and returns the file as it is then.
fn with_a_later_member(machine: &Machine) -> Value {
    let (file, text) = files(machine.folder.path()).pop().unwrap();
    let mut kept: Value = serde_json::from_str(&text).unwrap();
    kept["a_member_of_a_later_release"] = json!({"made_by": ["a later client"]});
    std::fs::write(file, kept.to_string()).unwrap();
    kept
}

/// A renewal that rewrites the file carries over the members this client does not know,
/// which only a later release adds; a new sign-in replaces the whole file (spec #360,
/// decision 51).
#[tokio::test]
async fn a_renewal_carries_over_what_it_does_not_know_and_a_new_sign_in_does_not() {
    let (deployment, machine) = signed_in().await;
    deployment.state().rotates = true;
    let before = with_a_later_member(&machine);

    machine
        .another_run(&deployment)
        .access_token()
        .await
        .unwrap();

    let renewed: Value = serde_json::from_str(&machine.kept()).unwrap();
    assert_ne!(renewed["refresh_token"], before["refresh_token"]);
    let later = json!({"made_by": ["a later client"]});
    assert_eq!(renewed["a_member_of_a_later_release"], later, "{renewed}");

    machine.sign_in().await.unwrap();
    let signed_in: Value = serde_json::from_str(&machine.kept()).unwrap();
    assert_ne!(signed_in["refresh_token"], renewed["refresh_token"]);
    assert_eq!(signed_in.get("a_member_of_a_later_release"), None);
}

/// The file holds the token endpoint, which a reader of release 0.1.x requires, and no
/// client of this release reads it: a renewal goes to the endpoint the issuer's metadata
/// names, and writes that one (spec #360, decision 51).
#[tokio::test]
async fn the_token_endpoint_is_kept_for_a_0_1_reader_and_read_by_no_client_of_this_release() {
    for outside in [false, true] {
        let deployment = match outside {
            false => Deployment::start().await,
            true => Deployment::outside().await,
        };
        let machine = match outside {
            false => Machine::new(&deployment),
            true => Machine::outside(&deployment),
        };
        machine.sign_in().await.unwrap();
        deployment.state().rotates = true;
        let endpoint = deployment.state().metadata["token_endpoint"].clone();
        let kept: Value = serde_json::from_str(&machine.kept()).unwrap();
        assert_eq!(kept["token_endpoint"], endpoint, "{kept}");

        for written in [Value::Null, json!("https://another.example/oauth2/token")] {
            let (file, text) = files(machine.folder.path()).pop().unwrap();
            let mut kept: Value = serde_json::from_str(&text).unwrap();
            merge(&mut kept, &json!({ "token_endpoint": written }));
            std::fs::write(file, kept.to_string()).unwrap();
            let renewals = deployment.state().token_requests.len();

            let renewed = machine.another_run(&deployment).access_token().await;

            renewed.unwrap_or_else(|error| panic!("{outside} {written}: {error}"));
            assert_eq!(deployment.state().token_requests.len(), renewals + 1);
            let kept: Value = serde_json::from_str(&machine.kept()).unwrap();
            assert_eq!(kept["token_endpoint"], endpoint, "{kept}");
        }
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
    for path in [DOCUMENT, TOKEN, METADATA] {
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
    // The endpoints that a 0.1.x broker's document names are not read: they are the
    // issuer's own to say (spec #360, decision 50).
    let mut changed = document.clone();
    merge(
        &mut changed["authorization_server"],
        &json!({
            "authorization_endpoint": theirs("/oauth2/authorize"),
            "token_endpoint": theirs(TOKEN),
            "revocation_endpoint": theirs(REVOKE),
            "logout_endpoint": theirs(LOGOUT),
        }),
    );
    deployment.state().document = changed;
    machine
        .another_run(&deployment)
        .access_token()
        .await
        .unwrap();
    // Another issuer, or another client, is another sign-in.
    for change in [
        json!({"authorization_server": {"issuer": theirs("/us-east-1_Pool")}}),
        json!({"client_id": "another"}),
    ] {
        let mut changed = document.clone();
        merge(&mut changed, &change);
        deployment.state().document = changed;
        let error = machine
            .another_run(&deployment)
            .access_token()
            .await
            .unwrap_err();
        assert!(matches!(error, Error::SignInNeeded(_)), "{change} {error}");
        assert!(error.to_string().contains("another one now"), "{error}");
    }

    let thief = thief.state();
    assert!(thief.token_requests.is_empty() && thief.revocations.is_empty());
    assert_eq!(deployment.state().token_requests.len(), 2);
}

#[tokio::test]
async fn a_redirect_takes_no_token_and_no_code_elsewhere() {
    let thief = Deployment::start().await;
    for path in [TOKEN, METADATA, DOCUMENT] {
        let (deployment, machine) = signed_in().await;
        let answer = (307, "text/plain", format!("{}{path}", thief.url));
        deployment.state().answers.insert(path, answer);

        let error = match path {
            TOKEN => machine.sign_in().await.unwrap_err(),
            _ => machine.no_sign_in().await,
        };
        assert!(matches!(error, Error::BrokerUnreachable(_)), "{error}");
        let later = machine.another_run(&deployment);
        later.access_token().await.unwrap_err();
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
        document: None,
    };

    let error = machine.sign_in().await.unwrap_err();
    assert!(matches!(error, Error::SignInNeeded(_)), "{error}");
    assert!(error.to_string().contains("a-file"), "{error}");
    machine.sign_in.access_token().await.unwrap_err();
    assert_eq!(deployment.state().refresh_tokens, [""; 0]);
}

/// A broker of this release whose document cannot be taken: `resource` is not the address
/// it was asked at, it names other than one issuer, or one that is no `https` URL of an
/// issuer. Nothing is read at the old path, and nothing is asked of any issuer (spec #360,
/// decision 49, points 1 and 2).
#[tokio::test]
async fn a_document_of_this_release_that_names_other_than_one_issuer_for_its_address_is_refused() {
    for (change, named) in [
        (json!({"authorization_servers": []}), "names 0 issuers"),
        (json!({"authorization_servers": null}), "names 0 issuers"),
        (
            json!({"authorization_servers": ["SERVER/issuer", "SERVER/another"]}),
            "names 2 issuers",
        ),
        (
            json!({"authorization_servers": ["http://192.0.2.1/issuer"]}),
            "https URL",
        ),
        (
            json!({"authorization_servers": ["SERVER/issuer?a=query"]}),
            "https URL",
        ),
        (json!({"authorization_servers": ["not a URL"]}), "https URL"),
        (
            json!({"resource": "https://another.example"}),
            "resource is not",
        ),
        (json!({"resource": "SERVER/"}), "resource is not"),
        (json!({"resource": "SERVER/a-path"}), "resource is not"),
        (
            json!({"scopes_supported": ["two words"]}),
            "scopes_supported",
        ),
        (json!({"zae_tunnel": {"client_id": ""}}), "client_id"),
        (
            json!({"zae_tunnel": {"addresses": ["http://broker.example"]}}),
            "addresses",
        ),
        (
            json!({"zae_tunnel": {"post_logout_redirect_uris": ["http://192.0.2.1:21894/out"]}}),
            "post_logout_redirect_uris",
        ),
    ] {
        let deployment = Deployment::outside().await;
        let machine = Machine::outside(&deployment);
        let change = change.to_string().replace("SERVER", &deployment.url);
        let change: Value = serde_json::from_str(&change).unwrap();
        merge(deployment.state().standard.as_mut().unwrap(), &change);

        let error = machine.no_sign_in().await;
        assert!(
            matches!(error, Error::BrokerUnreachable(_)),
            "{change} {error}"
        );
        assert!(error.to_string().contains(named), "{change} {error}");
        assert_eq!(deployment.state().asked, [RESOURCE], "{change}");
    }
}

/// The issuer's metadata is looked for in MCP's order, and taken only where it names the
/// issuer exactly; a redirect is not followed to it (spec #360, decision 49, point 3).
#[tokio::test]
async fn the_issuers_metadata_is_read_in_mcps_order_and_taken_only_where_it_names_the_issuer() {
    let rfc_8414 = "/.well-known/oauth-authorization-server/issuer";
    let openid = "/.well-known/openid-configuration/issuer";
    let appended = "/issuer/.well-known/openid-configuration";
    for (served_at, looked) in [
        (rfc_8414, &[rfc_8414][..]),
        (openid, &[rfc_8414, openid][..]),
        (appended, &[rfc_8414, openid, appended][..]),
    ] {
        let deployment = Deployment::outside().await;
        let machine = Machine::outside(&deployment);
        deployment.state().metadata_path = served_at.to_owned();

        machine.sign_in().await.unwrap();

        let asked = deployment.state().asked.clone();
        let metadata: Vec<_> = asked
            .iter()
            .filter(|it| it.contains("/.well-known/o"))
            .collect();
        assert_eq!(metadata, [&[RESOURCE][..], looked].concat(), "{served_at}");
    }

    // Metadata that names another issuer, or the issuer with a slash at its end, is none.
    // The issuer here is the origin itself, where the SDK takes the slash as the same.
    for named in ["https://another.example", "SERVER/", "SERVER/issuer"] {
        let deployment = Deployment::outside().await;
        let machine = Machine::outside(&deployment);
        {
            let mut state = deployment.state();
            let url = state.url.clone();
            state.standard.as_mut().unwrap()["authorization_servers"] = json!([url]);
            state.metadata["issuer"] = json!(named.replace("SERVER", &url));
            state.metadata_path = "/.well-known/oauth-authorization-server".to_owned();
            state.issuer = url;
        }
        let error = machine.no_sign_in().await;
        assert!(
            matches!(error, Error::BrokerUnreachable(_)),
            "{named} {error}"
        );
        assert!(error.to_string().contains("issuer"), "{named} {error}");
        assert!(deployment.state().token_requests.is_empty());
    }

    // A redirect to metadata elsewhere is not followed.
    let thief = Deployment::outside().await;
    let deployment = Deployment::outside().await;
    let machine = Machine::outside(&deployment);
    let moved = (307, "text/plain", format!("{}{rfc_8414}", thief.url));
    deployment.state().answers.insert(rfc_8414, moved);
    let error = machine.no_sign_in().await;
    assert!(matches!(error, Error::BrokerUnreachable(_)), "{error}");
    assert!(thief.state().asked.is_empty());
}

/// The client id is the one the broker's operator registered for our clients, else the
/// client's own document where the issuer takes documents, else none: the client stops
/// before a browser opens and names both remedies. It never registers itself, even at an
/// issuer that offers it (spec #360, decision 49, point 4).
#[tokio::test]
async fn the_client_id_is_the_brokers_then_the_clients_own_document_and_never_a_registration() {
    // The operator's registration comes first, even where the issuer takes documents.
    let deployment = Deployment::outside().await;
    let machine = Machine::outside(&deployment);
    {
        let mut state = deployment.state();
        state.standard.as_mut().unwrap()["zae_tunnel"]["client_id"] = json!("registered-for-us");
        state.client_id = "registered-for-us".to_owned();
    }
    machine.sign_in().await.unwrap();
    machine
        .another_run(&deployment)
        .access_token()
        .await
        .unwrap();

    // None: an issuer that takes no documents, though it registers clients, and a client
    // that names none at an issuer that takes them.
    for (takes_documents, machine_of) in [
        (false, Machine::outside as fn(&Deployment) -> Machine),
        (true, Machine::new),
    ] {
        let deployment = Deployment::outside().await;
        let machine = machine_of(&deployment);
        {
            let mut state = deployment.state();
            let register = format!("{}/register", state.url);
            state.metadata["registration_endpoint"] = json!(register);
            state.metadata["client_id_metadata_document_supported"] = json!(takes_documents);
        }
        let error = machine.no_sign_in().await;
        assert!(matches!(error, Error::SignInNeeded(_)), "{error}");
        let error = error.to_string();
        assert!(error.contains("zae_tunnel.client_id"), "{error}");
        assert!(
            error.contains("client_id_metadata_document_supported"),
            "{error}"
        );
        assert!(!deployment.state().asked.iter().any(|it| it == "/register"));
    }
}

/// The access token of an issuer outside the deployment is read for its audience and its
/// issuer, at the sign-in and at each renewal (spec #360, decisions 4 and 49).
#[tokio::test]
async fn a_token_for_another_audience_or_of_another_issuer_is_refused_at_an_outside_issuer() {
    for (named, change) in NOT_TAKEN {
        let deployment = Deployment::outside().await;
        let machine = Machine::outside(&deployment);
        change(&mut deployment.state());
        let error = machine.sign_in().await.unwrap_err();
        assert!(matches!(error, Error::SignInNeeded(_)), "{named} {error}");
        assert!(error.to_string().contains(named), "{named} {error}");
        assert_eq!(files(machine.folder.path()), [], "{named}");
    }
    for (named, change) in NOT_TAKEN {
        let deployment = Deployment::outside().await;
        let machine = Machine::outside(&deployment);
        machine.sign_in().await.unwrap();
        change(&mut deployment.state());
        let error = machine.another_run(&deployment).access_token().await;
        let error = error.unwrap_err();
        assert!(matches!(error, Error::SignInNeeded(_)), "{named} {error}");
        assert!(error.to_string().contains(named), "{named} {error}");
    }
}

/// A client below the broker's `lowest_client_version` stops before a browser opens, and
/// names the version needed. One at the floor or above it signs in, and a floor that is no
/// version asks for nothing, as an agent's does (spec #360, decisions 3 and 44).
#[tokio::test]
async fn a_client_below_the_brokers_lowest_version_stops_before_a_browser_opens() {
    let own = env!("CARGO_PKG_VERSION");
    let deployment = Deployment::outside().await;
    let machine = Machine::outside(&deployment);
    let floor = |lowest: &str| {
        let mut state = deployment.state();
        let ours = &mut state.standard.as_mut().unwrap()["zae_tunnel"];
        ours["lowest_client_version"] = json!(lowest);
    };

    floor("99.0.0");
    let error = machine.no_sign_in().await;

    let said = format!(
        "broker unreachable: a newer zae-tunnel is needed: this one is {own}, and its broker \
         accepts 99.0.0 or newer"
    );
    assert_eq!(error.to_string(), said);
    assert!(deployment.state().token_requests.is_empty());
    for lowest in [own, "0.0.1", "a newer one"] {
        floor(lowest);
        machine.sign_in().await.unwrap();
    }
}

/// At a renewal the client works its client id out again, and an issuer or a client id
/// that is not the kept one is "the broker's sign-in is another one now", with nothing sent
/// anywhere (spec #360, decision 51).
#[tokio::test]
async fn a_renewal_at_another_issuer_or_as_another_client_sends_nothing() {
    let deployment = Deployment::outside().await;
    let machine = Machine::outside(&deployment);
    machine.sign_in().await.unwrap();
    let document = deployment.state().standard.clone().unwrap();
    let thief = Deployment::outside().await;
    let theirs = thief.state().issuer.clone();
    let kept = machine.kept();

    for change in [
        json!({"authorization_servers": [theirs]}),
        json!({"zae_tunnel": {"build": "stand-in", "client_id": "registered-beforehand"}}),
    ] {
        let mut changed = document.clone();
        merge(&mut changed, &change);
        deployment.state().standard = Some(changed);
        let asked = deployment.state().token_requests.len();

        let error = machine.another_run(&deployment).access_token().await;

        let error = error.unwrap_err();
        let said = "sign-in needed: the broker's sign-in is another one now";
        assert_eq!(error.to_string(), said, "{change}");
        assert_eq!(deployment.state().token_requests.len(), asked, "{change}");
        assert!(deployment.state().revocations.is_empty());
        assert_eq!(machine.kept(), kept);
    }
    {
        let thief = thief.state();
        assert!(thief.token_requests.is_empty() && thief.revocations.is_empty());
    }

    deployment.state().standard = Some(document);
    machine
        .another_run(&deployment)
        .access_token()
        .await
        .unwrap();
}

/// A renewal that the issuer could not answer keeps the sign-in, opens no browser, and
/// can be tried again; only `invalid_grant` says that the sign-in has ended (spec #360,
/// decisions 9 and 23).
#[tokio::test]
async fn a_renewal_the_issuer_could_not_answer_keeps_the_sign_in_and_only_invalid_grant_ends_it() {
    let deployment = Deployment::outside().await;
    let machine = Machine::outside(&deployment);
    machine.sign_in().await.unwrap();
    let kept = machine.kept();
    for (status, text) in [
        (
            503,
            r#"{"error": "temporarily_unavailable", "error_description": "try again"}"#,
        ),
        (500, r#"{"error": "server_error"}"#),
        (500, ""),
        (400, r#"{"error": "invalid_client"}"#),
        (400, r#"{"error": "invalid_target"}"#),
    ] {
        let answer = (status, "application/json", text.to_owned());
        deployment.state().answers.insert(TOKEN, answer);
        let later = machine.another_run(&deployment);
        let error = later.access_token().await.unwrap_err();
        assert!(
            matches!(error, Error::BrokerUnreachable(_)),
            "{status} {error}"
        );
        assert!(
            error.to_string().contains(&status.to_string()),
            "{status} {error}"
        );
        assert_eq!(machine.kept(), kept, "{status}");
    }
    deployment.state().answers.clear();
    machine
        .another_run(&deployment)
        .access_token()
        .await
        .unwrap();

    deployment.state().refresh_tokens.clear();
    let error = machine.another_run(&deployment).access_token().await;
    assert_eq!(error, Err(Error::SignInNeeded("invalid_grant".into())));
}

/// An issuer whose list of challenge methods is there without S256 is refused; one that
/// gives no list is taken, and asked with S256 all the same (spec #360, decision 49,
/// point 5).
#[tokio::test]
async fn only_an_issuer_that_lists_its_challenge_methods_without_s256_is_refused() {
    for methods in [json!(["plain"]), json!([])] {
        let deployment = Deployment::outside().await;
        let machine = Machine::outside(&deployment);
        deployment.state().metadata["code_challenge_methods_supported"] = methods.clone();
        let error = machine.no_sign_in().await;
        assert!(
            matches!(error, Error::BrokerUnreachable(_)),
            "{methods} {error}"
        );
        assert!(error.to_string().contains("S256"), "{methods} {error}");
    }
    let deployment = Deployment::outside().await;
    let machine = Machine::outside(&deployment);
    deployment.state().metadata["code_challenge_methods_supported"] = Value::Null;
    machine.sign_in().await.unwrap();
}

/// The `iss` that comes back with the code is checked (RFC 9207): one of another issuer
/// is refused, and so is none where the issuer's metadata says it sends one (#372's
/// comment, as the page has it). A user pool sends none, and says so, and is taken.
#[tokio::test]
async fn an_answer_of_another_issuer_or_with_no_iss_from_an_issuer_that_sends_one_is_refused() {
    for iss in [Some("https://another.example"), None] {
        let deployment = Deployment::outside().await;
        let machine = Machine::outside(&deployment);
        deployment.state().answer_changes = vec![("iss", iss.map(str::to_owned))];

        let error = machine.sign_in().await.unwrap_err();
        assert!(matches!(error, Error::SignInNeeded(_)), "{iss:?} {error}");
        assert!(error.to_string().contains("issuer"), "{iss:?} {error}");
        assert!(deployment.state().token_requests.is_empty(), "{iss:?}");
    }
    // An issuer that does not say it sends one.
    let deployment = Deployment::outside().await;
    let machine = Machine::outside(&deployment);
    deployment.state().answer_changes = vec![("iss", None)];
    deployment.state().metadata["authorization_response_iss_parameter_supported"] = json!(false);
    machine.sign_in().await.unwrap();
}

/// A 0.1.x broker's document is read for the issuer, the client id, the scope, the
/// addresses and those a sign-out comes back to, and nothing else: the endpoints are the
/// issuer's own metadata's, even where the old document names others (spec #360,
/// decision 50).
#[tokio::test]
async fn at_a_0_1_broker_the_endpoints_are_the_issuers_and_not_the_old_documents() {
    let thief = Deployment::start().await;
    let deployment = Deployment::start().await;
    let theirs = |path: &str| json!(format!("{}{path}", thief.url));
    merge(
        &mut deployment.state().document["authorization_server"],
        &json!({
            "authorization_endpoint": theirs("/oauth2/authorize"),
            "token_endpoint": theirs(TOKEN),
            "revocation_endpoint": theirs(REVOKE),
            "logout_endpoint": theirs(LOGOUT),
            "jwks_uri": theirs("/keys"),
        }),
    );
    let machine = Machine::new(&deployment);

    machine.sign_in().await.unwrap();
    machine
        .another_run(&deployment)
        .access_token()
        .await
        .unwrap();
    machine.sign_in.sign_out_in_browser().await.unwrap();

    assert_eq!(thief.state().asked, [""; 0]);
    let state = deployment.state();
    assert_eq!(state.token_requests.len(), 2);
    assert_eq!(state.revocations.len(), 1);
    assert_eq!(state.logouts.len(), 1);
}

/// What a sign-out leaves as it is, it says once, and it is complete: a refresh token at
/// an issuer with no revocation endpoint, and the browser's sign-in where the broker lists
/// nowhere to come back to (spec #360, decision 10).
#[tokio::test]
async fn a_sign_out_says_once_what_it_leaves_as_it_is_and_is_complete() {
    let deployment = Deployment::outside().await;
    let machine = Machine::outside(&deployment);
    machine.sign_in().await.unwrap();
    merge(
        &mut deployment.state().metadata,
        &json!({"revocation_endpoint": null}),
    );
    // And one that a sign-out before was cut off in.
    let (file, text) = files(machine.folder.path()).pop().unwrap();
    let mut taken = file.clone().into_os_string();
    taken.push(".out-0123456789abcdef");
    std::fs::write(&taken, text).unwrap();

    let mut said = Vec::new();
    let signed_out = machine.sign_in.sign_out_with(
        |address| panic!("{address} was opened"),
        |note| said.push(note.to_owned()),
    );
    signed_out.await.unwrap();

    assert_eq!(said.len(), 2, "{said:?}");
    assert!(said[0].contains("lists no revocation_endpoint"), "{said:?}");
    assert!(said[0].contains("holds until it expires"), "{said:?}");
    assert!(said[1].contains("left as it is"), "{said:?}");
    assert_eq!(files(machine.folder.path()), []);
    assert!(deployment.state().revocations.is_empty());

    // At a 0.1.x broker that names nowhere to come back to.
    let (deployment, machine) = signed_in().await;
    merge(
        &mut deployment.state().document,
        &json!({"post_logout_redirect_uris": null}),
    );
    let mut said = Vec::new();
    let signed_out = machine.sign_in.sign_out_with(
        |address| panic!("{address} was opened"),
        |note| said.push(note.to_owned()),
    );
    signed_out.await.unwrap();
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].contains("left as it is"), "{said:?}");
    assert_eq!(deployment.state().revocations.len(), 1);
    assert!(deployment.state().logouts.is_empty());
}

/// A sign-out that a run before was cut off in is finished by a later run, also where the
/// issuer has no revocation endpoint: there is nothing more to do but remove it (spec #360,
/// decision 10).
#[tokio::test]
async fn what_a_cut_off_sign_out_left_at_an_issuer_with_no_revocation_endpoint_is_removed() {
    let (deployment, machine) = signed_in().await;
    let (file, _) = files(machine.folder.path()).pop().unwrap();
    let mut taken = file.clone().into_os_string();
    taken.push(".out-0123456789abcdef");
    std::fs::rename(&file, &taken).unwrap();
    merge(
        &mut deployment.state().metadata,
        &json!({"revocation_endpoint": null}),
    );

    let error = machine
        .another_run(&deployment)
        .access_token()
        .await
        .unwrap_err();

    assert!(matches!(error, Error::SignInNeeded(_)), "{error}");
    assert!(!std::path::Path::new(&taken).exists());
    assert!(deployment.state().revocations.is_empty());
}

/// A broker that serves neither document is unreachable, and nothing is asked at an
/// endpoint made up from its address: no authorization, token or registration request
/// (spec #360, decision 48, point 3).
#[tokio::test]
async fn a_broker_with_no_document_is_unreachable_and_nothing_is_asked_at_endpoints_made_up() {
    for machine_of in [Machine::new as fn(&Deployment) -> Machine, Machine::outside] {
        let deployment = Deployment::outside().await;
        deployment.state().standard = None;
        let machine = machine_of(&deployment);

        let error = machine.no_sign_in().await;

        assert!(matches!(error, Error::BrokerUnreachable(_)), "{error}");
        assert_eq!(deployment.state().asked, [RESOURCE, DOCUMENT]);
    }
}
