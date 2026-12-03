//! What the broker records of a tunnel and what it hands to the others, in the one
//! form that every side reads. There is no I/O here, and nothing of AWS's SDK, so
//! the core, the agent, the client and the broker can all hold it.

mod code;
mod name;
mod record;
mod tunnel;

pub use code::{NotACode, RegistrationCode};
pub use name::{NotAName, TunnelName};
pub use record::{CountedCode, Kept, Key, Owner, TunnelRecord};
pub use tunnel::{Mapping, Tunnel, TunnelId};
