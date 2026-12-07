//! What goes wrong between the handler and AWS, and what stands in for a part of AWS.

use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};

use aws_smithy_runtime_api::{
    client::{
        http::{
            HttpClient, HttpConnector, HttpConnectorFuture, HttpConnectorSettings,
            SharedHttpClient, SharedHttpConnector,
        },
        orchestrator::{HttpRequest, HttpResponse},
        runtime_components::RuntimeComponents,
    },
    http::StatusCode,
};
use aws_smithy_types::body::SdkBody;
use serde_json::{Value, json};
use tokio::sync::Notify;

/// What becomes of a call.
#[derive(Clone, Copy, Debug)]
pub enum Fault {
    /// AWS refuses it, and says why.
    Refused,
    /// AWS does not let the broker make it, and says so.
    Denied,
    /// It reaches AWS, and nothing comes back.
    NoAnswer,
    /// The first time it reaches AWS, and what comes back is lost.
    LostOnce,
    /// It reaches AWS, and what comes back is lost, however often it is made again.
    Lost,
    /// AWS answers that it was asked too often, which AWS's emulator never does.
    Throttled,
    /// The same, the first time.
    ThrottledOnce,
    /// Nothing, but `reached` is told of it.
    None,
    /// The first time it waits for `release` before it goes on, and `reached` is told
    /// of it.
    HeldOnce,
}

/// What AWS says when it refuses a call. None of it is the caller's to read.
pub const SECRET: &str = "arn:aws:iam::111122223333:role/a-role, not authorized";

/// The faults of the calls that have one, by the call's name as `name` gives it. Every other call goes
/// on to AWS.
#[derive(Clone, Debug)]
pub struct Faults {
    aws: SharedHttpClient,
    faults: Arc<Mutex<HashMap<&'static str, Fault>>>,
    reached: Arc<Notify>,
    released: Arc<Notify>,
    nodes: Arc<Mutex<HashMap<String, Option<String>>>>,
    lost: Arc<Mutex<HashSet<String>>>,
    pinged: Arc<Mutex<HashMap<String, SystemTime>>>,
    deregistered: Arc<Mutex<Vec<String>>>,
}

impl Faults {
    pub fn in_front_of(aws: impl HttpClient + 'static) -> Faults {
        Faults {
            aws: SharedHttpClient::new(aws),
            faults: Arc::default(),
            reached: Arc::default(),
            released: Arc::default(),
            nodes: Arc::default(),
            lost: Arc::default(),
            pinged: Arc::default(),
            deregistered: Arc::default(),
        }
    }

    /// The listed nodes that were deregistered, in their order.
    pub fn deregistered(&self) -> Vec<String> {
        self.deregistered.lock().unwrap().clone()
    }

    /// Lists a managed node, with the activation it registered with. The emulator lets
    /// nothing register, so the listing of nodes is this one's alone, and so is
    /// deregistering one.
    pub fn list_node(&self, node: &str, activation: Option<&str>) {
        let activation = activation.map(str::to_owned);
        self.nodes
            .lock()
            .unwrap()
            .insert(node.to_owned(), activation);
    }

    /// Lists a managed node as AWS does once its agent stopped: `ConnectionLost`, as
    /// `docs/research/2026-12-04-aws-session-behaviour.md` has it (fact 11).
    pub fn lose_node(&self, node: &str) {
        self.lost.lock().unwrap().insert(node.to_owned());
    }

    /// Lists a managed node with the time its agent last pinged as `LastPingDateTime`,
    /// which AWS moves to each of the agent's heartbeats and leaves at the last once the
    /// agent stops (`docs/research/2026-12-04-aws-session-behaviour.md`, fact 11). A node
    /// never pinged here is listed with none.
    pub fn ping_node(&self, node: &str, at: SystemTime) {
        self.pinged.lock().unwrap().insert(node.to_owned(), at);
    }

    /// Waits for a call that gets no answer, is held, or has no fault, to get there.
    pub async fn reached(&self) {
        self.reached.notified().await;
    }

    pub fn set(&self, call: &'static str, fault: Fault) {
        self.faults.lock().unwrap().insert(call, fault);
    }

    /// Lets the call go on that is held.
    pub fn release(&self) {
        self.released.notify_one();
    }

    pub fn clear(&self) {
        self.faults.lock().unwrap().clear();
    }
}

/// The call's name, and after an `UpdateItem` the first word of what it changes: `SET`,
/// `ADD` or `DELETE`.
pub fn name(request: &HttpRequest) -> String {
    let target = request.headers().get("x-amz-target").unwrap_or_default();
    let call = target.rsplit('.').next().unwrap_or_default();
    let body = request.body().bytes().unwrap_or_default();
    let body: Value = serde_json::from_slice(body).unwrap_or_default();
    let change = body["UpdateExpression"].as_str().unwrap_or_default();
    let change = change.split(' ').next().unwrap_or_default();
    format!("{call} {change}").trim_end().to_owned()
}

impl HttpClient for Faults {
    fn http_connector(
        &self,
        settings: &HttpConnectorSettings,
        components: &RuntimeComponents,
    ) -> SharedHttpConnector {
        SharedHttpConnector::new(Connector {
            aws: self.aws.http_connector(settings, components),
            faults: Arc::clone(&self.faults),
            reached: Arc::clone(&self.reached),
            released: Arc::clone(&self.released),
            nodes: Arc::clone(&self.nodes),
            lost: Arc::clone(&self.lost),
            pinged: Arc::clone(&self.pinged),
            deregistered: Arc::clone(&self.deregistered),
        })
    }
}

