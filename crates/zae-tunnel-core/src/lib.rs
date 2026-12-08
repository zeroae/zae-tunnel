//! The core: the protocol library with no I/O that every client and the agent
//! are built on (ADR 0004).

pub mod arrival;
pub mod backoff;
mod clock;
pub mod control;
pub mod session;
pub mod tunnel;
pub mod yamux;

pub use backoff::Backoff;
pub use clock::{UnixMillis, WrongClock};
pub use zae_tunnel_grant as grant;

/// The version of zae-tunnel this core was built as. One version covers every
/// crate and package.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
