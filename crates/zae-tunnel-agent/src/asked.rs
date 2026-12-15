//! What the device decides of a change that the tunnel's owner asked of its services from
//! elsewhere, which its broker hands the agent (ADR-0001-002, decision 10; spec #151, decision
//! 22). The broker decides nothing of a target: the device does, here.
//!
//! - A service is added only to a target that a person at the device allowed, with
//!   `zae-tunnel service allow`, and is given another target only of those.
//! - None takes the name of a service that the tunnel has.
//! - Only a service that was added from elsewhere is changed or removed: one that was set on
//!   the device is the device's alone.
//! - None sets plain access, which is set at the device alone, whoever handed the change, and
//!   none gives a service that has plain access another target, since a person at the device
//!   turned it on for the target it has.
//!
//! A change that the device took is taken again when it is handed again, as after a run that
//! stopped before its broker had the answer: the service is there, added from elsewhere, to
//! the same target, and it is added once. A removal is the exception: the service is gone,
//! and it is refused as one of no service.

use std::collections::BTreeSet;

use zae_tunnel_types::{
    Added, Answer, Asked, Change, LocalTarget, Refused, Service, ServiceName, Services,
    ServicesError,
};

use crate::services::{OwnList, OwnListError};

/// What the device answers a change, which it makes if it takes it. It answers nothing
/// while its list cannot be read or written: the change is handed again.
pub fn answer(list: &OwnList, asked: &Asked) -> Option<Answer> {
    if asked.plain_access.is_some() {
        let reason = "plain access is set at the tunnel's device alone";
        return Some(refused(Refused::PlainAccess, reason.into()));
    }
    let decided = list.change_allowed(|services, allowed, plain| match &asked.change {
        Change::Add { name, target } => {
            if let Some(there) = services.get(name.as_str()) {
                if there.added == Added::Elsewhere && there.target == *target {
                    return Ok(Answer::Taken);
                }
                let set = match there.added {
                    Added::Device => "set on the device",
                    Added::Elsewhere => "added from elsewhere",
                };
                let reason = format!("the tunnel has a service {name} already, {set}");
                return Ok(refused(Refused::NameTaken, reason));
            }
            if let Some(not) = not_allowed(allowed, target) {
                return Ok(not);
            }
            let service = Service {
                name: name.clone(),
                target: target.clone(),
                added: Added::Elsewhere,
            };
            match services.add(service) {
                Ok(()) => Ok(Answer::Taken),
                Err(full @ ServicesError::Full) => Ok(refused(Refused::Full, full.to_string())),
                Err(error) => Err(error),
            }
        }
        Change::Set { name, target } => {
            if let Some(not) = not_from_elsewhere(services, name, "changes") {
                return Ok(not);
            }
            if services.target(name.as_str()) == Some(target) {
                return Ok(Answer::Taken);
            }
            if plain.contains(name) {
                let reason = format!(
                    "plain access to {name} is on, as the device set it for its target, which \
                     is changed at the device alone"
                );
                return Ok(refused(Refused::PlainAccess, reason));
            }
            if let Some(not) = not_allowed(allowed, target) {
                return Ok(not);
            }
            let service = Service {
                name: name.clone(),
                target: target.clone(),
                added: Added::Elsewhere,
            };
            services.change(service).map(|_| Answer::Taken)
        }
        // Its plain access, if any, goes with it.
        Change::Remove { name } => {
            if let Some(not) = not_from_elsewhere(services, name, "removes") {
                return Ok(not);
            }
            services.remove(name).map(|_| Answer::Taken)
        }
    });
    match decided {
        Ok(answer) => Some(answer),
        Err(OwnListError::Refused(error)) => Some(refused(Refused::Other, error.to_string())),
        Err(
            OwnListError::Unreadable(_)
            | OwnListError::EncryptionUnreadable(_)
            | OwnListError::Files(_),
        ) => None,
    }
}

/// The refusal of a target that a person at the device has not allowed.
fn not_allowed(allowed: &BTreeSet<LocalTarget>, target: &LocalTarget) -> Option<Answer> {
    let reason =
        format!("{target} is not a target that the device allows to be added from elsewhere");
    (!allowed.contains(target)).then(|| refused(Refused::NotAllowed, reason))
}

/// The refusal of a change of a service that is not there, or that was set on the device,
/// which alone `does` that.
fn not_from_elsewhere(services: &Services, name: &ServiceName, does: &str) -> Option<Answer> {
    match services.added(name.as_str()) {
        None => {
            let reason = format!("the tunnel has no service {name}");
            Some(refused(Refused::NoSuchService, reason))
        }
        Some(Added::Device) => {
            let reason = format!("{name} was set on the device, which alone {does} it");
            Some(refused(Refused::SetOnDevice, reason))
        }
        Some(Added::Elsewhere) => None,
    }
}

fn refused(refusal: Refused, reason: String) -> Answer {
    Answer::Refused { refusal, reason }
}
