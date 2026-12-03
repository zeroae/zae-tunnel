//! The calls that a managed node makes. Those to AWS are private ones: AWS documents
//! none of them, and its agent's source says what they are. The one to the broker is
//! signed for API Gateway, as AWS documents it.

use std::{
    net::IpAddr,
    time::{Duration, SystemTime},
};

use base64::{Engine, prelude::BASE64_STANDARD};
use bytes::Bytes;
use futures_util::{SinkExt, StreamExt};
use http::{Request, Response, StatusCode, header};
use serde_json::{Value, json};
use tokio::time::timeout;
use tokio_tungstenite::{
    WebSocketStream,
    tungstenite::{Message, handshake::derive_accept_key, protocol::Role},
};
use zae_tunnel_core::session::Frame;
use zae_tunnel_native::{Broker, Http};
use zae_tunnel_types::{Reported, TunnelReport};

use crate::{
    AGENT_NAME, AGENT_VERSION, Error,
    error::words,
    recording::{End, Exchange, Recorder},
    sign::{Identity, Scope, sign},
};

/// How long a WebSocket may take to open, and a frame to be sent.
const PATIENCE: Duration = Duration::from_secs(30);
const SENDING: Duration = Duration::from_secs(10);

/// The path of the broker's call that a report is.
const REPORT: &str = "/report";

/// AWS's services and the brokers, or what stands in for them on this machine.
#[derive(Clone)]
pub struct Service {
    http: Http,
    /// In place of AWS's own addresses, and the brokers'.
    address: Option<String>,
    recorder: Option<Recorder>,
}

/// A call of the Systems Manager service.
pub(crate) struct Call<'a> {
    pub(crate) region: &'a str,
    pub(crate) operation: &'a str,
    /// Nobody, for a box that is no node yet.
    pub(crate) identity: Option<Identity<'a>>,
    pub(crate) body: Value,
}

/// A channel of the message gateway service.
pub(crate) enum Channel<'a> {
    /// A node's own.
    Control { instance_id: &'a str },
    /// A session's.
    Data {
        session_id: &'a str,
        client_id: &'a str,
    },
}

/// An address that is no stand-in for AWS's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NotThisMachine;

impl Service {
    /// AWS's.
    pub fn aws() -> Result<Service, Error> {
        Ok(Service {
            http: Http::new(&user_agent())?,
            address: None,
            recorder: None,
        })
    }

    /// This one on a stand-in, in place of the brokers too, whose address is as
    /// `http://127.0.0.1:8080`. It is on this machine, since what goes to it is not
    /// encrypted.
    pub fn at(self, address: &str) -> Result<Service, NotThisMachine> {
        let authority = address.strip_prefix("http://").ok_or(NotThisMachine)?;
        let authority: http::uri::Authority = authority.parse().map_err(|_| NotThisMachine)?;
        let host = authority.host().trim_matches(['[', ']']);
        match host.parse::<IpAddr>() {
            Ok(host) if host.is_loopback() => Ok(Service {
                address: Some(format!("http://{authority}")),
                ..self
            }),
            _ => Err(NotThisMachine),
        }
    }

    /// This one, with what crosses it recorded.
    pub fn recorded(self, recorder: Recorder) -> Service {
        Service {
            recorder: Some(recorder),
            ..self
        }
    }

    pub(crate) async fn call(&self, call: Call<'_>) -> Result<Value, Error> {
        let request = Request::post(self.url("ssm", call.region, "/"))
            .header(header::CONTENT_TYPE, "application/x-amz-json-1.1")
            .header("x-amz-target", format!("AmazonSSM.{}", call.operation));
        let mut request = whole(request, call.body.to_string().into_bytes())?;
        if let Some(identity) = &call.identity {
            let scope = Scope {
                region: call.region,
                service: "ssm",
            };
            sign(&mut request, &scope, SystemTime::now(), identity);
        }
        let answer = self.exchange(request).await?;
        if !answer.status().is_success() {
            return Err(refusal(&answer));
        }
        serde_json::from_slice(answer.body())
            .map_err(|_| Error::Unexpected(format!("{} is not answered in JSON", call.operation)))
    }

    /// Reports to a broker, signed for its host. The region is that of its deployment,
    /// as the tunnel's registration has it.
    pub(crate) async fn report(
        &self,
        broker: &Broker,
        region: &str,
        identity: &Identity<'_>,
        report: &TunnelReport,
    ) -> Result<Reported, Error> {
        let url = match &self.address {
            Some(address) => format!("{address}{REPORT}"),
            None => broker.join(REPORT),
        };
        let body = serde_json::to_vec(report).expect("a report is JSON");
        let request = Request::post(url).header(header::CONTENT_TYPE, "application/json");
        let mut request = whole(request, body)?;
        let scope = Scope {
            region,
            service: "execute-api",
        };
        sign(&mut request, &scope, SystemTime::now(), identity);
        let answer = self.exchange(request).await?;
        if answer.status() != StatusCode::OK {
            return Err(refusal(&answer));
        }
        serde_json::from_slice(answer.body())
            .map_err(|_| Error::Unexpected("a report is not answered in JSON".into()))
    }

