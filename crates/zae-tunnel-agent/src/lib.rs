//! The agent: what makes a box the managed node of each of its tunnels, with AWS's
//! session service, and keeps it there. It is the driver around a core in the agent's
//! role (ADR 0004).
//!
//! [`register`] registers a tunnel with a registration code, and keeps it among the
//! person's [`Tunnels`], and [`unregister`] removes one through its broker. [`run`] runs
//! all of those, in one process, and reports each to its broker, with its mappings, until
//! the broker says that the tunnel's owner removed it. Those are the box's [`OwnList`],
//! which nothing but a person at the box changes. A tunnel's [`Server`] serves its sessions, and lets in
//! none but the holder of a valid grant of its broker's, or a plain session to a mapping
//! that the box turned [plain access](OwnList#plain-access) on for. The box's
//! [`Configuration`] is what else its person sets, as the most that a session sends. A
//! [`Service`] is AWS's, or what stands in for it in a test.

mod agent;
mod clock;
mod configuration;
mod error;
mod key;
mod mappings;
mod node;
mod plain;
pub mod recording;
mod register;
mod server;
mod service;
pub mod sign;
mod tunnel;
mod tunnels;
mod unregister;
mod version;

pub use agent::{Event, Lock, Report, Settings, run};
pub use configuration::Configuration;
pub use error::Error;
pub use key::{NodeKey, NotAKey};
pub use mappings::{OwnList, OwnListError};
pub use register::{RegisterError, register};
pub use server::{Server, Started};
pub use service::{NotThisMachine, Service};
pub use tunnels::{FindError, Kept, Registration, Tunnels};
pub use unregister::{UnregisterError, Unregistered, unregister};
pub use version::{AGENT_NAME, AGENT_VERSION};