#[derive(Debug)]
struct Connector {
    aws: SharedHttpConnector,
    faults: Arc<Mutex<HashMap<&'static str, Fault>>>,
    reached: Arc<Notify>,
    released: Arc<Notify>,
    nodes: Arc<Mutex<HashMap<String, Option<String>>>>,
    lost: Arc<Mutex<HashSet<String>>>,
    pinged: Arc<Mutex<HashMap<String, SystemTime>>>,
    deregistered: Arc<Mutex<Vec<String>>>,
}

impl Connector {
    /// What AWS answers of its managed nodes, asked for by their ids or by the
    /// activations they registered with.
    fn list(&self, request: &HttpRequest) -> HttpResponse {
        let body = request.body().bytes().unwrap_or_default();
        let body: Value = serde_json::from_slice(body).unwrap();
        let [filter] = &body["Filters"].as_array().unwrap()[..] else {
            panic!("{body}");
        };
        let values = filter["Values"].as_array().unwrap();
        let values: Vec<_> = values.iter().map(|it| it.as_str().unwrap()).collect();
        // AWS's model of the call: a filter has 1 to 100 values.
        assert!((1..=100).contains(&values.len()), "{} values", values.len());
        let nodes = self.nodes.lock().unwrap();
        let lost = self.lost.lock().unwrap();
        let pinged = self.pinged.lock().unwrap();
        let listed = nodes
            .iter()
            .filter(|(id, activation)| match filter["Key"].as_str() {
                Some("InstanceIds") => values.contains(&id.as_str()),
                Some("ActivationIds") => activation.as_deref().is_some_and(|a| values.contains(&a)),
                _ => panic!("{body}"),
            });
        let listed = listed.map(|(id, activation)| {
            let mut node = json!({
                "InstanceId": id,
                "PingStatus": if lost.contains(id) { "ConnectionLost" } else { "Online" },
                "ResourceType": "ManagedInstance",
            });
            if let Some(activation) = activation {
                node["ActivationId"] = json!(activation);
            }
            if let Some(at) = pinged.get(id) {
                // As AWS's JSON gives a time: seconds since the epoch.
                let at = at.duration_since(UNIX_EPOCH).unwrap().as_secs_f64();
                node["LastPingDateTime"] = json!(at);
            }
            node
        });
        let listed: Vec<_> = listed.collect();
        let body = json!({"InstanceInformationList": listed}).to_string();
        HttpResponse::new(StatusCode::try_from(200).unwrap(), SdkBody::from(body))
    }

    /// Deregisters a listed node, as AWS does, and answers as AWS does one that is not.
    fn deregister(&self, request: &HttpRequest) -> HttpResponse {
        let body = request.body().bytes().unwrap_or_default();
        let body: Value = serde_json::from_slice(body).unwrap();
        let node = body["InstanceId"].as_str().unwrap();
        if self.nodes.lock().unwrap().remove(node).is_none() {
            let body = json!({"__type": "InvalidInstanceId", "message": "no such node"});
            let status = StatusCode::try_from(400).unwrap();
            return HttpResponse::new(status, SdkBody::from(body.to_string()));
        }
        self.deregistered.lock().unwrap().push(node.to_owned());
        HttpResponse::new(StatusCode::try_from(200).unwrap(), SdkBody::from("{}"))
    }
}

impl HttpConnector for Connector {
    fn call(&self, request: HttpRequest) -> HttpConnectorFuture {
        let name = name(&request);
        let mut faults = self.faults.lock().unwrap();
        match faults.get(&*name) {
            None if name == "DescribeInstanceInformation" => {
                HttpConnectorFuture::ready(Ok(self.list(&request)))
            }
            None if name == "DeregisterManagedInstance" => {
                HttpConnectorFuture::ready(Ok(self.deregister(&request)))
            }
            None => self.aws.call(request),
            Some(fault @ (Fault::Refused | Fault::Denied)) => {
                let code = match fault {
                    Fault::Denied => "AccessDeniedException",
                    _ => "ValidationException",
                };
                let body = format!(r#"{{"__type":"{code}","message":"{SECRET}"}}"#);
                let status = StatusCode::try_from(400).unwrap();
                let answer = HttpResponse::new(status, SdkBody::from(body));
                HttpConnectorFuture::ready(Ok(answer))
            }
            Some(fault @ (Fault::Throttled | Fault::ThrottledOnce)) => {
                if let Fault::ThrottledOnce = fault {
                    faults.remove(&*name);
                }
                let body = r#"{"__type":"ThrottlingException","message":"Rate exceeded"}"#;
                let status = StatusCode::try_from(400).unwrap();
                let answer = HttpResponse::new(status, SdkBody::from(body));
                HttpConnectorFuture::ready(Ok(answer))
            }
            Some(Fault::None) => {
                self.reached.notify_one();
                self.aws.call(request)
            }
            Some(Fault::HeldOnce) => {
                faults.remove(&*name);
                let aws = self.aws.clone();
                let released = Arc::clone(&self.released);
                self.reached.notify_one();
                HttpConnectorFuture::new(async move {
                    released.notified().await;
                    aws.call(request).await
                })
            }
            Some(fault @ (Fault::LostOnce | Fault::Lost)) => {
                if let Fault::LostOnce = fault {
                    faults.remove(&*name);
                }
                let call = self.aws.call(request);
                HttpConnectorFuture::new(async move {
                    let _ = call.await;
                    let status = StatusCode::try_from(500).unwrap();
                    Ok(HttpResponse::new(status, SdkBody::empty()))
                })
            }
            Some(Fault::NoAnswer) => {
                let call = self.aws.call(request);
                let reached = Arc::clone(&self.reached);
                HttpConnectorFuture::new(async move {
                    let _ = call.await;
                    reached.notify_one();
                    std::future::pending().await
                })
            }
        }
    }
}
