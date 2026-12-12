//! A client document: the file a client's publisher hosts, whose address is the client's
//! id (spec #360, decisions 26 to 28). The library validates one and fetches none, so the
//! fetch is ours, and a security control (decision 65): only an address the operator lists,
//! only `https`, never a private address, no redirect followed, and bounded in time and
//! size. Each refusal is a test in `tests/clients.rs`.

use std::{net::IpAddr, sync::Arc, time::Duration};

use http::{StatusCode, header};
use oauth_as::{
    Client, ScopeSet,
    cimd::{CimdPolicy, ClientIdUrl, ValidatedClientIdDocument},
};
use reqwest::{
    dns::{Addrs, Name, Resolve, Resolving},
    redirect,
};
use rustls::ClientConfig;
use rustls_platform_verifier::BuilderVerifierExt;

use crate::SCOPE;

/// How long the fetch of a document may take, from its request to the last byte of its
/// answer. The authorization request that fetches it asks GitHub nothing; the questions
/// to GitHub, each of `github::PATIENCE`, come in the callback, a request of its own
/// within API Gateway's 30 seconds.
pub const PATIENCE: Duration = Duration::from_secs(5);

/// What the library takes of a document.
pub(crate) fn policy() -> CimdPolicy {
    let mut policy = CimdPolicy::new();
    // A command line comes back to this machine, which is no origin of its document's.
    // `redirects_allowed` holds the rule that takes the library's place.
    policy.redirect_uris_same_origin = false;
    policy.registration_bounds.allowed_scopes = ScopeSet::parse(SCOPE).expect("a scope");
    policy
}

/// For tests on loopback, where no document can be served at an `https` address: the
/// documents listed at `origin` are fetched from `served`. The client's id stays the address
/// as listed. The Lambda's program sets none, and no setting of the Lambda's reaches it.
#[doc(hidden)]
#[derive(Clone, Debug)]
pub struct StandIn {
    /// An origin as listed: `https://<host>`.
    pub origin: String,
    /// Where its documents are fetched from instead: `http://127.0.0.1:<port>`.
    pub served: String,
}

/// Whether an address is one a document may be fetched from: none of the special-use
/// ranges of RFC 6890, loopback, private and link-local among them. The library keeps that
/// list for the addresses written in a client's id, and applies it to nothing else, so an
/// address that a name resolves to is written as such an id and asked about.
fn public(address: IpAddr) -> bool {
    let host = match address {
        IpAddr::V4(address) => address.to_string(),
        IpAddr::V6(address) => format!("[{address}]"),
    };
    ClientIdUrl::parse(&format!("https://{host}/"), &policy()).is_ok()
}

/// Resolves a document's host, and refuses it unless every address it has is public.
/// The connection is made to the addresses checked here, and to no other, so a name that
/// answers otherwise the second time it is asked reaches nothing private.
struct PublicOnly;

impl Resolve for PublicOnly {
    fn resolve(&self, name: Name) -> Resolving {
        let host = name.as_str().to_owned();
        Box::pin(async move {
            let found: Vec<_> = tokio::net::lookup_host((host.as_str(), 0)).await?.collect();
            if found.is_empty() || !found.iter().all(|found| public(found.ip())) {
                return Err(format!("{host} has an address that is not public").into());
            }
            Ok(Box::new(found.into_iter()) as Addrs)
        })
    }
}

pub(crate) struct Documents {
    http: reqwest::Client,
    stand_in: Option<StandIn>,
}

