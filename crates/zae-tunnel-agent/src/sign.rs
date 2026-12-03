//! Signature Version 4, as AWS's services check it: with a role's credentials, and with
//! a managed node's own key, which is how a node asks for those credentials.

use std::time::SystemTime;

use base64::{Engine, prelude::BASE64_STANDARD};
use chrono::{DateTime, Utc};
use http::{HeaderValue, Request, header};
use ring::{digest, hmac};

use crate::NodeKey;

const ALGORITHM: &str = "AWS4-HMAC-SHA256";

/// What a signature is for.
pub struct Scope<'a> {
    pub region: &'a str,
    pub service: &'a str,
}

/// Who signs.
pub enum Identity<'a> {
    Role {
        access_key_id: &'a str,
        secret_access_key: &'a str,
        session_token: Option<&'a str>,
    },
    Node {
        instance_id: &'a str,
        key: &'a NodeKey,
    },
}

/// Signs a request with all of its headers. One that is added later is not signed.
pub fn sign(
    request: &mut Request<Vec<u8>>,
    scope: &Scope<'_>,
    now: SystemTime,
    identity: &Identity<'_>,
) {
    let time = DateTime::<Utc>::from(now).format("%Y%m%dT%H%M%SZ");
    let time = time.to_string();
    let date = &time[..8];
    let headers = request.headers_mut();
    headers.insert("x-amz-date", visible(&time));
    if let Identity::Role {
        session_token: Some(token),
        ..
    } = identity
    {
        headers.insert("x-amz-security-token", secret(token));
    }

    let mut signed: Vec<(String, String)> = Vec::new();
    for name in request.headers().keys() {
        let values = request.headers().get_all(name).iter();
        let values: Vec<_> = values.map(|value| trimmed(value.as_bytes())).collect();
        signed.push((name.to_string(), values.join(",")));
    }
    let host = request.uri().authority().map(ToString::to_string);
    signed.push(("host".into(), host.unwrap_or_default()));
    signed.sort();

    let names: Vec<_> = signed.iter().map(|(name, _)| &**name).collect();
    let names = names.join(";");
    let Scope { region, service } = scope;
    let scope = format!("{date}/{region}/{service}/aws4_request");
    let canonical = canonical(request, &signed, &names);
    let to_sign = format!("{ALGORITHM}\n{time}\n{scope}\n{}", digest_of(&canonical));

    let authorization = match identity {
        Identity::Role {
            access_key_id,
            secret_access_key,
            ..
        } => {
            let key = format!("AWS4{secret_access_key}").into_bytes();
            let parts = [date, region, service, "aws4_request"];
            let key = parts
                .iter()
                .fold(key, |key, part| authenticated(&key, part));
            let signature = hex(&authenticated(&key, &to_sign));
            format!(
                "{ALGORITHM} Credential={access_key_id}/{scope}, SignedHeaders={names}, \
                 Signature={signature}"
            )
        }
        Identity::Node { instance_id, key } => {
            let signature = BASE64_STANDARD.encode(key.sign(to_sign.as_bytes()));
            // AWS's agent says the signed headers again, with what they are.
            let values = signed.iter().filter(|(name, _)| name != "host");
            let values: Vec<_> = values.map(|(name, it)| format!("{name}={it}")).collect();
            format!(
                "{ALGORITHM} Credential={instance_id}/{scope}, SignedHeaders={names}, \
                 Signature={signature}, SignedHeaderValues={}",
                values.join(";")
            )
        }
    };
    let headers = request.headers_mut();
    headers.insert(header::AUTHORIZATION, secret(&authorization));
}

fn canonical(request: &Request<Vec<u8>>, signed: &[(String, String)], names: &str) -> String {
    // Nothing that is asked for here has an escape in it yet.
    let path = escaped(request.uri().path(), "/");
    let query = request.uri().query().unwrap_or_default();
    let mut query: Vec<_> = query
        .split('&')
        .filter(|parameter| !parameter.is_empty())
        .map(|parameter| parameter.split_once('=').unwrap_or((parameter, "")))
        .map(|(name, value)| format!("{}={}", escaped(name, ""), escaped(value, "")))
        .collect();
    query.sort();
    let headers: String = signed
        .iter()
        .map(|(name, value)| format!("{name}:{value}\n"))
        .collect();
    format!(
        "{}\n{path}\n{}\n{headers}\n{names}\n{}",
        request.method(),
        query.join("&"),
        hex(digest::digest(&digest::SHA256, request.body()).as_ref()),
    )
}

/// Every byte percent-encoded that RFC 3986 reserves, but for those in `kept`.
fn escaped(text: &str, kept: &str) -> String {
    let mut escaped = String::new();
    for byte in text.bytes() {
        match char::from(byte) {
            c if c.is_ascii_alphanumeric() || "-._~".contains(c) || kept.contains(c) => {
                escaped.push(c);
            }
            _ => escaped.push_str(&format!("%{byte:02X}")),
        }
    }
    escaped
}

/// A header's value with its spaces as one each, and none around it.
fn trimmed(value: &[u8]) -> String {
    let value = String::from_utf8_lossy(value);
    let words: Vec<_> = value.split(' ').filter(|word| !word.is_empty()).collect();
    words.join(" ")
}

fn authenticated(key: &[u8], text: &str) -> Vec<u8> {
    let key = hmac::Key::new(hmac::HMAC_SHA256, key);
    hmac::sign(&key, text.as_bytes()).as_ref().to_vec()
}

fn digest_of(text: &str) -> String {
    hex(digest::digest(&digest::SHA256, text.as_bytes()).as_ref())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn visible(text: &str) -> HeaderValue {
    // What AWS gives is ASCII. Anything else could be signed for nobody.
    HeaderValue::from_str(text).unwrap_or_else(|_| HeaderValue::from_static(""))
}

fn secret(text: &str) -> HeaderValue {
    let mut value = visible(text);
    value.set_sensitive(true);
    value
}
