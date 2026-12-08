//! Where the browser comes back to: the loopback redirect of RFC 8252.

use std::{
    io,
    net::Ipv4Addr,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use http::{Method, StatusCode, header};
use http_body_util::Full;
use hyper::{
    Request, Response,
    body::{Bytes, Incoming},
    server::conn::http1,
    service::service_fn,
};
use hyper_util::rt::TokioIo;
use tokio::{
    net::{TcpListener, TcpStream},
    sync::mpsc,
    task::JoinSet,
    time::{sleep, timeout},
};
use url::{Url, form_urlencoded};

use crate::{Error, error::words};

/// How long a browser has to ask and to take its page.
const PATIENCE: Duration = Duration::from_secs(5);

/// The code, or why there is none.
type Answer = Result<String, Error>;

/// The state the answer has to carry, until an answer has.
type Awaited = Arc<Mutex<Option<String>>>;

/// What a request is, with the page to answer it: what was waited for, or what to tell
/// whoever asked.
type Accepted<T> = Result<(T, &'static str), (StatusCode, &'static str)>;

pub(super) struct Callback {
    listener: TcpListener,
    redirect: Url,
}

impl Callback {
    /// Listens on a port the system picks.
    pub(super) async fn listen(redirect: super::server::Redirect) -> io::Result<Callback> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        // Each provider registers its own loopback path. Entra allows a varying port
        // on localhost. The listener itself is always on the loopback interface.
        let (host, path) = match redirect {
            super::server::Redirect::Legacy => ("127.0.0.1", "/callback"),
            super::server::Redirect::Oidc => ("127.0.0.1", "/oidc/callback"),
            super::server::Redirect::Entra => ("localhost", "/entra/callback"),
        };
        let redirect = format!("http://{host}:{}{path}", listener.local_addr()?.port());
        let redirect = Url::parse(&redirect).map_err(io::Error::other)?;
        Ok(Callback { listener, redirect })
    }

    pub(super) fn redirect(&self) -> &Url {
        &self.redirect
    }

    /// Waits for the answer that carries the state. Anything else that comes is told
    /// so and changes nothing, because any program and any page on the machine can
    /// ask for this address.
    pub(super) async fn answer(self, state: &str, issuer: &str, require_issuer: bool) -> Answer {
        let awaited = Arc::new(Mutex::new(Some(state.to_owned())));
        let path = self.redirect.path().to_owned();
        let issuer = issuer.to_owned();
        wait(self.listener, move |request| {
            accept(request, &awaited, &issuer, require_issuer, &path)
        })
        .await
    }
}

/// Where the browser comes back to once the user pool's session in it has ended.
pub(super) struct SignedOut {
    listener: TcpListener,
    address: Url,
}

impl SignedOut {
    /// Listens at the first of the addresses whose port is free. Each is on
    /// `127.0.0.1`, with a port.
    pub(super) async fn listen(addresses: &[Url]) -> Option<SignedOut> {
        for address in addresses {
            let port = address.port()?;
            if let Ok(listener) = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).await {
                let address = address.clone();
                return Some(SignedOut { listener, address });
            }
        }
        None
    }

    pub(super) fn address(&self) -> &Url {
        &self.address
    }

    /// Waits for the browser to come back. The user pool sends it here with nothing
    /// that ties it to this sign-out (`docs/research/2026-12-05-ending-a-cognito-browser-session.md`,
    /// "Measured on the test deployment"), so any program on this machine
    /// can end the wait. What another page loads, such as an image, does not: a browser
    /// says what it loads in `Sec-Fetch-Dest`, and only a page is the browser coming
    /// back.
    pub(super) async fn back(self) {
        let path = self.address.path().to_owned();
        wait(self.listener, move |request| {
            let loads = request.headers().get("sec-fetch-dest");
            if request.method() != Method::GET
                || request.uri().path() != path
                || loads.is_some_and(|loads| loads != "document")
            {
                return Err((StatusCode::NOT_FOUND, "Nothing is here."));
            }
            Ok((
                (),
                "zae-tunnel signed you out in this browser. You can close this page.",
            ))
        })
        .await;
    }
}

