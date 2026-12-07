//! What the device decides of a change that the tunnel's owner asked of its services from
//! elsewhere, which its broker hands the agent (ADR 0002, decision 10; spec #151, decision
//! 22). The broker decides nothing of a target: the device does, here.
//!
//! - A service is added only to a target that a person at the device allowed, with
//!   `zae-tunnel service allow`.
//! - None takes the name of a service that the tunnel has.
//! - None sets plain access, which is set at the device alone, whoever handed the change.
//!
//! A change that the device took is taken again when it is handed again, as after a run that
//! stopped before its broker had the answer: the service is there, added from elsewhere, to
//! the same target, and it is added once.

use zae_tunnel_types::{Added, Answer, Asked, Change, Refused, Service, ServicesError};

use crate::services::{OwnList, OwnListError};

/// What the device answers a change, which it makes if it takes it. It answers nothing
/// while its list cannot be read or written: the change is handed again.
pub fn answer(list: &OwnList, asked: &Asked) -> Option<Answer> {
    if asked.plain_access.is_some() {
        let reason = "plain access is set at the tunnel's device alone";
        return Some(refused(Refused::PlainAccess, reason.into()));
    }
    let decided = match &asked.change {
        Change::Add { name, target } => list.change_allowed(|services, allowed| {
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
            if !allowed.contains(target) {
                let reason = format!(
                    "{target} is not a target that the device allows to be added from elsewhere"
                );
                return Ok(refused(Refused::NotAllowed, reason));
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
        }),
    };
    match decided {
        Ok(answer) => Some(answer),
        Err(OwnListError::Refused(error)) => Some(refused(Refused::Other, error.to_string())),
        Err(OwnListError::Unreadable(_) | OwnListError::Files(_)) => None,
    }
}

fn refused(refusal: Refused, reason: String) -> Answer {
    Answer::Refused { refusal, reason }
}
