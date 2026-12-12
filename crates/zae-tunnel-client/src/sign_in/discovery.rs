//! What a broker says of signing in to it, read from its own document and checked
//! before any issuer is asked anything (spec #360, decisions 3, 49 and 50).
//!
//! A broker of this release serves RFC 9728's document at the standard path. One of
//! release 0.1.x serves its own at `/.well-known/zae-tunnel`, and of it only the issuer,
//! the client id, the scope and the addresses are read, with the addresses a sign-out
//! comes back to: the endpoints are the issuer's own to say, in its metadata.

use std::net::Ipv4Addr;

use http::StatusCode;
use serde::Deserialize;
use serde_json::Value;
use url::{Host, Url};
use zae_tunnel_native::{DOCUMENT, RESOURCE};

use crate::{
    Error,
    broker::{Broker, is_this_machine},
    error::words,
    http::Http,
};

/// What the broker says, checked.
pub(super) struct Says {
    /// The one issuer whose tokens the broker takes, as its tokens name it.
    pub(super) issuer: String,
    /// The client id that the broker's operator registered for our clients, where there
    /// is one.
    pub(super) client_id: Option<String>,
    /// Every scope a sign-in asks for.
    pub(super) scopes: Vec<String>,
    /// Every URL of the broker, each an origin as a client writes it.
    pub(super) addresses: Vec<String>,
    /// Where the browser may come back to from a sign-out, each on `127.0.0.1`. None, a
    /// sign-out leaves the browser's sign-in as it is.
    pub(super) signed_out: Vec<Url>,
    /// The URL of the document it was read from.
    pub(super) at: String,
    /// The lowest version of a client that the broker takes, where it names one.
    pub(super) lowest_client_version: Option<String>,
}

/// RFC 9728's document. A member not named here is ignored.
#[derive(Deserialize)]
struct Standard {
    resource: Value,
    #[serde(default)]
    authorization_servers: Vec<String>,
    #[serde(default)]
    scopes_supported: Vec<String>,
    #[serde(default)]
    zae_tunnel: Ours,
}

/// The one member of RFC 9728's document that is ours. Each of its members is optional.
#[derive(Default, Deserialize)]
struct Ours {
    client_id: Option<String>,
    lowest_client_version: Option<String>,
    #[serde(default)]
    addresses: Vec<String>,
    #[serde(default)]
    post_logout_redirect_uris: Vec<String>,
}

/// The document of a broker of release 0.1.x, of which the client reads this alone.
#[derive(Deserialize)]
struct Old {
    client_id: String,
    scope: String,
    #[serde(default)]
    post_logout_redirect_uris: Vec<String>,
    #[serde(default)]
    addresses: Vec<String>,
    /// Of which the issuer alone is read.
    authorization_server: Value,
}

/// Reads what the broker says: RFC 9728's document, where the broker serves one, and
/// else the old one. An answer of `200` with a JSON object that holds `resource` is the
/// document; any other answer is none, and a 0.1.x broker answers `401`. A broker that
/// serves the standard document is never read at the old path. A redirect is not
/// followed.
pub(super) async fn read(http: &Http, broker: &Broker) -> Result<Says, Error> {
    let url = broker.join(RESOURCE);
    // Only a broker that gives no answer is unreachable.
    let answer = http.ask(&url).await?;
    let document = (answer.status() == StatusCode::OK)
        .then(|| serde_json::from_slice::<Value>(answer.body()).ok())
        .flatten()
        .filter(|document| document.get("resource").is_some());
    match document {
        Some(document) => standard(broker, url, document),
        None => old(http, broker).await,
    }
}

/// Checks RFC 9728's document: `resource` is the address it was asked at, it names
/// exactly one issuer, and every URL is `https` unless the broker is on this machine.
fn standard(broker: &Broker, url: String, document: Value) -> Result<Says, Error> {
    let wrong = |why: String| Error::BrokerUnreachable(format!("{url}: {why}"));
    let Standard {
        resource,
        authorization_servers,
        scopes_supported: scopes,
        zae_tunnel: ours,
    } = serde_json::from_value(document).map_err(|error| wrong(words(&error.to_string(), None)))?;
    if resource.as_str() != Some(broker.as_str()) {
        return Err(wrong(format!(
            "resource is not {}, the address it was asked at",
            broker.as_str()
        )));
    }
    let [issuer] = &authorization_servers[..] else {
        return Err(wrong(format!(
            "authorization_servers names {} issuers, and not one",
            authorization_servers.len()
        )));
    };
    if !issuer_url(broker, issuer) {
        return Err(wrong(
            "authorization_servers names no https URL of an issuer".into(),
        ));
    }
    if !scopes.iter().all(|scope| one_word(scope)) {
        return Err(wrong("scopes_supported holds what is not one word".into()));
    }
    if ours.client_id.as_deref().is_some_and(|id| !one_word(id)) {
        return Err(wrong("zae_tunnel.client_id is not one word".into()));
    }
    let wrong_in_ours = |why: String| wrong(format!("zae_tunnel.{why}"));
    Ok(Says {
        issuer: issuer.clone(),
        client_id: ours.client_id,
        scopes,
        addresses: addresses(broker, &ours.addresses, &wrong_in_ours)?,
        signed_out: signed_out(&ours.post_logout_redirect_uris, &wrong_in_ours)?,
        at: url,
        lowest_client_version: ours.lowest_client_version,
    })
}

