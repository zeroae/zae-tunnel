//! One HTTPS request at a time, to the broker or to the authorization server.

use http::{Request, Response};
pub(crate) use zae_tunnel_native::Unreachable;
use zae_tunnel_native::WebSocket;

use crate::Error;

#[derive(Clone)]
pub(crate) struct Http(zae_tunnel_native::Http);

impl From<Unreachable> for Error {
    fn from(Unreachable(reason): Unreachable) -> Error {
        Error::BrokerUnreachable(reason)
    }
}

impl Http {
    pub(crate) fn new() -> Result<Http, Error> {
        let user_agent = concat!("zae-tunnel/", env!("CARGO_PKG_VERSION"));
        Ok(Http(zae_tunnel_native::Http::new(user_agent)?))
    }

    /// Asks for a JSON document.
    #[cfg(feature = "sign-in")]
    pub(crate) async fn get(&self, url: &str) -> Result<Vec<u8>, Unreachable> {
        let request = http::Request::get(url).body(Vec::new());
        let request = request.map_err(|error| Unreachable(format!("{url}: {error}")))?;
        let answer = self.send(request).await?;
        if answer.status() != http::StatusCode::OK {
            return Err(Unreachable(format!(
                "{url} answered {}",
                answer.status().as_u16()
            )));
        }
        Ok(answer.into_body())
    }

    /// Asks for a document, and returns the answer whatever its status: only a server
    /// that gives no answer is unreachable.
    #[cfg(feature = "sign-in")]
    pub(crate) async fn ask(&self, url: &str) -> Result<Response<Vec<u8>>, Unreachable> {
        let request = http::Request::get(url).body(Vec::new());
        let request = request.map_err(|error| Unreachable(format!("{url}: {error}")))?;
        self.exchange(request).await
    }

    /// Sends a request to a server whose answer says nothing to act on when it cannot
    /// do its part.
    #[cfg(feature = "sign-in")]
    pub(crate) async fn send(
        &self,
        request: Request<Vec<u8>>,
    ) -> Result<Response<Vec<u8>>, Unreachable> {
        let host = request.uri().authority().map(ToString::to_string);
        let answer = self.exchange(request).await?;
        let status = answer.status();
        if status.is_server_error() || status == http::StatusCode::TOO_MANY_REQUESTS {
            let host = host.unwrap_or_default();
            return Err(Unreachable(format!("{host} answered {}", status.as_u16())));
        }
        Ok(answer)
    }

    /// Sends a request, and returns the answer whatever its status.
    pub(crate) async fn exchange(
        &self,
        request: Request<Vec<u8>>,
    ) -> Result<Response<Vec<u8>>, Unreachable> {
        self.0.exchange(request).await
    }

    /// Asks for a WebSocket, as [`zae_tunnel_native::Http::websocket`] does.
    pub(crate) async fn websocket(
        &self,
        request: Request<Vec<u8>>,
    ) -> Result<(Response<Vec<u8>>, Option<WebSocket>), Unreachable> {
        self.0.websocket(request).await
    }
}
