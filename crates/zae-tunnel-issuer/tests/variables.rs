//! What the issuer's program reads of the variables the construct gives its Lambda
//! (`packages/zae-tunnel-cdk/src/issuer.ts`). `construct/variables.json` holds those the
//! construct writes from its settings, and the construct's own test
//! (`packages/zae-tunnel-cdk/test/issuer.test.mjs`) synthesises the same ones, so a change
//! on either side fails a test until the other agrees.

use std::{collections::HashMap, time::Duration};

use zae_tunnel_issuer::{Teams, variables};

/// What the construct writes from its own resources: the API's address, the table and the
/// token key, which only a deploy resolves.
const RESOURCES: [(&str, &str); 3] = [
    ("ZAE_TUNNEL_ISSUER", "https://issuer.example.test"),
    ("ZAE_TUNNEL_ISSUER_TABLE", "zae-tunnel-github-issuer"),
    ("ZAE_TUNNEL_ISSUER_TOKEN_KEYS", "a-key"),
];

fn construct() -> HashMap<String, String> {
    let fixture = include_str!("construct/variables.json");
    let mut variables: HashMap<String, String> = serde_json::from_str(fixture).unwrap();
    for (name, value) in RESOURCES {
        variables.insert(name.to_owned(), value.to_owned());
    }
    variables
}

fn read(variables: &HashMap<String, String>) -> Result<variables::Given, String> {
    variables::read(|name| variables.get(name).cloned())
}

#[test]
fn the_issuer_reads_every_setting_the_construct_gives() {
    let given = read(&construct()).unwrap();
    let settings = &given.settings;
    assert_eq!(settings.address, "https://issuer.example.test");
    assert_eq!(settings.table, "zae-tunnel-github-issuer");
    assert_eq!(settings.token_keys, ["a-key"]);
    // Read later, with the App's secret.
    assert!(settings.github.is_none());
    assert!(settings.documents_from.is_none());

    let [first, second] = &settings.admissions[..] else {
        panic!("{:?}", settings.admissions);
    };
    assert_eq!(
        first.addresses,
        ["https://tunnel.example.com", "https://tunnel.example.org"]
    );
    assert_eq!(first.organization, "example");
    let Teams::Of(teams) = &first.teams else {
        panic!("{:?}", first.teams);
    };
    let teams: Vec<_> = teams.iter().map(|team| (&team.name[..], team.id)).collect();
    assert_eq!(teams, [("tunnel-people", None), ("ops", Some(4711))]);
    assert_eq!(second.addresses, ["https://prod.example.com"]);
    assert!(matches!(second.teams, Teams::WholeOrganization));

    assert_eq!(
        settings.clients.documents,
        [
            "https://zeroae.github.io/zae-tunnel/oauth/cli.json",
            "https://app.example.com/client.json"
        ]
    );
    let [registered] = &settings.clients.registered[..] else {
        panic!("{:?}", settings.clients.registered);
    };
    assert_eq!(registered.client_id, "tunnel-page");
    assert_eq!(
        registered.redirect_uris,
        [
            "https://app.example.com/signed-in",
            "http://127.0.0.1/callback"
        ]
    );
    assert_eq!(settings.page_origins, ["https://app.example.com"]);
    assert_eq!(settings.lives.sign_in, Duration::from_hours(12));
    assert_eq!(settings.lives.access_token, Duration::from_mins(10));

    let app = given.app.expect("the App");
    assert_eq!(
        app.client_secret_parameter,
        "/zae-tunnel/github-app-client-secret"
    );
    let app = app.with_secret("the secret".to_owned());
    assert_eq!(app.id, "123456");
    assert_eq!(app.client_id, "Iv23liExampleClient");
    assert_eq!(app.installation, "7890123");
    assert_eq!(
        app.key,
        "arn:aws:kms:us-east-1:111122223333:key/1234abcd-12ab-34cd-56ef-1234567890ab"
    );
    assert_eq!(app.client_secret, "the secret");
    assert_eq!(app.web.as_str(), "https://github.com/");
    assert_eq!(app.api.as_str(), "https://api.github.com/");
}

#[test]
fn with_no_app_the_issuer_is_given_none_and_signs_nobody_in() {
    let mut variables = construct();
    variables.retain(|name, _| !name.starts_with("ZAE_TUNNEL_ISSUER_APP_"));
    let given = read(&variables).unwrap();
    assert!(given.app.is_none());
    assert!(given.settings.github.is_none());
}

#[test]
fn an_app_given_in_part_stops_the_issuer_and_names_what_is_missing() {
    for missing in [
        "ZAE_TUNNEL_ISSUER_APP_ID",
        "ZAE_TUNNEL_ISSUER_APP_CLIENT_ID",
        "ZAE_TUNNEL_ISSUER_APP_INSTALLATION",
        "ZAE_TUNNEL_ISSUER_APP_KEY",
        "ZAE_TUNNEL_ISSUER_APP_SECRET_PARAMETER",
    ] {
        let mut variables = construct();
        variables.remove(missing);
        let refused = read(&variables).err().expect(missing);
        println!("without {missing}: {refused}");
        assert!(refused.contains(missing), "{refused}");
    }
}

