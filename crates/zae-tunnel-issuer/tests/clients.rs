//! Which clients the issuer takes: only those its operator lists, by an id registered
//! beforehand or by the address of a client document (spec #360, decisions 26 to 28). Run
//! against AWS's emulator and the stand-in for GitHub.
#![cfg(target_os = "linux")]

mod world;

use base64::{Engine, engine::general_purpose::STANDARD};
use reqwest::{StatusCode, header};
use serde_json::Value;
use world::{
    ALICE, BROKER, CLIENT, REDIRECT, Running,
    browser::{
        Browser, Left, authorization, authorization_back_to, exchange_by, parameter, signed_in,
        verified,
    },
    documents::{ORIGIN, Served, Trap, document},
};

/// The token endpoint's answer to a renewal with `refresh_token`, by `client`.
async fn renewed(issuer: &Running, client: &str, refresh_token: &str) -> (StatusCode, Value) {
    let form = [
        ("grant_type", "refresh_token"),
        ("refresh_token", refresh_token),
        ("client_id", client),
    ];
    let answer = issuer.post("/token", &form).await;
    let status = answer.status();
    (status, answer.json().await.unwrap())
}

/// The library takes any client its table holds, a client an earlier configuration
/// registered among them, so the issuer checks the list at the token endpoint too.
#[tokio::test(flavor = "multi_thread")]
async fn a_client_taken_off_the_list_renews_no_more_and_with_an_empty_list_the_issuer_takes_no_client()
 {
    let mut issuer = Running::with_github().await;
    let body = signed_in(&issuer, ALICE, BROKER).await;
    let refresh = body["refresh_token"].as_str().expect("a refresh token");
    let (status, body) = renewed(&issuer, CLIENT, refresh).await;
    println!("listed: {status} {body}");
    assert_eq!(status, StatusCode::OK, "{body}");
    let refresh = body["refresh_token"].as_str().unwrap().to_owned();

    issuer
        .configure(|settings| settings.clients = Default::default())
        .await;
    let (status, body) = renewed(&issuer, CLIENT, &refresh).await;
    println!("taken off the list: {status} {body}");
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"], "invalid_client");
    assert!(body.get("access_token").is_none(), "{body}");
    // Nor by HTTP Basic, the client's id in the header in place of the form: the issuer
    // takes no client that names itself so, and `oauth-as` 1.2.0 refuses a public client
    // that presents a password, with 401, even without the issuer's check.
    let basic = STANDARD.encode(format!("{CLIENT}:"));
    let form = [("grant_type", "refresh_token"), ("refresh_token", &refresh)];
    let url = format!("{}/token", issuer.address);
    let answer = issuer.http.post(url).form(&form);
    let answer = answer.header(header::AUTHORIZATION, format!("Basic {basic}"));
    let answer = answer.send().await.unwrap();
    let status = answer.status();
    let body: Value = answer.json().await.unwrap();
    println!("by HTTP Basic: {status} {body}");
    assert!(status.is_client_error(), "{status}");
    assert_eq!(body["error"], "invalid_client");
    assert!(body.get("access_token").is_none(), "{body}");

    let browser = Browser {
        issuer: &issuer,
        person: ALICE,
    };
    let left = browser.sign_in(&authorization(CLIENT, Some(BROKER))).await;
    println!("a sign-in: {left:?}");
    let Left::Page(StatusCode::BAD_REQUEST, text) = left else {
        panic!("sent on: {left:?}");
    };
    assert!(text.starts_with("invalid_client"), "{text}");
}

/// A whole sign-in of [`ALICE`] by `client`, to the token endpoint's answer.
async fn signed_in_by(issuer: &Running, client: &str) -> Value {
    let browser = Browser {
        issuer,
        person: ALICE,
    };
    let back = browser.sign_in(&authorization(client, Some(BROKER))).await;
    let back = back.at();
    println!("back at the client: {back}");
    let code = parameter(&back, "code").unwrap_or_else(|| panic!("no code: {back}"));
    let (status, body) = exchange_by(issuer, client, REDIRECT, &code).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body
}

