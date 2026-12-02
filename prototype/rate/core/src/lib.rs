//! RATE PROTOTYPE: copy of prototype/wasm-core core with resend, a bound on unacknowledged data, configurable payload size.
pub mod proto;
pub mod smux;
pub use proto::{Event, Session};