    /// Asks for the token that a channel's first frame carries.
    pub(crate) async fn token(
        &self,
        region: &str,
        identity: &Identity<'_>,
        channel: &Channel<'_>,
    ) -> Result<String, Error> {
        let mut body = json!({
            "MessageSchemaVersion": "1.0",
            "RequestId": uuid::Uuid::new_v4().to_string(),
        });
        if let Channel::Data { client_id, .. } = channel {
            body["ClientId"] = json!(client_id);
        }
        let url = self.url("ssmmessages", region, &channel.path()?);
        let request = Request::post(url).header(header::CONTENT_TYPE, "application/json");
        let mut request = whole(request, body.to_string().into_bytes())?;
        sign_for_channel(&mut request, region, identity);
        let answer = self.exchange(request).await?;
        if answer.status() != StatusCode::CREATED {
            return Err(refusal(&answer));
        }
        let answer = String::from_utf8_lossy(answer.body());
        element(&answer, "TokenValue")
            .map(str::to_owned)
            .ok_or_else(|| Error::Unexpected("a channel has no token".into()))
    }

    /// Opens a channel's WebSocket.
    pub(crate) async fn open(
        &self,
        region: &str,
        identity: &Identity<'_>,
        channel: &Channel<'_>,
    ) -> Result<WebSocket, Error> {
        let query = match channel {
            Channel::Control { .. } => "role=subscribe&stream=input",
            Channel::Data { .. } => "role=publish_subscribe",
        };
        let path = format!("{}?{query}", channel.path()?);
        let request = Request::get(self.url("ssmmessages", region, &path));
        let mut request = whole(request, Vec::new())?;
        sign_for_channel(&mut request, region, identity);
        let key = BASE64_STANDARD.encode(uuid::Uuid::new_v4().as_bytes());
        for (name, value) in [
            ("connection", "Upgrade"),
            ("upgrade", "websocket"),
            ("sec-websocket-version", "13"),
            ("sec-websocket-key", &key),
        ] {
            let value = value.parse().expect("ASCII is a header's value");
            request.headers_mut().insert(name, value);
        }
        let opened = timeout(PATIENCE, self.upgraded(request, &key)).await;
        opened.unwrap_or_else(|_| Err(Error::Unreachable("a channel takes too long".into())))
    }

    async fn upgraded(&self, request: Request<Vec<u8>>, key: &str) -> Result<WebSocket, Error> {
        let exchange = self.request(&request);
        let mut answer = self.http.upgrade(request).await?;
        let mut response = Response::new(Vec::new());
        *response.status_mut() = answer.status();
        *response.headers_mut() = answer.headers().clone();
        if response.status() != StatusCode::SWITCHING_PROTOCOLS {
            // Enough of it to say why.
            let body = answer.chunk().await.ok().flatten().unwrap_or_default();
            *response.body_mut() = body.to_vec();
            self.answered(&exchange, &response);
            return Err(refusal(&response));
        }
        self.answered(&exchange, &response);
        let accept = response.headers().get("sec-websocket-accept");
        if accept.is_none_or(|accept| accept != derive_accept_key(key.as_bytes()).as_str()) {
            return Err(Error::Unexpected("a channel is no WebSocket".into()));
        }
        let failed = |_| Error::Unreachable("a channel did not open".into());
        let upgraded = answer.upgrade().await.map_err(failed)?;
        let socket = WebSocketStream::from_raw_socket(upgraded, Role::Client, None).await;
        Ok(WebSocket { socket, exchange })
    }

    async fn exchange(&self, request: Request<Vec<u8>>) -> Result<Response<Vec<u8>>, Error> {
        let exchange = self.request(&request);
        let answer = self.http.exchange(request).await?;
        self.answered(&exchange, &answer);
        Ok(answer)
    }

    fn request(&self, request: &Request<Vec<u8>>) -> Option<Exchange> {
        self.recorder.as_ref().map(|it| it.request(request))
    }

    fn answered(&self, exchange: &Option<Exchange>, answer: &Response<Vec<u8>>) {
        if let Some(exchange) = exchange {
            exchange.answer(answer);
        }
    }

    fn url(&self, service: &str, region: &str, path: &str) -> String {
        match &self.address {
            Some(address) => format!("{address}{path}"),
            None => format!("https://{service}.{region}.amazonaws.com{path}"),
        }
    }
}

impl Channel<'_> {
    fn path(&self) -> Result<String, Error> {
        let (kind, id) = match self {
            Channel::Control { instance_id } => ("control-channel", *instance_id),
            Channel::Data { session_id, .. } => ("data-channel", *session_id),
        };
        // A session's id begins with the name that its starter has in IAM.
        let part = |byte: u8| byte.is_ascii_alphanumeric() || b"_+=,.@-".contains(&byte);
        if id.is_empty() || id.contains("..") || id == "." || !id.bytes().all(part) {
            return Err(Error::Unexpected("an id is no part of a path".into()));
        }
        Ok(format!("/v1/{kind}/{id}"))
    }
}