#[tokio::test(flavor = "multi_thread")]
async fn a_client_whose_id_is_a_listed_document_s_address_signs_in_and_its_document_is_fetched_each_time()
 {
    let mut issuer = Running::with_github().await;
    let address = format!("{ORIGIN}/cli.json");
    let cli = document("/cli.json", &["http://127.0.0.1:1/callback"]);
    issuer.documents.serve("/cli.json", Served::document(&cli));
    issuer
        .configure(|settings| settings.clients.documents = vec![address.clone()])
        .await;
    for _ in 0..2 {
        let body = signed_in_by(&issuer, &address).await;
        let (_, claims) = verified(&issuer, body["access_token"].as_str().unwrap()).await;
        println!("{claims:#}");
        assert_eq!(claims["client_id"], address);
        assert_eq!(claims["aud"], BROKER);
        let refresh = body["refresh_token"].as_str().unwrap();
        let (status, body) = renewed(&issuer, &address, refresh).await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }
    // Once at each authorization request, and at nothing else.
    let asked = issuer.documents.asked();
    println!("the site was asked for {asked:?}");
    assert_eq!(asked, ["/cli.json", "/cli.json"]);
}

/// The command line's own document, the file the handbook's archive publishes at the
/// address that is its `client_id` (spec #360, decision 56; `scripts/version_handbook.py`),
/// is one the issuer takes when its operator lists that address: the command line signs
/// in at a port the system picked, and renews.
#[tokio::test(flavor = "multi_thread")]
async fn the_command_line_s_published_document_is_taken_and_the_command_line_signs_in_and_renews_as_it()
 {
    let file = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../site-root/oauth/cli.json"
    );
    let text = std::fs::read(file).unwrap_or_else(|error| panic!("{file}: {error}"));
    let cli: Value = serde_json::from_slice(&text).unwrap();
    let address = cli["client_id"].as_str().expect("a client_id").to_owned();
    let published = url::Url::parse(&address).unwrap();
    let origin = published.origin().ascii_serialization();
    let mut issuer = Running::with_github().await;
    // The file's own bytes, served as GitHub Pages serves a `.json` file.
    let served = Served::Answer {
        status: StatusCode::OK,
        kind: Some("application/json; charset=utf-8"),
        location: None,
        body: text,
    };
    issuer.documents.serve(published.path(), served);
    let site = issuer.documents.address.clone();
    issuer
        .configure(|settings| {
            settings.clients.documents = vec![address.clone()];
            settings.documents_from = Some(zae_tunnel_issuer::documents::StandIn {
                origin,
                served: site,
            });
        })
        .await;

    let body = signed_in_by(&issuer, &address).await;

    let (_, claims) = verified(&issuer, body["access_token"].as_str().unwrap()).await;
    println!("{claims:#}");
    assert_eq!(claims["client_id"], address);
    let refresh = body["refresh_token"].as_str().expect("a refresh token");
    let (status, body) = renewed(&issuer, &address, refresh).await;
    println!("renewed: {status}");
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(issuer.documents.asked(), [published.path()]);
}

