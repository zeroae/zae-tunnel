//! What the native client and the agent share of the machine they run on: files that
//! only their user can read, HTTPS with the system's certificates and proxies, and the
//! broker's URL that they are given.

#[cfg(feature = "broker")]
mod broker;
#[cfg(feature = "files")]
pub mod files;
#[cfg(feature = "http")]
mod https;

#[cfg(feature = "broker")]
pub use broker::{Broker, NotABroker, is_this_machine};
#[cfg(feature = "http")]
pub use https::{Http, Unreachable};
