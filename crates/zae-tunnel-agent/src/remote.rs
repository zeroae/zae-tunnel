//! The calls that a managed node makes. Those to AWS are private ones: AWS documents
//! none of them, and its agent's source says what they are. Those to the broker are
//! signed for API Gateway, as AWS documents it.

use std::{net::IpAddr, time::SystemTime};

use http::{Request, Response, StatusCode, header};
use serde_json::{Value, json};
use zae_tunnel_core::{grant::Keys, session::Frame};
use zae_tunnel_native::{Broker, Http, Watch, WebSocket, ask_for_websocket, confirmed};
use zae_tunnel_types::{Deregistration, Reported, TunnelReport};

use crate::{
    AGENT_NAME, AGENT_VERSION, Error,
    error::words,
    recording::{End, Exchange, Recorder},
    sign::{Identity, Scope, sign},
};

/// The paths of the broker's calls: what a report is, what a device's removal of its
/// tunnel is, and what its key set is.
const REPORT: &str = "/report";
const DEREGISTER: &str = "/deregister";
const KEYS: &str = "/.well-known/jwks.json";

/// AWS's services and the brokers, or what stands in for them on this machine.
#[derive(Clone)]
pub struct Remote {
    http: Http,
    /// In place of AWS's own addresses, and the brokers'.
    address: Option<String>,
    recorder: Option<Recorder>,
}

/// A call of the Systems Manager service.
pub(crate) struct Call<'a> {
    pub(crate) region: &'a str,
    pub(crate) operation: &'a str,
    /// Nobody, for a device that is no node yet.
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

impl Remote {
    /// AWS's.
    pub fn aws() -> Result<Remote, Error> {
        Ok(Remote {
            http: Http::new(&user_agent())?,
            address: None,
            recorder: None,
        })
    }

    /// This one on a stand-in, in place of the brokers too, whose address is as
    /// `http://127.0.0.1:8080`. It is on this machine, since what goes to it is not
    /// encrypted.
    pub fn at(self, address: &str) -> Result<Remote, NotThisMachine> {
        let authority = address.strip_prefix("http://").ok_or(NotThisMachine)?;
        let authority: http::uri::Authority = authority.parse().map_err(|_| NotThisMachine)?;
        let host = authority.host().trim_matches(['[', ']']);
        match host.parse::<IpAddr>() {
            Ok(host) if host.is_loopback() => Ok(Remote {
                address: Some(format!("http://{authority}")),
                ..self
            }),
            _ => Err(NotThisMachine),
        }
    }

    /// This one, with what crosses it recorded.
    pub fn recorded(self, recorder: Recorder) -> Remote {
        Remote {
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
        let body = serde_json::to_vec(report).expect("a report is JSON");
        let answer = self.to_broker(broker, REPORT, region, identity, body);
        serde_json::from_slice(answer.await?.body())
            .map_err(|_| Error::Unexpected("a report is not answered in JSON".into()))
    }

    /// Asks a broker to remove a tunnel, as its node, and to end its sessions.
    pub(crate) async fn deregister(
        &self,
        broker: &Broker,
        region: &str,
        identity: &Identity<'_>,
        removal: &Deregistration,
    ) -> Result<(), Error> {
        let body = serde_json::to_vec(removal).expect("a removal is JSON");
        let answer = self.to_broker(broker, DEREGISTER, region, identity, body);
        answer.await.map(drop)
    }

    /// Posts to a broker, signed for its host. Only its 200 is an answer.
    async fn to_broker(
        &self,
        broker: &Broker,
        path: &str,
        region: &str,
        identity: &Identity<'_>,
        body: Vec<u8>,
    ) -> Result<Response<Vec<u8>>, Error> {
        let url = self.broker(broker, path);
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
        Ok(answer)
    }

    /// Those of `addresses`, as `broker` gives them, that are its own: each whose document
    /// lists it back, as [`confirmed`] checks it.
    pub(crate) async fn confirmed(&self, broker: &Broker, addresses: &[String]) -> Vec<String> {
        confirmed(broker.as_str(), addresses, |at, path| {
            self.document(at, path)
        })
        .await
    }

    /// What a broker's address serves at a document's path. A stand-in, in place of every
    /// address, is told which one by the host asked for.
    async fn document(&self, at: Broker, path: &str) -> Option<Vec<u8>> {
        let request = match &self.address {
            Some(address) => {
                let host = at.as_str().split_once("://").map(|(_, host)| host)?;
                Request::get(format!("{address}{path}")).header(header::HOST, host)
            }
            None => Request::get(at.join(path)),
        };
        let answer = self.exchange(whole(request, Vec::new()).ok()?).await.ok()?;
        (answer.status() == StatusCode::OK).then(|| answer.into_body())
    }

    /// The keys that a broker signs grants with now, which are no secret.
    pub(crate) async fn grant_keys(&self, broker: &Broker) -> Result<Keys, Error> {
        let request = Request::get(self.broker(broker, KEYS));
        let answer = self.exchange(whole(request, Vec::new())?).await?;
        if answer.status() != StatusCode::OK {
            return Err(refusal(&answer));
        }
        let keys = Keys::read(answer.body());
        keys.ok_or_else(|| Error::Unexpected("a broker's keys are none".into()))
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
        ask_for_websocket(&mut request);
        let exchange = self.request(&request);
        let (answer, socket) = self.http.websocket(request).await?;
        self.answered(&exchange, &answer);
        match (socket, exchange) {
            (Some(socket), Some(exchange)) => Ok(socket.watched(Box::new(exchange))),
            (Some(socket), None) => Ok(socket),
            (None, _) if answer.status() == StatusCode::SWITCHING_PROTOCOLS => {
                Err(Error::Unexpected("a channel is no WebSocket".into()))
            }
            (None, _) => Err(refusal(&answer)),
        }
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

    fn broker(&self, broker: &Broker, path: &str) -> String {
        match &self.address {
            Some(address) => format!("{address}{path}"),
            None => broker.join(path),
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

impl Watch for Exchange {
    fn sent(&self, frame: &Frame) {
        self.frame(End::Agent, frame);
    }

    fn received(&self, frame: &Frame) {
        self.frame(End::Service, frame);
    }

    fn closed(&self, by_this_end: bool) {
        Exchange::closed(
            self,
            if by_this_end {
                End::Agent
            } else {
                End::Service
            },
        );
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
