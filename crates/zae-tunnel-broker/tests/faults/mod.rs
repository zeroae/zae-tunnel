//! What goes wrong between the handler and AWS.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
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
use serde_json::Value;
use tokio::sync::Notify;

/// What becomes of a call.
#[derive(Clone, Copy, Debug)]
pub enum Fault {
    /// AWS refuses it, and says why.
    Refused,
    /// It reaches AWS, and nothing comes back.
    NoAnswer,
    /// The first time it reaches AWS, and what comes back is lost.
    LostOnce,
    /// It reaches AWS, and what comes back is lost, however often it is made again.
    Lost,
    /// Nothing, but `reached` is told of it.
    None,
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
}

impl Faults {
    pub fn in_front_of(aws: impl HttpClient + 'static) -> Faults {
        Faults {
            aws: SharedHttpClient::new(aws),
            faults: Arc::default(),
            reached: Arc::default(),
        }
    }

    /// Waits for a call that gets no answer, or has no fault, to reach AWS.
    pub async fn reached(&self) {
        self.reached.notified().await;
    }

    pub fn set(&self, call: &'static str, fault: Fault) {
        self.faults.lock().unwrap().insert(call, fault);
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
        })
    }
}

#[derive(Debug)]
struct Connector {
    aws: SharedHttpConnector,
    faults: Arc<Mutex<HashMap<&'static str, Fault>>>,
    reached: Arc<Notify>,
}

impl HttpConnector for Connector {
    fn call(&self, request: HttpRequest) -> HttpConnectorFuture {
        let name = name(&request);
        let mut faults = self.faults.lock().unwrap();
        match faults.get(&*name) {
            None => self.aws.call(request),
            Some(Fault::Refused) => {
                let body = format!(r#"{{"__type":"ValidationException","message":"{SECRET}"}}"#);
                let status = StatusCode::try_from(400).unwrap();
                let answer = HttpResponse::new(status, SdkBody::from(body));
                HttpConnectorFuture::ready(Ok(answer))
            }
            Some(Fault::None) => {
                self.reached.notify_one();
                self.aws.call(request)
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
