//! What the native client and the agent share of the machine they run on: files that
//! only their user can read, and HTTPS with the system's certificates and proxies.

#[cfg(feature = "files")]
pub mod files;
#[cfg(feature = "http")]
mod https;

#[cfg(feature = "http")]
pub use https::{Http, Unreachable};
