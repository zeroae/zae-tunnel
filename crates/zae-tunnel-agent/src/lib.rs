//! The agent: what makes a device the managed node of each of its tunnels, with AWS's
//! session service, and keeps it there. It is the driver around a core in the agent's
//! role (ADR-0001-004).
//!
//! [`register`] registers a tunnel with a registration code, and keeps it among the
//! person's [`Tunnels`], and [`unregister`] removes one through its broker. [`run`] runs
//! all of those, in one process, and reports each to its broker, with its services, until
//! the broker says that the tunnel's owner removed it. Those are the device's [`OwnList`],
//! which nothing but a person at the device changes, but for what the tunnel's owner asks
//! from elsewhere through its broker and the device takes, by [`answer`]: a service to a
//! target that a person at the device allowed, and another such target or its removal for a
//! service that was added so. A tunnel's [`Server`] serves its sessions, and lets in
//! none but the holder of a valid grant of its broker's, or a plain session to a service
//! that the device turned [plain access](OwnList#plain-access) on for, in a session whose
//! encryption protocol the tunnel's [`Encryption`] accepts. The device's
//! [`Configuration`] is what else its person sets, as the most that a session sends, and
//! [`Serving`] is what the agent serves at each look. A
//! [`Remote`] is AWS's, or what stands in for it in a test.

mod agent;
mod asked;
mod clock;
mod configuration;
mod encryption;
mod error;
mod key;
mod node;
mod plain;
pub mod recording;
mod register;
mod remote;
mod server;
mod services;
mod serving;
pub mod sign;
mod tunnel;
mod tunnels;
mod unregister;
mod version;

// The tests in `tests/` stand in for AWS and a device with these, and so does a test here
// that replaces what the system gives. They name this crate as those tests do.
#[cfg(test)]
extern crate self as zae_tunnel_agent;
#[cfg(test)]
#[path = "../tests/devices/mod.rs"]
mod devices;
#[cfg(test)]
#[path = "../tests/replay/mod.rs"]
mod replay;

pub use agent::{Event, Lock, Report, Settings, run};
pub use asked::answer;
pub use configuration::Configuration;
pub use encryption::Encryption;
pub use error::Error;
pub use key::{NodeKey, NotAKey};
pub use register::{RegisterError, register};
pub use remote::{NotThisMachine, Remote};
pub use server::{Server, Started};
pub use services::{Disallowed, OwnList, OwnListError};
pub use serving::{Served, Serving};
pub use tunnels::{FindError, Kept, Registration, Tunnels};
pub use unregister::{UnregisterError, Unregistered, unregister};
pub use version::{AGENT_NAME, AGENT_VERSION};
