//! How a WebSocket opens (RFC 6455, section 4).

use data_encoding::BASE64;
use http::{HeaderMap, HeaderName, Method, Request, StatusCode, header};
use sha1::{Digest, Sha1};

use crate::{Error, Response, head};

/// The headers of a request that the handshake writes.
const OURS: [HeaderName; 4] = [
    header::SEC_WEBSOCKET_EXTENSIONS,
    header::SEC_WEBSOCKET_KEY,
    header::SEC_WEBSOCKET_PROTOCOL,
    header::SEC_WEBSOCKET_VERSION,
];

/// What the peer must answer.
pub(crate) struct Handshake {
    accept: String,
    protocols: Vec<String>,
}

/// A request for a WebSocket and what must come back for it.
pub(crate) fn write(
    request: &Request<()>,
    protocols: &[&str],
    random: &mut impl FnMut(&mut [u8]),
) -> Result<(Vec<u8>, Handshake), Error> {
    if request.method() != Method::GET {
        return Err(Error::Invalid("a WebSocket opened with no GET"));
    }
    if OURS.iter().any(|name| request.headers().contains_key(name)) {
        return Err(Error::Invalid("a header of the WebSocket handshake"));
    }
    for (index, protocol) in protocols.iter().enumerate() {
        // A subprotocol is a token, as a header's name is.
        if HeaderName::from_bytes(protocol.as_bytes()).is_err()
            || protocols[..index].contains(protocol)
        {
            return Err(Error::Invalid("subprotocols that are not distinct tokens"));
        }
    }
    let mut key = [0; 16];
    random(&mut key);
    let key = BASE64.encode(&key);
    let mut ours = format!(
        "connection: upgrade\r\nupgrade: websocket\r\n\
         sec-websocket-version: 13\r\nsec-websocket-key: {key}\r\n"
    );
    if !protocols.is_empty() {
        ours += &format!("sec-websocket-protocol: {}\r\n", protocols.join(", "));
    }
    let head = head::write(request, &ours)?;
    let handshake = Handshake {
        accept: accept(&key),
        protocols: protocols.iter().map(|&protocol| protocol.into()).collect(),
    };
    Ok((head, handshake))
}

/// The answer that proves the peer read the key.
fn accept(key: &str) -> String {
    let answer = Sha1::new()
        .chain_update(key)
        .chain_update("258EAFA5-E914-47DA-95CA-C5AB0DC85B11")
        .finalize();
    BASE64.encode(&answer)
}

impl Handshake {
    /// Checks the peer's answer and gives the subprotocol it picked.
    pub(crate) fn check(&self, response: Response) -> Result<Option<String>, Error> {
        if response.status != StatusCode::SWITCHING_PROTOCOLS {
            return Err(Error::NotUpgraded(Box::new(response)));
        }
        let headers = &response.headers;
        if !has_token(headers, header::UPGRADE, "websocket")
            || !has_token(headers, header::CONNECTION, "upgrade")
        {
            return Err(Error::Malformed("an upgrade to something else"));
        }
        if only(headers, header::SEC_WEBSOCKET_ACCEPT)? != Some(&self.accept) {
            return Err(Error::Malformed("no answer to the key"));
        }
        if headers.contains_key(header::SEC_WEBSOCKET_EXTENSIONS) {
            return Err(Error::Malformed("an extension nobody asked for"));
        }
        let protocol = only(headers, header::SEC_WEBSOCKET_PROTOCOL)?;
        let asked = match protocol {
            Some(protocol) => self.protocols.iter().any(|asked| asked == protocol),
            None => self.protocols.is_empty(),
        };
        if !asked {
            return Err(Error::Malformed("no subprotocol that was asked for"));
        }
        Ok(protocol.map(str::to_owned))
    }
}

/// Whether a header that lists tokens has this one, in any case.
fn has_token(headers: &HeaderMap, name: HeaderName, token: &str) -> bool {
    let values = headers.get_all(name);
    let mut items = values
        .iter()
        .flat_map(|value| value.as_bytes().split(|byte| *byte == b','));
    items.any(|item| item.trim_ascii().eq_ignore_ascii_case(token.as_bytes()))
}

/// The value of a header that may come once.
fn only(headers: &HeaderMap, name: HeaderName) -> Result<Option<&str>, Error> {
    const MALFORMED: Error = Error::Malformed("a malformed WebSocket header");
    let mut values = headers.get_all(name).iter();
    let Some(value) = values.next() else {
        return Ok(None);
    };
    if values.next().is_some() {
        return Err(MALFORMED);
    }
    Ok(Some(value.to_str().map_err(|_| MALFORMED)?))
}
