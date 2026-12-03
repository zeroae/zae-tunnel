use http::{HeaderMap, HeaderName, HeaderValue, Method, Request, StatusCode, header};
use httparse::Status;

use crate::{Error, input::Input};

const MAX_HEADERS: usize = 256;

/// The head of a response.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Response {
    pub status: StatusCode,
    /// The words beside the status, often empty.
    pub reason: String,
    pub headers: HeaderMap,
}

/// The headers the crate writes itself, because they say how a message is
/// framed.
const OURS: [HeaderName; 5] = [
    header::CONNECTION,
    header::CONTENT_LENGTH,
    header::EXPECT,
    header::TRANSFER_ENCODING,
    header::UPGRADE,
];

/// A request's head, with the crate's own headers as lines.
pub(crate) fn write(request: &Request<()>, ours: &str) -> Result<Vec<u8>, Error> {
    if request.method() == Method::CONNECT {
        return Err(Error::Invalid("a CONNECT request"));
    }
    if OURS.iter().any(|name| request.headers().contains_key(name)) {
        return Err(Error::Invalid("a header that frames the request"));
    }
    let uri = request.uri();
    let path = uri.path_and_query().ok_or(Error::Invalid("no path"))?;
    let mut hosts = request.headers().get_all(header::HOST).iter();
    let host = match (hosts.next(), uri.authority()) {
        (Some(host), _) => host.as_bytes(),
        (None, Some(host)) if !host.as_str().contains('@') => host.as_str().as_bytes(),
        _ => return Err(Error::Invalid("no plain host")),
    };
    if hosts.next().is_some() {
        return Err(Error::Invalid("two hosts"));
    }
    let mut head = Vec::new();
    let mut add = |parts: &[&[u8]]| parts.iter().for_each(|part| head.extend_from_slice(part));
    let method = request.method().as_str();
    add(&[format!("{method} {path} HTTP/1.1\r\nhost: ").as_bytes()]);
    add(&[host, b"\r\n", ours.as_bytes()]);
    for (name, value) in request.headers() {
        if name != header::HOST {
            add(&[name.as_ref(), b": ", value.as_bytes(), b"\r\n"]);
        }
    }
    add(&[b"\r\n"]);
    Ok(head)
}

/// The final response's head, once all of it is here.
pub(crate) fn read(input: &mut Input) -> Result<Option<Response>, Error> {
    loop {
        let response = read_one(input)?;
        let interim = response.as_ref().is_some_and(|response| {
            response.status.is_informational() && response.status != StatusCode::SWITCHING_PROTOCOLS
        });
        if !interim {
            return Ok(response);
        }
    }
}

/// Checks the headers after the last chunk, which nothing reads.
pub(crate) fn check_trailers(trailers: &[u8]) -> Result<(), Error> {
    let mut headers = [httparse::EMPTY_HEADER; MAX_HEADERS];
    match httparse::parse_headers(trailers, &mut headers) {
        Ok(Status::Complete((count, _))) if count == trailers.len() => Ok(()),
        _ => Err(Error::Malformed("malformed trailers")),
    }
}

fn read_one(input: &mut Input) -> Result<Option<Response>, Error> {
    let Some(head) = input.take_section("a response head")? else {
        return Ok(None);
    };
    const MALFORMED: Error = Error::Malformed("a malformed response head");
    let mut headers = [httparse::EMPTY_HEADER; MAX_HEADERS];
    let mut response = httparse::Response::new(&mut headers);
    if response.parse(&head).ok() != Some(Status::Complete(head.len())) {
        return Err(MALFORMED);
    }
    // HTTP/1.0 has neither chunks nor upgrades.
    let encoded = |header: &httparse::Header| header.name.eq_ignore_ascii_case("transfer-encoding");
    let newer = response.code == Some(101) || response.headers.iter().any(encoded);
    if response.version == Some(0) && newer {
        return Err(MALFORMED);
    }
    let mut map = HeaderMap::new();
    for header in response.headers {
        let name = HeaderName::from_bytes(header.name.as_bytes()).map_err(|_| MALFORMED)?;
        let value = HeaderValue::from_bytes(header.value).map_err(|_| MALFORMED)?;
        map.try_append(name, value).map_err(|_| MALFORMED)?;
    }
    let status = response
        .code
        .and_then(|code| StatusCode::from_u16(code).ok());
    Ok(Some(Response {
        status: status.ok_or(MALFORMED)?,
        reason: response.reason.unwrap_or_default().to_owned(),
        headers: map,
    }))
}
