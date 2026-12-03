//! A broker's URL.

use url::{Host, Url};

use crate::Error;

/// The address of a broker: an origin.
#[derive(Clone)]
pub(crate) struct Broker(Url);

impl Broker {
    pub(crate) fn parse(text: &str) -> Result<Broker, Error> {
        let wrong =
            |why| Error::BrokerUnreachable(format!("{text:?} is not a broker's URL: {why}"));
        let url = Url::parse(text).map_err(|error| wrong(error.to_string()))?;
        if url.scheme() != "https" && !is_this_machine(&url) {
            return Err(wrong("it does not start with https://".into()));
        }
        // What is left out is a path, a query, a fragment and a person's name.
        if format!("{}/", url.origin().ascii_serialization()) != url.as_str() {
            return Err(wrong("it has more than a host and a port".into()));
        }
        Ok(Broker(url))
    }

    /// The URL, as every form of it is written.
    pub(crate) fn as_str(&self) -> &str {
        self.0.as_str().trim_end_matches('/')
    }

    /// The URL of a path, which starts with `/`.
    #[cfg(feature = "sign-in")]
    pub(crate) fn join(&self, path: &str) -> String {
        format!("{}{path}", self.as_str())
    }

    /// Whether the broker is on this machine, reached without TLS.
    #[cfg(feature = "sign-in")]
    pub(crate) fn is_this_machine(&self) -> bool {
        is_this_machine(&self.0)
    }
}

/// Whether the URL is plain `http` to an address of this machine. A name is not
/// enough, since a name can lead elsewhere.
pub(crate) fn is_this_machine(url: &Url) -> bool {
    url.scheme() == "http"
        && match url.host() {
            Some(Host::Ipv4(address)) => address.is_loopback(),
            Some(Host::Ipv6(address)) => address.is_loopback(),
            Some(Host::Domain(_)) | None => false,
        }
}
