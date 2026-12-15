//! The core: the protocol library with no I/O that every client and the agent
//! are built on (ADR-0001-004).

pub mod arrival;
pub mod backoff;
mod clock;
pub mod control;
pub mod session;
pub mod tunnel;
// Two cores joined in memory, as the tests in `tests/` join them, for a test here that
// has a core draw too little; the harness names this crate as they do.
#[cfg(test)]
#[path = "../tests/two_cores/mod.rs"]
mod two_cores;
pub mod yamux;

#[cfg(test)]
extern crate self as zae_tunnel_core;

pub use backoff::Backoff;
pub use clock::{UnixMillis, WrongClock};
pub use zae_tunnel_grant as grant;

/// The version of zae-tunnel this core was built as. One version covers every
/// crate and package.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The version of AWS's client that the session layer was last checked against, which
/// `upstream/aws-client/version.txt` pins (upstream/README.md), and which a client reports
/// as its own. The pins are in this crate, as a build reads them and a crate's archive
/// holds nothing from above its folder.
pub const AWS_CLIENT_VERSION: &str =
    include_str!("../upstream/aws-client/version.txt").trim_ascii();

/// The version of AWS's agent that the session layer was last checked against, which
/// `upstream/aws-agent/version.txt` pins, and which the agent reports as its own.
pub const AWS_AGENT_VERSION: &str = include_str!("../upstream/aws-agent/version.txt").trim_ascii();