/// Reads and checks the document of a broker of release 0.1.x (spec #360, decision 50).
async fn old(http: &Http, broker: &Broker) -> Result<Says, Error> {
    let url = broker.join(DOCUMENT);
    let wrong = |why: String| Error::BrokerUnreachable(format!("{url}: {why}"));
    let document = http.get(&url).await?;
    let Old {
        client_id,
        scope,
        post_logout_redirect_uris,
        addresses: listed,
        authorization_server,
    } = serde_json::from_slice(&document)
        .map_err(|error| wrong(words(&error.to_string(), None)))?;
    for (name, value) in [("client_id", &client_id), ("scope", &scope)] {
        if !one_word(value) {
            return Err(wrong(format!("{name} is not one word")));
        }
    }
    let issuer = authorization_server["issuer"].as_str().unwrap_or_default();
    if !issuer_url(broker, issuer) {
        return Err(wrong(
            "authorization_server.issuer is not an https URL of an issuer".into(),
        ));
    }
    Ok(Says {
        issuer: issuer.to_owned(),
        client_id: Some(client_id),
        scopes: vec![scope],
        addresses: addresses(broker, &listed, &wrong)?,
        signed_out: signed_out(&post_logout_redirect_uris, &wrong)?,
        at: url,
        // Only RFC 9728's document has a floor (spec #360, decision 44).
        lowest_client_version: None,
    })
}

/// Whether a text is a URL as RFC 8414 wants an issuer's: `https`, unless the broker
/// is on this machine, with no query and no fragment.
fn issuer_url(broker: &Broker, text: &str) -> bool {
    Url::parse(text).is_ok_and(|url| {
        secure(broker, &url)
            && url.query().is_none()
            && url.fragment().is_none()
            && url.username().is_empty()
            && url.password().is_none()
    })
}

/// The version of a client that is needed, where the broker takes none below `lowest`
/// and this one is (#292, point 7). What is no version asks for nothing, as an agent's
/// floor does.
pub(super) fn needed(lowest: Option<&str>) -> Option<Error> {
    let lowest = semver::Version::parse(lowest?).ok()?;
    let own = semver::Version::parse(VERSION).expect("a package has a version");
    (own < lowest).then(|| {
        Error::BrokerUnreachable(format!(
            "a newer zae-tunnel is needed: this one is {VERSION}, and its broker accepts \
             {lowest} or newer"
        ))
    })
}

/// This client's version, which is the one of the zae-tunnel it is in.
const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Whether a URL is `https`, or of this machine where the broker is.
pub(super) fn secure(broker: &Broker, url: &Url) -> bool {
    url.scheme() == "https" || (broker.is_this_machine() && is_this_machine(url))
}

fn one_word(text: &str) -> bool {
    !text.is_empty() && !text.contains(char::is_whitespace)
}

/// The broker's addresses, each an origin and nothing else, `https` as above.
fn addresses(
    broker: &Broker,
    listed: &[String],
    wrong: &dyn Fn(String) -> Error,
) -> Result<Vec<String>, Error> {
    listed
        .iter()
        .map(|text| match Url::parse(text) {
            Ok(url) if secure(broker, &url) => origin(&url)
                .ok_or_else(|| wrong("addresses has one that is more than an origin".into())),
            _ => Err(wrong("addresses has one that is not an https URL".into())),
        })
        .collect()
}

/// Where the browser may come back to from a sign-out: each on `127.0.0.1` with a port,
/// which is where the program listens.
fn signed_out(listed: &[String], wrong: &dyn Fn(String) -> Error) -> Result<Vec<Url>, Error> {
    listed
        .iter()
        .map(|address| match Url::parse(address) {
            Ok(url)
                if url.scheme() == "http"
                    && url.host() == Some(Host::Ipv4(Ipv4Addr::LOCALHOST))
                    && url.port().is_some()
                    && url.username().is_empty()
                    && url.password().is_none()
                    && url.query().is_none()
                    && url.fragment().is_none() =>
            {
                Ok(url)
            }
            _ => Err(wrong(
                "post_logout_redirect_uris has one that is not http://127.0.0.1 with a port".into(),
            )),
        })
        .collect()
}

/// The origin that a URL is, as a broker's URL is written, where it is an origin and
/// nothing else.
fn origin(url: &Url) -> Option<String> {
    let origin = url.origin().ascii_serialization();
    (format!("{origin}/") == url.as_str()).then_some(origin)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every URL a client is told of is `https`, unless the broker is on this machine and
    /// so is the URL: a broker elsewhere never sends a client to plain HTTP, not even on
    /// this machine (spec #360, decision 49, point 2). The joined tests run on loopback
    /// alone, so this one holds the broker elsewhere.
    #[test]
    fn a_url_is_https_unless_the_broker_and_it_are_on_this_machine() {
        let url = |text| Url::parse(text).unwrap();
        let elsewhere = Broker::parse("https://tunnel.example").unwrap();
        let here = Broker::parse("http://127.0.0.1:8080").unwrap();

        assert!(secure(&elsewhere, &url("https://issuer.example")));
        assert!(!secure(&elsewhere, &url("http://issuer.example")));
        assert!(!secure(&elsewhere, &url("http://127.0.0.1:9000")));
        assert!(secure(&here, &url("http://127.0.0.1:9000")));
        assert!(!secure(&here, &url("http://issuer.example")));
    }
}
