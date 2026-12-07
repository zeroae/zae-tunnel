//! The registration of a tunnel on this machine.

use std::{fmt, io};

use serde_json::json;
use zae_tunnel_native::Broker;
use zae_tunnel_types::{RegistrationCode, TunnelId};

use crate::{
    Error, NodeKey, Registration, Tunnels,
    key::EncryptionKey,
    remote::{Call, Remote},
};

/// Why a tunnel is not registered. It holds nothing of the code.
#[derive(Debug)]
pub enum RegisterError {
    /// The tunnel is registered on this machine already.
    Already,
    /// The code registered a tunnel before, here or elsewhere.
    Used,
    /// The code's time is over.
    Expired,
    /// AWS does not know the code.
    Unknown,
    /// What the code says is not what a broker's code says.
    Malformed,
    /// Its files cannot be written.
    Files(io::Error),
    /// AWS registered the device, and what proves it cannot be written: the code is used,
    /// for nothing.
    Lost(io::Error),
    Remote(Error),
}

/// Registers a code's tunnel on this machine, with the keys made for it, and keeps it among
/// the person's tunnels.
pub async fn register(
    code: &RegistrationCode,
    tunnels: &Tunnels,
    remote: &Remote,
) -> Result<Registration, RegisterError> {
    // The one names a folder, and the other a host.
    if !is_label(code.tunnel.as_str()) || !is_label(&code.region) {
        return Err(RegisterError::Malformed);
    }
    // What the agent will call is never reached without TLS.
    let broker = match Broker::parse(&code.broker) {
        Ok(broker) if !broker.is_this_machine() => broker,
        _ => return Err(RegisterError::Malformed),
    };
    match tunnels.read(&code.tunnel) {
        Ok(None) => {}
        Ok(Some(_)) => return Err(RegisterError::Already),
        Err(error) => return Err(RegisterError::Files(io::Error::other(error))),
    }
    let key = NodeKey::generate();
    let mut registration = Registration {
        tunnel: TunnelId::new(code.tunnel.as_str()),
        name: code.name.clone(),
        broker: code.broker.clone(),
        region: code.region.clone(),
        instance_id: String::new(),
        fingerprint: uuid::Uuid::new_v4().to_string(),
        private_key: key.private(),
        next_private_key: None,
        encryption_key: EncryptionKey::generate().private(),
    };
    // A code works once, so what can fail here fails before it is used.
    let mut place = tunnels.place(&code.tunnel).map_err(RegisterError::Files)?;
    place.draft(&registration).map_err(RegisterError::Files)?;

    let answer = remote
        .call(Call {
            region: &code.region,
            operation: "RegisterManagedInstance",
            identity: None,
            body: json!({
                "ActivationCode": code.activation_code,
                "ActivationId": code.activation_id,
                "PublicKey": key.public(),
                "PublicKeyType": "Rsa",
                "Fingerprint": registration.fingerprint,
            }),
        })
        .await;
    let answer = match answer {
        Ok(answer) => answer,
        Err(error) => {
            place.abandon();
            return Err(refused(error));
        }
    };
    match answer["InstanceId"].as_str() {
        Some(id) if is_label(id) => registration.instance_id = id.to_owned(),
        _ => {
            place.abandon();
            let why = "the registration has no node's id".into();
            return Err(RegisterError::Remote(Error::Unexpected(why)));
        }
    }
    place.keep(&registration).map_err(RegisterError::Lost)?;
    // Those that cannot be kept come with the agent's first report. Only those whose own
    // document lists the broker back are its own.
    let addresses = remote.confirmed(&broker, &code.addresses).await;
    if !addresses.is_empty() {
        let _ = tunnels.keep_addresses(&registration.tunnel, &addresses);
    }
    Ok(registration)
}

fn refused(error: Error) -> RegisterError {
    let Error::Refused { kind, .. } = &error else {
        return RegisterError::Remote(error);
    };
    // AWS's source has these with `Exception` after them.
    match kind.strip_suffix("Exception").unwrap_or(kind) {
        "RegistrationLimitExceeded" => RegisterError::Used,
        "ActivationExpired" => RegisterError::Expired,
        "InvalidActivation" => RegisterError::Unknown,
        _ => RegisterError::Remote(error),
    }
}

/// Whether a text is letters, digits and hyphens, so that it is one part of a path or
/// of a host's name.
fn is_label(text: &str) -> bool {
    let label = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'-';
    (1..=64).contains(&text.len()) && text.bytes().all(label)
}

impl fmt::Display for RegisterError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RegisterError::Already => {
                f.write_str("the tunnel of this registration code is registered on this machine")
            }
            RegisterError::Used => {
                f.write_str("the registration code is used: it registers one tunnel, once")
            }
            RegisterError::Expired => f.write_str("the registration code has expired"),
            RegisterError::Unknown => f.write_str(
                "AWS does not know the registration code: it has expired, or it was removed",
            ),
            RegisterError::Malformed => {
                f.write_str("the registration code says what no broker's code says")
            }
            RegisterError::Files(error) => write!(f, "nothing is registered: {error}"),
            RegisterError::Lost(error) => write!(
                f,
                "the registration code is used, and the tunnel's keys could not be kept: {error}"
            ),
            RegisterError::Remote(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for RegisterError {}