/// Where a browser is left by a sign-in of [`ALICE`] by `client`: a page that refuses the
/// client, or why not.
async fn refused(issuer: &Running, client: &str) -> Result<String, String> {
    let browser = Browser {
        issuer,
        person: ALICE,
    };
    match browser.sign_in(&authorization(client, Some(BROKER))).await {
        Left::Page(StatusCode::BAD_REQUEST, text) if text.starts_with("invalid_client") => Ok(text),
        left => Err(format!("{left:?}")),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_client_unlisted_undocumented_or_whose_document_is_not_its_own_is_refused_with_no_redirect()
 {
    let mut issuer = Running::with_github().await;
    let site = &issuer.documents;
    let cli = document("/cli.json", &["http://127.0.0.1:1/callback"]);
    for path in ["/cli.json", "/unlisted.json"] {
        let mut document = cli.clone();
        document["client_id"] = format!("{ORIGIN}{path}").into();
        site.serve(path, Served::document(&document));
    }
    // A document of its own, served as a page, and one answered as missing.
    for (path, status, kind) in [
        ("/as-a-page.json", StatusCode::OK, "text/html"),
        ("/missing.json", StatusCode::NOT_FOUND, "application/json"),
    ] {
        let mut document = cli.clone();
        document["client_id"] = format!("{ORIGIN}{path}").into();
        let body = document.to_string().into_bytes();
        let (location, kind) = (None, Some(kind));
        site.serve(
            path,
            Served::Answer {
                status,
                kind,
                location,
                body,
            },
        );
    }
    site.serve("/another-s.json", Served::document(&cli));
    for (path, redirect) in [
        ("/elsewhere.json", "https://elsewhere.example.test/callback"),
        ("/localhost.json", "http://localhost:1/callback"),
        (
            "/userinfo.json",
            "http://127.0.0.1:1@elsewhere.example.test/callback",
        ),
        ("/no-port.json", "http://127.0.0.1/callback"),
    ] {
        let mut document = document(path, &["http://127.0.0.1:1/callback"]);
        document["redirect_uris"]
            .as_array_mut()
            .unwrap()
            .push(redirect.into());
        site.serve(path, Served::document(&document));
    }
    let listed = [
        "/cli.json",
        "/missing.json",
        "/as-a-page.json",
        "/another-s.json",
        "/elsewhere.json",
        "/localhost.json",
        "/userinfo.json",
        "/no-port.json",
    ];
    let listed = listed.map(|path| format!("{ORIGIN}{path}")).to_vec();
    issuer
        .configure(|settings| settings.clients.documents = listed)
        .await;

    let mut wrong = Vec::new();
    for (client, why) in [
        (format!("{ORIGIN}/unlisted.json"), "not listed"),
        (format!("{ORIGIN}/missing.json"), "missing"),
        (format!("{ORIGIN}/as-a-page.json"), "not served as JSON"),
        (format!("{ORIGIN}/another-s.json"), "another address's"),
        (
            format!("{ORIGIN}/elsewhere.json"),
            "a redirect to another origin",
        ),
        (
            format!("{ORIGIN}/localhost.json"),
            "a redirect to localhost",
        ),
        (
            format!("{ORIGIN}/userinfo.json"),
            "a redirect elsewhere by userinfo",
        ),
        (
            format!("{ORIGIN}/no-port.json"),
            "a redirect to this machine with no port",
        ),
        (
            "a-client-of-no-one".to_owned(),
            "no document and no registration",
        ),
    ] {
        let left = refused(&issuer, &client).await;
        println!("{why}: {left:?}");
        if left.is_err() {
            wrong.push(why);
        }
    }
    let asked = issuer.documents.asked();
    println!("the site was asked for {asked:?}");
    if asked.iter().any(|path| path == "/unlisted.json") {
        wrong.push("the unlisted document was fetched");
    }
    let github = issuer.github().world().asked.clone();
    if !github.is_empty() {
        wrong.push("GitHub was asked");
    }
    assert!(wrong.is_empty(), "{wrong:?}");
    // The listed document that is its own is taken.
    signed_in_by(&issuer, &format!("{ORIGIN}/cli.json")).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn only_an_https_address_is_fetched_never_a_private_one_and_no_redirect_is_followed() {
    let mut issuer = Running::with_github().await;
    let site = &issuer.documents;
    // Moved to a document that would be taken, if it were followed there.
    let moved = document("/moved.json", &["http://127.0.0.1:1/callback"]);
    site.serve("/target.json", Served::document(&moved));
    site.serve(
        "/moved.json",
        Served::Answer {
            status: StatusCode::FOUND,
            kind: None,
            location: Some(format!("{}/target.json", site.address)),
            body: Vec::new(),
        },
    );
    // A name of this machine, at a socket that counts who connects to it.
    let trap = Trap::start().await;
    let addresses = [
        "http://clients.example.test/cli.json".to_owned(),
        format!("https://localhost:{}/cli.json", trap.port),
        "https://127.0.0.1/cli.json".to_owned(),
        "https://10.0.0.1/cli.json".to_owned(),
        "https://169.254.169.254/latest/meta-data".to_owned(),
        "https://2130706433/cli.json".to_owned(),
        "https://[::1]/cli.json".to_owned(),
        "https://[fd00::1]/cli.json".to_owned(),
        format!("{ORIGIN}/moved.json"),
    ];
    let listed = addresses.to_vec();
    issuer
        .configure(|settings| settings.clients.documents = listed)
        .await;
    let mut wrong = Vec::new();
    for address in &addresses {
        let left = refused(&issuer, address).await;
        println!("{address}: {left:?}");
        if left.is_err() {
            wrong.push(address.clone());
        }
    }
    let asked = issuer.documents.asked();
    println!("the site was asked for {asked:?}");
    if asked != ["/moved.json"] {
        wrong.push(format!("the site was asked for {asked:?}"));
    }
    let connections = trap.connections();
    println!("{connections} connections to this machine by its name");
    if connections > 0 {
        wrong.push(format!(
            "{connections} connections to this machine by its name"
        ));
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_document_is_taken_only_within_its_bounds_of_size_and_time() {
    use oauth_as::cimd::MAX_CLIENT_ID_DOCUMENT_BYTES as MOST;
    use zae_tunnel_issuer::documents::PATIENCE;
    let mut issuer = Running::with_github().await;
    let site = &issuer.documents;
    // A document of the most bytes the library takes, and one of a byte more.
    for (path, length) in [("/most.json", MOST), ("/longer.json", MOST + 1)] {
        let mut document = document(path, &["http://127.0.0.1:1/callback"]);
        // Its length but for its name's, which makes up the rest.
        let name = document["client_name"].as_str().unwrap().len();
        let rest = document.to_string().len() - name;
        document["client_name"] = "n".repeat(length - rest).into();
        assert_eq!(document.to_string().len(), length);
        site.serve(path, Served::document(&document));
    }
    site.serve("/endless.json", Served::Endless);
    site.serve("/silent.json", Served::Silent);
    let listed = [
        "/most.json",
        "/longer.json",
        "/endless.json",
        "/silent.json",
    ];
    let listed = listed.map(|path| format!("{ORIGIN}{path}")).to_vec();
    issuer
        .configure(|settings| settings.clients.documents = listed)
        .await;

    signed_in_by(&issuer, &format!("{ORIGIN}/most.json")).await;
    let mut wrong = Vec::new();
    for path in ["/longer.json", "/endless.json", "/silent.json"] {
        let started = std::time::Instant::now();
        let address = format!("{ORIGIN}{path}");
        // Long enough for a refusal at the bound, and no longer.
        let left = tokio::time::timeout(3 * PATIENCE, refused(&issuer, &address)).await;
        let took = started.elapsed();
        println!("{path} after {took:?}: {left:?}");
        let within = match path {
            // Refused at the bound of its size, before the bound of its time.
            "/longer.json" | "/endless.json" => took < PATIENCE,
            _ => took >= PATIENCE && took < 2 * PATIENCE,
        };
        if !matches!(left, Ok(Ok(_))) || !within {
            wrong.push(path);
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_client_registered_beforehand_signs_in_by_its_exact_id_with_no_fetch() {
    let mut issuer = Running::with_github().await;
    // Registered beforehand at an address that is listed as a document's too, and that its
    // site serves one at: the registration is taken.
    let registered = format!("{ORIGIN}/registered.json");
    let cli = document("/cli.json", &["http://127.0.0.1:1/callback"]);
    issuer.documents.serve("/cli.json", Served::document(&cli));
    let mut other = cli.clone();
    other["client_id"] = registered.clone().into();
    issuer
        .documents
        .serve("/registered.json", Served::document(&other));
    let listed = format!("{ORIGIN}/cli.json");
    let address = registered.clone();
    issuer
        .configure(|settings| {
            settings
                .clients
                .registered
                .push(zae_tunnel_issuer::Registered {
                    client_id: address,
                    redirect_uris: vec![REDIRECT.to_owned()],
                });
            settings.clients.documents = vec![listed, registered.clone()];
        })
        .await;
    for client in [CLIENT, registered.as_str()] {
        signed_in_by(&issuer, client).await;
    }
    let asked = issuer.documents.asked();
    println!("the site was asked for {asked:?}");
    assert!(asked.is_empty(), "{asked:?}");

    // No prefix and no pattern, of an id or of an address.
    let mut wrong = Vec::new();
    for client in [
        format!("{CLIENT}/"),
        CLIENT[1..].to_owned(),
        CLIENT.to_uppercase(),
        format!("{ORIGIN}/cli.json/"),
        format!("{ORIGIN}/cli.json?another"),
        format!("{ORIGIN}/CLI.json"),
        format!("{ORIGIN}/cli"),
    ] {
        let left = refused(&issuer, &client).await;
        println!("{client}: {left:?}");
        if left.is_err() {
            wrong.push(client);
        }
    }
    let asked = issuer.documents.asked();
    println!("the site was asked for {asked:?}");
    assert!(asked.is_empty(), "{asked:?}");
    assert!(wrong.is_empty(), "{wrong:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_loopback_redirect_is_taken_at_any_port_and_a_page_s_only_exactly() {
    let mut issuer = Running::with_github().await;
    let page = format!("{ORIGIN}/page/");
    let redirects = [
        "http://127.0.0.1:1/callback",
        "http://[::1]:1/callback",
        page.as_str(),
    ];
    let both = document("/both.json", &redirects);
    issuer
        .documents
        .serve("/both.json", Served::document(&both));
    let client = format!("{ORIGIN}/both.json");
    let listed = vec![client.clone()];
    issuer
        .configure(|settings| settings.clients.documents = listed)
        .await;
    let browser = Browser {
        issuer: &issuer,
        person: ALICE,
    };
    let mut wrong = Vec::new();
    for redirect in [
        "http://127.0.0.1:53999/callback",
        "http://127.0.0.1:1/callback",
        "http://[::1]:54321/callback",
        page.as_str(),
    ] {
        let request = authorization_back_to(&client, redirect, Some(BROKER));
        let left = browser.sign_in(&request).await;
        println!("{redirect}: {left:?}");
        let Left::At(back) = left else {
            wrong.push(redirect.to_owned());
            continue;
        };
        let code = parameter(&back, "code");
        if !back.as_str().starts_with(redirect) || code.is_none() {
            wrong.push(redirect.to_owned());
            continue;
        }
        let (status, body) = exchange_by(&issuer, &client, redirect, &code.unwrap()).await;
        if status != StatusCode::OK {
            wrong.push(format!("{redirect}: {status} {body}"));
        }
    }
    for redirect in [
        "http://127.0.0.1:53999/elsewhere",
        "http://localhost:53999/callback",
        "https://clients.example.test:8443/page/",
        "https://clients.example.test/page",
        "https://clients.example.test/page/elsewhere",
        "https://clients.example.test/page/?more",
    ] {
        let request = authorization_back_to(&client, redirect, Some(BROKER));
        let left = browser.sign_in(&request).await;
        println!("{redirect}: {left:?}");
        if !matches!(left, Left::Page(StatusCode::BAD_REQUEST, _)) {
            wrong.push(redirect.to_owned());
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

/// A client of this issuer is listed by its operator, and never registers itself (spec
/// #360, decision 33).
#[tokio::test(flavor = "multi_thread")]
async fn a_registration_request_gets_no_client() {
    let mut issuer = Running::with_github().await;
    let listed = vec![format!("{ORIGIN}/cli.json")];
    issuer
        .configure(|settings| settings.clients.documents = listed)
        .await;
    let before = issuer.dynamodb.scan().table_name(&issuer.table).send();
    let before = before.await.unwrap().count();
    let registration = serde_json::json!({
        "client_name": "A client that registers itself",
        "redirect_uris": [REDIRECT],
        "grant_types": ["authorization_code", "refresh_token"],
        "response_types": ["code"],
        "token_endpoint_auth_method": "none",
        "scope": "tunnels",
    });
    for path in ["/register", "/registration", "/connect/register"] {
        let url = format!("{}{path}", issuer.address);
        let answer = issuer.http.post(url).json(&registration).send().await;
        let answer = answer.unwrap();
        let status = answer.status();
        let text = answer.text().await.unwrap();
        println!("{path}: {status} {text}");
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}");
        assert!(!text.contains("client_id"), "{text}");
    }
    let after = issuer.dynamodb.scan().table_name(&issuer.table).send();
    let after = after.await.unwrap().count();
    assert_eq!(before, after, "the table holds a client more");
}