impl Documents {
    pub(crate) fn new(stand_in: Option<StandIn>) -> Result<Documents, String> {
        let no_tls = |error: String| format!("no TLS for client documents: {error}");
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let tls = ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .and_then(|config| config.with_platform_verifier())
            .map_err(|error| no_tls(error.to_string()))?
            .with_no_client_auth();
        let http = reqwest::Client::builder()
            .tls_backend_preconfigured(tls)
            .redirect(redirect::Policy::none())
            // A proxy would resolve the name itself, past the check of its addresses.
            .no_proxy()
            .dns_resolver(PublicOnly)
            // The stand-in alone is fetched from over plain HTTP.
            .https_only(stand_in.is_none())
            .connect_timeout(PATIENCE)
            .user_agent(concat!("zae-tunnel-issuer/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|error| no_tls(error.to_string()))?;
        Ok(Documents { http, stand_in })
    }

    /// The client that the document at `address` describes. The operator lists `address`.
    pub(crate) async fn client(&self, address: &str) -> Result<Client, String> {
        let policy = policy();
        let id = ClientIdUrl::parse(address, &policy);
        let id = id.map_err(|error| format!("its address is refused: {error:?}"))?;
        let body = tokio::time::timeout(PATIENCE, self.fetch(address, &policy)).await;
        let seconds = PATIENCE.as_secs();
        let body = body.map_err(|_| format!("its document did not come in {seconds} s"))??;
        let document = ValidatedClientIdDocument::validate(&id, &body, &policy);
        let client = document.map_err(|error| format!("its document is refused: {error:?}"))?;
        let client = client.to_client();
        let origin = format!("{}/", origin(address));
        let allowed = |redirect: &String| redirect.starts_with(&origin) || loopback(redirect);
        if client.redirect_uris.is_empty() || !client.redirect_uris.iter().all(allowed) {
            return Err(
                "its document names a redirect that is neither its own nor this machine's".into(),
            );
        }
        Ok(client)
    }

    /// The body of the document at `address`, read no further than the library takes.
    async fn fetch(&self, address: &str, policy: &CimdPolicy) -> Result<Vec<u8>, String> {
        let from = match &self.stand_in {
            Some(stand_in) => match address.strip_prefix(&format!("{}/", stand_in.origin)) {
                Some(path) => format!("{}/{path}", stand_in.served),
                None => address.to_owned(),
            },
            None => address.to_owned(),
        };
        let request = self
            .http
            .get(from)
            .header(header::ACCEPT, "application/json");
        let failed = |error: reqwest::Error| {
            // The first cause says what went wrong; the rest says in which layer.
            let mut cause: &dyn std::error::Error = &error;
            while let Some(deeper) = cause.source() {
                cause = deeper;
            }
            format!("its document could not be fetched: {cause}")
        };
        let mut answer = request.send().await.map_err(failed)?;
        let status = answer.status();
        if status != StatusCode::OK {
            return Err(format!("its document answered {}", status.as_u16()));
        }
        let kind = answer.headers().get(header::CONTENT_TYPE);
        let kind = kind.and_then(|kind| kind.to_str().ok()).unwrap_or_default();
        let kind = kind.split(';').next().unwrap_or_default().trim();
        if !kind.eq_ignore_ascii_case("application/json") {
            return Err(format!("its document is served as {kind:?}, not as JSON"));
        }
        let most = policy.max_document_bytes;
        let mut body = Vec::new();
        while let Some(part) = answer.chunk().await.map_err(failed)? {
            if body.len() + part.len() > most {
                return Err(format!("its document is longer than {most} bytes"));
            }
            body.extend_from_slice(&part);
        }
        Ok(body)
    }
}

/// The origin of an address, as it is written: its scheme and authority.
fn origin(address: &str) -> &str {
    let rest = address.strip_prefix("https://").unwrap_or(address);
    let authority = rest.find('/').unwrap_or(rest.len());
    &address[..address.len() - rest.len() + authority]
}

/// Whether a redirect is to this machine, at a port, as RFC 8252 has it: `127.0.0.1` or
/// `[::1]`, which the library takes at any port, and never `localhost`, a name.
fn loopback(redirect: &str) -> bool {
    let written = ["http://127.0.0.1:", "http://[::1]:"];
    if !written.iter().any(|start| redirect.starts_with(start)) {
        return false;
    }
    // Read as a browser reads it, so that `http://127.0.0.1:1@elsewhere/` is elsewhere.
    let Ok(read) = url::Url::parse(redirect) else {
        return false;
    };
    let host = read.host().map(|host| host.to_owned());
    let here = [
        url::Host::Ipv4(std::net::Ipv4Addr::LOCALHOST),
        url::Host::Ipv6(std::net::Ipv6Addr::LOCALHOST),
    ];
    host.is_some_and(|host| here.contains(&host))
        && read.username().is_empty()
        && read.password().is_none()
        && read.port().is_some()
}