/// Serves each request that comes, until one is what `accept` waits for.
async fn wait<T: Send + 'static>(
    listener: TcpListener,
    accept: impl Fn(&Request<Incoming>) -> Accepted<T> + Clone + Send + Sync + 'static,
) -> T {
    let (answers, mut answered) = mpsc::channel(1);
    let mut connections = JoinSet::new();
    loop {
        tokio::select! {
            accepted = listener.accept() => match accepted {
                Ok((stream, _)) => {
                    connections.spawn(serve(stream, accept.clone(), answers.clone()));
                }
                // The system has no room for a connection now.
                Err(_) => sleep(Duration::from_millis(100)).await,
            },
            Some(_) = connections.join_next() => {}
            Some(answer) = answered.recv() => return answer,
        }
    }
}

/// Serves one request. What it brings is passed on after the browser has its page.
async fn serve<T>(
    stream: TcpStream,
    accept: impl Fn(&Request<Incoming>) -> Accepted<T>,
    answers: mpsc::Sender<T>,
) {
    let found = Mutex::new(None);
    let service = service_fn(|request| {
        let (status, page) = match accept(&request) {
            Ok((answer, page)) => {
                *found.lock().unwrap_or_else(PoisonError::into_inner) = Some(answer);
                (StatusCode::OK, page)
            }
            Err(refusal) => refusal,
        };
        let response = Response::builder()
            .status(status)
            .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
            .header(header::CACHE_CONTROL, "no-store")
            .header(header::REFERRER_POLICY, "no-referrer")
            .body(Full::new(Bytes::from_static(page.as_bytes())));
        async { response }
    });
    let connection = http1::Builder::new()
        .keep_alive(false)
        .serve_connection(TokioIo::new(stream), service);
    let _ = timeout(PATIENCE, connection).await;
    if let Some(answer) = found.into_inner().unwrap_or_else(PoisonError::into_inner) {
        let _ = answers.send(answer).await;
    }
}

/// The answer a request brings, with its page, or what to tell whoever asked.
fn accept(
    request: &Request<Incoming>,
    awaited: &Awaited,
    issuer: &str,
    require_issuer: bool,
    path: &str,
) -> Accepted<Answer> {
    if request.method() != Method::GET || request.uri().path() != path {
        return Err((StatusCode::NOT_FOUND, "Nothing is here."));
    }
    let not_it = (
        StatusCode::BAD_REQUEST,
        "This is not the sign-in zae-tunnel waits for.",
    );
    let query = request.uri().query().unwrap_or_default();
    let one = |wanted: &str| {
        let mut given = form_urlencoded::parse(query.as_bytes())
            .filter(|(name, _)| name == wanted)
            .map(|(_, value)| value.into_owned());
        // A parameter given twice is no answer (RFC 6749, section 3.1).
        match (given.next(), given.next()) {
            (None, _) => Ok(None),
            (Some(value), None) => Ok(Some(value)),
            (Some(_), Some(_)) => Err(not_it),
        }
    };
    let (code, error) = (one("code")?, one("error")?);
    let (description, state) = (one("error_description")?, one("state")?);
    let returned_issuer = one("iss")?;
    let answer = match (code, error) {
        _ if returned_issuer
            .as_deref()
            .map_or(require_issuer, |actual| actual != issuer) =>
        {
            Err(Error::SignInNeeded(
                "authorization response issuer does not match".into(),
            ))
        }
        (Some(code), None) if !code.is_empty() => Ok(code),
        (None, Some(error)) => Err(Error::SignInNeeded(words(&error, description.as_deref()))),
        _ => return Err(not_it),
    };
    let mut awaited = awaited.lock().unwrap_or_else(PoisonError::into_inner);
    if awaited.is_none() || *awaited != state {
        return Err(not_it);
    }
    *awaited = None;
    let page = match &answer {
        Ok(_) => "zae-tunnel has what it needs. You can close this page.",
        Err(_) => "You are not signed in. Go back to zae-tunnel to read why.",
    };
    Ok((answer, page))
}
