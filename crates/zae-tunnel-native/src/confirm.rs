//! Which of the addresses that a broker says are its own are its own. Any broker can say
//! that any address is its own, so an address is the broker's only where the document
//! served at that address lists the broker back (spec #151, decision 11, as #160 narrows
//! it). A sign-in keeps a broker's addresses by it, and so does the agent of a device, at
//! registration and when it reports (#184).
//!
//! The document is read at the standard path first, RFC 9728's, where the addresses are
//! in `zae_tunnel`, and at release 0.1.0's path only where the standard path gives none:
//! a broker of an issuer outside the deployment serves nothing at the old path, and one of
//! release 0.1.x nothing at the new (spec #360, decisions 49 and 57). Nothing else of
//! either document is read.

use std::{future::Future, time::Duration};

use futures_util::future::join_all;
use serde_json::Value;
use url::Url;

use crate::Broker;

/// How long the discovery document at an address may take to be read. The addresses are
/// read side by side, so an address that takes a connection and never answers holds up
/// what waits on the check by this much, and not by the time any other request may take:
/// a sign-in, and each renewal of one, which a command makes before it asks the broker
/// anything; and a device's registration, and each report whose answer names addresses
/// that differ from the last.
pub const CONFIRMING: Duration = Duration::from_secs(3);

/// Where a broker of release 0.1.x serves its discovery document, at each of its addresses.
/// A broker at the construct's own pool serves it still, beside [`RESOURCE`].
pub const DOCUMENT: &str = "/.well-known/zae-tunnel";

/// Where a broker serves its discovery document by the standards, RFC 9728's, at each of
/// its addresses (spec #360, decision 3).
pub const RESOURCE: &str = "/.well-known/oauth-protected-resource";

/// Those of `addresses` that are `broker`'s: its own URL, which is not read, and each
/// whose document lists `broker` among its addresses. `read` gives what an address serves
/// at a path with `200`, or none where it serves nothing so; it is the caller's, so that
/// the document is the address's own (a redirect is not followed) and a stand-in can serve
/// it. An address is read at [`RESOURCE`], and at [`DOCUMENT`] only where that is no
/// document: none, or not a JSON object that holds `resource`. One whose document is none
/// at either, is not read within [`CONFIRMING`], or does not list `broker`, is left out,
/// and nothing fails.
pub async fn confirmed<R, F>(broker: &str, addresses: &[String], read: R) -> Vec<String>
where
    R: Fn(Broker, &'static str) -> F,
    F: Future<Output = Option<Vec<u8>>>,
{
    let Some(broker) = origin(broker) else {
        return Vec::new();
    };
    let (broker, read) = (&broker, &read);
    let each = addresses.iter().map(|address| async move {
        if origin(address).as_ref() == Some(broker) {
            return true;
        }
        let Ok(at) = Broker::parse(address) else {
            return false;
        };
        let listed = async {
            let served = read(at.clone(), RESOURCE).await;
            if let Some(listed) = served.and_then(|it| standard(&it)) {
                return Some(listed);
            }
            let document = read(at, DOCUMENT).await?;
            let document = serde_json::from_slice::<Value>(&document).ok()?;
            document["addresses"].as_array().cloned()
        };
        let Ok(Some(listed)) = tokio::time::timeout(CONFIRMING, listed).await else {
            return false;
        };
        lists(&listed, broker)
    });
    let confirmed = join_all(each).await;
    let kept = addresses.iter().zip(confirmed).filter(|(_, it)| *it);
    kept.map(|(address, _)| address.clone()).collect()
}

/// What a document at the standard path lists as the broker's addresses, where it is the
/// document: a JSON object that holds `resource`. One that lists none lists nothing, and
/// is no reason to read the old path.
fn standard(document: &[u8]) -> Option<Vec<Value>> {
    let document = serde_json::from_slice::<Value>(document).ok()?;
    document.get("resource")?;
    let addresses = document["zae_tunnel"]["addresses"].as_array();
    Some(addresses.cloned().unwrap_or_default())
}

/// Whether the addresses a document lists hold the broker of this origin.
fn lists(addresses: &[Value], broker: &str) -> bool {
    let mut each = addresses.iter().filter_map(Value::as_str);
    each.any(|it| origin(it).as_deref() == Some(broker))
}

/// The origin that a text is, as a broker's URL is written, where it is an origin and
/// nothing else.
fn origin(text: &str) -> Option<String> {
    let url = Url::parse(text).ok()?;
    let origin = url.origin().ascii_serialization();
    (format!("{origin}/") == url.as_str()).then_some(origin)
}
