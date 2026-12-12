//! What the native client and the agent share of the machine they run on: files that
//! only their user can read, HTTPS with the system's certificates and proxies, the
//! broker's URL that they are given and which of its addresses are its own, and the
//! driver that carries a core's session over a WebSocket with the machine's clock and
//! randomness.

#[cfg(feature = "broker")]
mod broker;
#[cfg(feature = "driver")]
mod carry;
#[cfg(feature = "confirm")]
mod confirm;
#[cfg(feature = "driver")]
mod connection;
#[cfg(feature = "driver")]
pub mod driver;
#[cfg(feature = "files")]
pub mod files;
#[cfg(feature = "http")]
mod https;
#[cfg(feature = "driver")]
pub mod plain;
#[cfg(feature = "driver")]
mod websocket;

#[cfg(feature = "broker")]
pub use broker::{Broker, NotABroker, is_this_machine};
#[cfg(feature = "driver")]
pub use carry::carry;
#[cfg(feature = "confirm")]
pub use confirm::{CONFIRMING, DOCUMENT, RESOURCE, confirmed};
#[cfg(feature = "driver")]
pub use connection::{Connection, LastChannel, NotReopened, Reconnects, Reopened};
#[cfg(feature = "http")]
pub use https::{Http, Unreachable};
#[cfg(feature = "driver")]
pub use websocket::{Incoming, Turn, Watch, WebSocket, ask_for_websocket};
#[cfg(feature = "driver")]
pub use zae_tunnel_core::session::Frame;
