//! PROTOTYPE, throwaway. Sans-I/O client side of an SSM `Port` session:
//! bytes in, bytes and events out. No sockets, no clock, no randomness, no threads.
//! The host passes `now_ms` and a random seed; it owns the WebSocket.
pub mod inner_ws;
pub mod proto;
pub mod smux;
pub use proto::{Event, Session};
pub mod demo;
