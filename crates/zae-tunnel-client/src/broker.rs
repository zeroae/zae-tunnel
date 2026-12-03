//! A broker's URL.

pub(crate) use zae_tunnel_native::Broker;
use zae_tunnel_native::NotABroker;
#[cfg(feature = "sign-in")]
pub(crate) use zae_tunnel_native::is_this_machine;

use crate::Error;

impl From<NotABroker> for Error {
    fn from(error: NotABroker) -> Error {
        Error::BrokerUnreachable(error.to_string())
    }
}
