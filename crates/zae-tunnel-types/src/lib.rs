//! What the broker records of a tunnel and what it hands to the others, in the one
//! form that every side reads. There is no I/O here, and nothing of AWS's SDK, so
//! the core, the agent, the client and the broker can all hold it.

mod code;
mod mapping;
mod name;
mod record;
mod report;
mod session;
mod tunnel;

pub use code::{NotACode, RegistrationCode};
pub use mapping::{
    Host, LocalTarget, Mapping, MappingName, Mappings, MappingsError, NotAHost, NotAMappingName,
    NotATarget,
};
pub use name::{NotAName, TunnelName};
pub use record::{
    CountedCode, CountedSession, Kept, Key, Owner, SessionCounts, SessionRecord, TunnelRecord,
};
pub use report::{Reported, TunnelReport};
pub use session::{
    FurtherGrant, GrantRequest, KnownSession, ResumedSession, SessionId, SessionRequest,
    StartedSession, Target,
};
pub use tunnel::{Deregistration, Removal, Tunnel, TunnelId};
pub use zae_tunnel_grant::{Protocol, PublicKey};
