//! The stand-in for the site of client documents, on loopback: what it serves at each
//! path, and each path it was asked for. The issuer fetches the documents of [`ORIGIN`]
//! from it.

use std::{
    convert::Infallible,
    future::pending,
    sync::{Arc, Mutex},
};

use axum::{Router, body::Bytes, extract::State, response::Response};
use reqwest::{StatusCode, header};
use serde_json::{Value, json};

/// The origin the documents are listed at.
pub const ORIGIN: &str = "https://clients.example.test";

/// What is served at a path.
#[derive(Clone, Debug)]
pub enum Served {
    /// An answer: its status, its type, where it sends the asker, and its body.
    Answer {
        status: StatusCode,
        kind: Option<&'static str>,
        location: Option<String>,
        body: Vec<u8>,
    },
    /// No answer at all.
    Silent,
    /// A document as JSON that never ends.
    Endless,
}

impl Served {
    /// A document, served as JSON.
    pub fn document(document: &Value) -> Served {
        Served::Answer {
            status: StatusCode::OK,
            kind: Some("application/json"),
            location: None,
            body: document.to_string().into_bytes(),
        }
    }
}

/// A client document at `path` of [`ORIGIN`], as a command line publishes one: a public
/// client with the code grant, renewal, and `redirects`.
pub fn document(path: &str, redirects: &[&str]) -> Value {
    json!({
        "client_id": format!("{ORIGIN}{path}"),
        "client_name": "A client of the tests",
        "redirect_uris": redirects,
        "grant_types": ["authorization_code", "refresh_token"],
        "response_types": ["code"],
        "token_endpoint_auth_method": "none",
        "scope": "tunnels",
    })
}

#[derive(Default)]
struct Site {
    served: Vec<(String, Served)>,
    asked: Vec<String>,
}

#[derive(Clone)]
pub struct Documents {
    /// Where the stand-in listens: `http://127.0.0.1:<port>`.
    pub address: String,
    site: Arc<Mutex<Site>>,
}

async fn answer(State(site): State<Arc<Mutex<Site>>>, request: axum::extract::Request) -> Response {
    let path = request.uri().path().to_owned();
    let served = {
        let mut site = site.lock().unwrap();
        site.asked.push(path.clone());
        let served = site.served.iter().rev().find(|(at, _)| *at == path);
        served.map(|(_, served)| served.clone())
    };
    let Some(served) = served else {
        let mut answer = Response::new(axum::body::Body::from("Not Found"));
        *answer.status_mut() = StatusCode::NOT_FOUND;
        return answer;
    };
    match served {
        Served::Silent => pending().await,
        Served::Endless => {
            let spaces = Bytes::from(vec![b' '; 1024]);
            let start = futures_util::stream::once(async { Bytes::from_static(b"{") });
            let spaces = futures_util::stream::repeat(spaces);
            let endless = futures_util::StreamExt::chain(start, spaces);
            let endless = futures_util::StreamExt::map(endless, Ok::<_, Infallible>);
            let mut answer = Response::new(axum::body::Body::from_stream(endless));
            let json = "application/json".parse().unwrap();
            answer.headers_mut().insert(header::CONTENT_TYPE, json);
            answer
        }
        Served::Answer {
            status,
            kind,
            location,
            body,
        } => {
            let mut answer = Response::new(axum::body::Body::from(body));
            *answer.status_mut() = status;
            let headers = answer.headers_mut();
            if let Some(kind) = kind {
                headers.insert(header::CONTENT_TYPE, kind.parse().unwrap());
            }
            if let Some(location) = location {
                headers.insert(header::LOCATION, location.parse().unwrap());
            }
            answer
        }
    }
}

impl Documents {
    pub async fn start() -> Documents {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let site = Arc::new(Mutex::new(Site::default()));
        let router = Router::new().fallback(answer).with_state(Arc::clone(&site));
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        Documents { address, site }
    }

    /// Serves `served` at `path` from now on.
    pub fn serve(&self, path: &str, served: Served) {
        let mut site = self.site.lock().unwrap();
        site.served.push((path.to_owned(), served));
    }

    /// Each path asked for, in order.
    pub fn asked(&self) -> Vec<String> {
        self.site.lock().unwrap().asked.clone()
    }
}

/// A socket of this machine that counts the connections made to it, and answers none.
pub struct Trap {
    pub port: u16,
    connections: Arc<Mutex<usize>>,
}

impl Trap {
    pub async fn start() -> Trap {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let connections = Arc::new(Mutex::new(0));
        let counted = Arc::clone(&connections);
        tokio::spawn(async move {
            let mut open = Vec::new();
            while let Ok((connection, _)) = listener.accept().await {
                *counted.lock().unwrap() += 1;
                open.push(connection);
            }
        });
        Trap { port, connections }
    }

    pub fn connections(&self) -> usize {
        *self.connections.lock().unwrap()
    }
}