#[test]
fn a_setting_the_issuer_cannot_read_stops_it_and_names_the_variable() {
    let admissions = "ZAE_TUNNEL_ISSUER_ADMISSIONS";
    let organization = r#""organization":"example""#;
    for (name, value) in [
        (admissions, "not json"),
        // A member it does not know, which a reader would otherwise leave out.
        (
            admissions,
            &format!(r#"[{{"addresses":["https://a.example"],{organization},"team":["x"]}}]"#),
        ),
        // Teams and the whole organisation at once: which one was meant is not said.
        (
            admissions,
            &format!(
                r#"[{{"addresses":["https://a.example"],{organization},"teams":[{{"name":"x"}}],"whole_organization":true}}]"#
            ),
        ),
        // One address in two policies: whose it is is not said.
        (
            admissions,
            &format!(
                r#"[{{"addresses":["https://a.example"],{organization},"teams":[]}},{{"addresses":["https://a.example"],{organization},"whole_organization":true}}]"#
            ),
        ),
        ("ZAE_TUNNEL_ISSUER_CLIENTS", "[]"),
        ("ZAE_TUNNEL_ISSUER_PAGE_ORIGINS", "https://app.example.com"),
        ("ZAE_TUNNEL_ISSUER_SIGN_IN_MINUTES", "8h"),
        ("ZAE_TUNNEL_ISSUER_SIGN_IN_MINUTES", "0"),
        ("ZAE_TUNNEL_ISSUER_ACCESS_TOKEN_MINUTES", "-5"),
        ("ZAE_TUNNEL_ISSUER_ACCESS_TOKEN_MINUTES", "0"),
    ] {
        let mut variables = construct();
        variables.insert(name.to_owned(), value.to_owned());
        let refused = read(&variables).err().expect(value);
        println!("{name}={value}: {refused}");
        assert!(refused.contains(name), "{refused}");
    }
}

#[test]
fn a_whole_organisation_is_admitted_only_where_it_is_said_and_no_teams_admit_nobody() {
    let mut variables = construct();
    variables.insert(
        "ZAE_TUNNEL_ISSUER_ADMISSIONS".to_owned(),
        r#"[{"addresses":["https://a.example"],"organization":"example"},{"addresses":["https://b.example"],"organization":"example","whole_organization":false}]"#.to_owned(),
    );
    let given = read(&variables).unwrap();
    for admission in &given.settings.admissions {
        assert!(
            matches!(&admission.teams, Teams::Of(teams) if teams.is_empty()),
            "{admission:?}"
        );
    }
}

/// The variables the construct gives an issuer that registers its App (#418).
const SETUP: [(&str, &str); 3] = [
    ("ZAE_TUNNEL_ISSUER_SETUP_ORGANIZATION", "example"),
    (
        "ZAE_TUNNEL_ISSUER_SETUP_KEY",
        "arn:aws:kms:us-east-1:111122223333:key/a-key",
    ),
    (
        "ZAE_TUNNEL_ISSUER_SETUP_SECRET_PARAMETER",
        "/zae-tunnel/github-app-client-secret",
    ),
];

fn with_setup(variables: &mut HashMap<String, String>) {
    for (name, value) in SETUP {
        variables.insert(name.to_owned(), value.to_owned());
    }
}

#[test]
fn an_issuer_registers_its_app_only_while_it_has_none() {
    let mut variables = construct();
    with_setup(&mut variables);
    // With its App there is nothing to register.
    assert!(read(&variables).unwrap().settings.setup.is_none());

    variables.retain(|name, _| !name.starts_with("ZAE_TUNNEL_ISSUER_APP_"));
    let setup = read(&variables).unwrap().settings.setup.unwrap();
    assert_eq!(setup.organization, "example");
    assert_eq!(setup.key, SETUP[1].1);
    assert_eq!(setup.parameter, SETUP[2].1);
    assert_eq!(setup.web.as_str(), "https://github.com/");
    assert_eq!(setup.api.as_str(), "https://api.github.com/");

    for (missing, _) in SETUP {
        let mut variables = variables.clone();
        variables.remove(missing);
        let why = read(&variables).err().unwrap();
        assert!(why.starts_with(missing), "{why}");
    }
}

#[test]
fn webhook_verification_is_optional_for_an_existing_app() {
    let mut vars = construct();
    assert!(
        read(&vars)
            .unwrap()
            .settings
            .webhook_secret_parameter
            .is_none()
    );
    vars.insert(
        "ZAE_TUNNEL_ISSUER_WEBHOOK_PARAMETER".into(),
        "/app/ping".into(),
    );
    assert_eq!(
        read(&vars)
            .unwrap()
            .settings
            .webhook_secret_parameter
            .as_deref(),
        Some("/app/ping")
    );
}
