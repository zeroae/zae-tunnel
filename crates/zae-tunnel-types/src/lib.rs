//! What the broker records of a tunnel and what it hands to the others, in the one
//! form that every side reads. There is no I/O here, and nothing of AWS's SDK, so
//! the core, the agent, the client and the broker can all hold it.

mod asked;
mod code;
mod entra;
mod name;
mod oidc;
mod record;
mod report;
mod service;
mod session;
mod tunnel;

pub use asked::{Answer, Answered, Asked, AskedOf, Change, Refused, ServiceRequest};
pub use code::{NotACode, RegistrationCode};
pub use entra::Entra;
pub use name::{NotAName, TunnelName};
pub use oidc::OidcClaims;
pub use record::{
    CountedCode, CountedSession, Kept, Key, Owner, SessionCounts, SessionRecord, TunnelRecord,
};
pub use report::{Reported, TunnelReport};
pub use service::{
    Added, Host, LocalTarget, NotAHost, NotAServiceName, NotATarget, Service, ServiceName,
    Services, ServicesError,
};
pub use session::{
    FurtherGrant, GrantRequest, KnownSession, ResumedSession, SessionId, SessionRequest,
    StartedSession, Target,
};
pub use tunnel::{Deregistration, Removal, Tunnel, TunnelId};
pub use zae_tunnel_grant::{Protocol, PublicKey};