/// A channel's WebSocket.
pub(crate) struct WebSocket {
    socket: WebSocketStream<reqwest::Upgraded>,
    exchange: Option<Exchange>,
}

/// What came in over a WebSocket.
pub(crate) enum Incoming {
    /// A message of AWS's.
    Message(Bytes),
    /// A frame of the WebSocket's own, which says that the service is there.
    Alive,
    /// The WebSocket is closed.
    Closed,
}

impl WebSocket {
    /// Sends a frame. The socket is of no use after an error.
    pub(crate) async fn send(&mut self, frame: Frame) -> Result<(), Error> {
        if let Some(exchange) = &self.exchange {
            exchange.frame(End::Agent, &frame);
        }
        self.put(match frame {
            Frame::Text(text) => Message::Text(text.into()),
            Frame::Binary(bytes) => Message::Binary(bytes),
        })
        .await
    }

    pub(crate) async fn ping(&mut self) -> Result<(), Error> {
        self.put(Message::Ping(Bytes::from_static(b"keepalive")))
            .await
    }

    async fn put(&mut self, message: Message) -> Result<(), Error> {
        match timeout(SENDING, self.socket.send(message)).await {
            Ok(Ok(())) => Ok(()),
            Ok(Err(error)) => Err(Error::Unreachable(words(&error.to_string()))),
            Err(_) => Err(Error::Unreachable("a channel takes nothing".into())),
        }
    }

    /// The next of what comes in. Nothing is lost when it is dropped before it is
    /// there.
    pub(crate) async fn next(&mut self) -> Incoming {
        let frame = match self.socket.next().await {
            Some(Ok(Message::Text(text))) => Frame::Text(text.to_string()),
            Some(Ok(Message::Binary(bytes))) => Frame::Binary(bytes),
            Some(Ok(Message::Ping(_) | Message::Pong(_) | Message::Frame(_))) => {
                return Incoming::Alive;
            }
            Some(Ok(Message::Close(_)) | Err(_)) | None => {
                if let Some(exchange) = &self.exchange {
                    exchange.closed(End::Service);
                }
                return Incoming::Closed;
            }
        };
        if let Some(exchange) = &self.exchange {
            exchange.frame(End::Service, &frame);
        }
        Incoming::Message(match frame {
            Frame::Text(text) => text.into(),
            Frame::Binary(bytes) => bytes,
        })
    }

    pub(crate) async fn close(mut self) {
        if let Some(exchange) = &self.exchange {
            exchange.closed(End::Agent);
        }
        // Whoever is not there needs no goodbye.
        let _ = timeout(Duration::from_secs(2), self.socket.close(None)).await;
    }
}

/// The agent's own name, and the version it reports.
fn user_agent() -> String {
    format!("{AGENT_NAME}/{AGENT_VERSION}")
}

fn whole(request: http::request::Builder, body: Vec<u8>) -> Result<Request<Vec<u8>>, Error> {
    let request = request.body(body);
    request.map_err(|error| Error::Unexpected(words(&error.to_string())))
}

fn sign_for_channel(request: &mut Request<Vec<u8>>, region: &str, identity: &Identity<'_>) {
    let scope = Scope {
        region,
        service: "ssmmessages",
    };
    sign(request, &scope, SystemTime::now(), identity);
}

/// What an answer that gives nothing says.
fn refusal(answer: &Response<Vec<u8>>) -> Error {
    #[derive(Default, serde::Deserialize)]
    #[serde(default)]
    struct Refusal {
        // The broker's name for it is the other one.
        #[serde(rename = "__type", alias = "error")]
        kind: String,
        #[serde(alias = "Message")]
        message: String,
    }
    let status = answer.status();
    let body = answer.body();
    let Refusal { kind, message } = serde_json::from_slice(body).unwrap_or_else(|_| {
        // The message gateway's are in XML, with a text before them.
        let body = String::from_utf8_lossy(body);
        let named = ["message", "Message"];
        let message = named.iter().find_map(|name| element(&body, name));
        let message = message.unwrap_or(&body).to_owned();
        Refusal {
            kind: String::new(),
            message,
        }
    });
    let kind = kind.rsplit('#').next().unwrap_or_default();
    let busy = [
        "InternalServerError",
        "Throttling",
        "TooManyRequests",
        "TooManyUpdates",
    ];
    if status.is_server_error()
        || status == StatusCode::TOO_MANY_REQUESTS
        || busy.iter().any(|busy| kind.starts_with(busy))
    {
        let reason = if kind.is_empty() { "" } else { " " };
        return Error::Unreachable(words(&format!(
            "answered {}{reason}{kind}",
            status.as_u16()
        )));
    }
    Error::Refused {
        kind: match kind {
            "" => status.as_u16().to_string(),
            kind => words(kind),
        },
        message: words(&message),
    }
}

/// The text of an element of XML that holds nothing else, the first of its name.
pub(crate) fn element<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    let (_, after) = xml.split_once(&format!("<{name}>"))?;
    let (text, _) = after.split_once(&format!("</{name}>"))?;
    // What has to be escaped is in no token, and is no word of a reason.
    (!text.contains(['<', '&'])).then_some(text)
}
