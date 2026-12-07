//! Which of the addresses that a broker says are its own are its own. Any broker can say
//! that any address is its own, so an address is the broker's only where the metadata
//! document served at that address lists the broker back (spec #151, decision 11, as
//! #160 narrows it). A sign-in keeps a broker's addresses by it, and so does the agent of
//! a device, at registration and when it reports (#184).

use std::{future::Future, time::Duration};

use futures_util::future::join_all;
use serde_json::Value;
use url::Url;

use crate::Broker;

/// How long the metadata document at an address may take to be read. The addresses are
/// read side by side, so an address that takes a connection and never answers holds up
/// what waits on the check by this much, and not by the time any other request may take:
/// a sign-in, and each renewal of one, which a command makes before it asks the broker
/// anything; and a device's registration, and each report whose answer names addresses
/// that differ from the last.
pub const CONFIRMING: Duration = Duration::from_secs(3);

/// Where a broker serves its metadata document, at each of its addresses.
pub const DOCUMENT: &str = "/.well-known/zae-tunnel";

/// Those of `addresses` that are `broker`'s: its own URL, and each whose metadata
/// document lists `broker` among its addresses. `read` gives the document served at an
/// address, or none where there is none to read; it is the caller's, so that the
/// document is the address's own (a redirect is not followed) and a stand-in can serve
/// it. One whose document is none, is not read within [`CONFIRMING`], or does not list
/// `broker`, is left out, and nothing fails.
pub async fn confirmed<R, F>(broker: &str, addresses: &[String], read: R) -> Vec<String>
where
    R: Fn(Broker) -> F,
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
        let Ok(Some(document)) = tokio::time::timeout(CONFIRMING, read(at)).await else {
            return false;
        };
        lists(&document, broker)
    });
    let confirmed = join_all(each).await;
    let kept = addresses.iter().zip(confirmed).filter(|(_, it)| *it);
    kept.map(|(address, _)| address.clone()).collect()
}

/// Whether a metadata document lists the broker of this origin among its addresses.
fn lists(document: &[u8], broker: &str) -> bool {
    let Ok(document) = serde_json::from_slice::<Value>(document) else {
        return false;
    };
    let Some(addresses) = document["addresses"].as_array() else {
        return false;
    };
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
