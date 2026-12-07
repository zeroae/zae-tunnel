//! `create` and `delete`: a tunnel made and registered, and removed, at either end (ADR
//! 0006, decisions 4 and 5; spec #151, decisions 5, 16 and 17).

use std::{
    io::{self, BufRead, IsTerminal, Read},
    path::Path,
};

use zae_tunnel_agent::{Error as NodeError, Lock, RegisterError, Tunnels, Unregistered};
use zae_tunnel_client::Error;
use zae_tunnel_types::{NotAName, RegistrationCode, TunnelName};

use crate::{
    advice, auth, client, folder, lock, minutes,
    name::{self, Machine},
    remote, tunnels,
};

/// More than any registration code.
const LONGEST_CODE: u64 = 64 * 1024;

/// What registers a tunnel with no sign-in.
const REGISTER: &str =
    "To register a tunnel on this machine with a registration code: zae-tunnel create";

/// Makes a tunnel at its broker, as the person signed in, and returns its registration
/// code, which the device's `create` takes.
pub async fn create_at_broker(
    given: &str,
    folder: &Path,
    tunnels: &Tunnels,
) -> Result<String, String> {
    let (full, code) = made(given, folder, tunnels).await?;
    eprintln!(
        "Created {full} through its broker. On its device, run zae-tunnel create and paste \
         this code within {}. It works once:",
        minutes(code.expires_in().as_secs()),
    );
    Ok(code.secret().to_owned())
}

/// Makes a tunnel at its broker, as the person signed in, and registers it on this machine
/// with its code, which nobody sees.
pub async fn create_and_register(
    given: &str,
    folder: &Path,
    tunnels: &Tunnels,
) -> Result<String, String> {
    // What this machine alone decides fails before the broker makes anything.
    let remote = remote()?;
    let (full, code) = made(given, folder, tunnels).await?;
    // The tunnel is made, and nobody holds its code: what fails from here leaves it to be
    // removed.
    let failed = |error: &dyn std::fmt::Display| {
        format!(
            "{error}\n{full} was made at its broker, and is not registered on this machine.\n\
             To remove it: zae-tunnel delete {full}"
        )
    };
    let code: RegistrationCode = code.secret().parse().map_err(|error| failed(&error))?;
    let registered = zae_tunnel_agent::register(&code, tunnels, &remote).await;
    registered.map_err(|error| failed(&error))?;
    Ok(format!(
        "Created {full} through its broker, and registered it on this machine.\n{}",
        next(folder)
    ))
}

/// Makes a tunnel at its broker, as the person signed in, and gives its full name and its
/// registration code.
async fn made(
    given: &str,
    folder: &Path,
    tunnels: &Tunnels,
) -> Result<(String, zae_tunnel_client::RegistrationCode), String> {
    // A process's arguments are shown to every other user of this machine.
    if given.parse::<RegistrationCode>().is_ok() {
        return Err(
            "a registration code is no argument: other users of this machine could see it\n\
             To register its tunnel, run zae-tunnel create alone and paste the code"
                .into(),
        );
    }
    // A part of one is no name, and is refused here, before any broker is asked, and not
    // repeated: the client library's refusal of a name repeats it
    // (`crates/zae-tunnel-client/src/tunnels.rs`).
    let named = name::split(given).ok();
    if !(named.as_ref()).is_some_and(|(_, name)| name.parse::<TunnelName>().is_ok()) {
        return Err(format!(
            "invalid name: a tunnel is named TUNNEL or BROKER/TUNNEL, and {NotAName}\n\
             {REGISTER}"
        ));
    }
    let broker = named.and_then(|(broker, _)| broker);
    let machine = Machine::read(broker.as_deref(), folder, tunnels).await?;
    // With nobody signed in, a bare name is a tunnel registered here, which is not the
    // broker's to make.
    if broker.is_none() && machine.brokers.signed_in.is_empty() {
        return Err(format!(
            "a tunnel is created where you are signed in, and you are signed in to no \
             broker\nTo sign in: zae-tunnel auth login BROKER\n{REGISTER}"
        ));
    }
    let named = name::resolve(given, &machine)?;
    let code = client(&named.broker)?.registration_code(&named.name).await;
    let code = code.map_err(|error| match error {
        Error::SignInNeeded(_) => format!("{}\n{REGISTER}", advice(&error, &named.broker)),
        _ => advice(&error, &named.broker),
    })?;
    Ok((name::full(&named.broker, &named.name), code))
}

/// What brings a tunnel registered here online.
fn next(folder: &Path) -> &'static str {
    match Lock::take(&lock(folder)) {
        Ok(None) => "The agent that runs on this machine brings it online.",
        _ => "To bring it online: zae-tunnel agent run",
    }
}

/// Registers on this machine the tunnel of a registration code, which it reads, with no
/// sign-in: the code names the tunnel and its broker.
pub async fn register_with_a_code() -> Result<String, String> {
    let folder = folder()?;
    let remote = remote()?;
    let code = read_code().map_err(|error| format!("no code can be read: {error}"))?;
    let code: RegistrationCode = code.parse().map_err(|error| format!("{error}"))?;
    let tunnels = tunnels(&folder);
    let registered = zae_tunnel_agent::register(&code, &tunnels, &remote).await;
    let registration = registered.map_err(|error| {
        let another = format!(
            "where you are signed in: zae-tunnel create {}",
            name::full(&auth::url(&code.broker), code.name.as_str())
        );
        match error {
            RegisterError::Used | RegisterError::Expired | RegisterError::Unknown => {
                format!("{error}\nTo get another, {another}")
            }
            // AWS may have registered the device all the same.
            RegisterError::Remote(NodeError::Unreachable(_) | NodeError::Unexpected(_)) => {
                format!(
                    "{error}\nThe registration code may be used now. If it is, get \
                     another, {another}"
                )
            }
            _ => error.to_string(),
        }
    })?;
    Ok(format!(
        "Registered {} on this machine.\n{}",
        name::full(&auth::url(&registration.broker), registration.name.as_str()),
        next(&folder)
    ))
}

/// The registration code that a person pastes, or another program writes.
fn read_code() -> io::Result<String> {
    let stdin = io::stdin();
    if stdin.is_terminal() {
        return rpassword::prompt_password("Paste the registration code (it is not shown): ");
    }
    let mut code = String::new();
    stdin.lock().take(LONGEST_CODE).read_line(&mut code)?;
    Ok(code)
}

/// Removes a tunnel: on this machine, with the device's own key and no sign-in, where it is
/// registered here, and through its broker, as the person signed in, anywhere else.
pub async fn delete(given: &str, folder: &Path, tunnels: &Tunnels) -> Result<String, String> {
    let machine = Machine::read(name::split(given)?.0.as_deref(), folder, tunnels).await?;
    let named = name::resolve(given, &machine)?;
    let full = name::full(&named.broker, &named.name);
    if let Some(here) = &named.here {
        // By its id, since another broker's tunnel here may have its name.
        let removed = zae_tunnel_agent::unregister(&here.id.to_string(), tunnels, &remote()?).await;
        let removed = removed.map_err(|error| match &error {
            zae_tunnel_agent::UnregisterError::Broker(_) => format!(
                "{error}\nTry again, or delete it from another machine where you are signed \
                 in: zae-tunnel delete {full}"
            ),
            _ => error.to_string(),
        })?;
        return Ok(match removed {
            Unregistered::ThroughBroker(_) => format!(
                "Deleted {full} on this machine. With this machine's key, its broker was told, \
                 which ended its sessions and freed its name, and its keys are gone from this \
                 machine."
            ),
            Unregistered::NodeUnknown(_) => format!(
                "Deleted {full} on this machine. AWS no longer knows its node, as after its \
                 owner deleted it through its broker, so its broker could not be told, and its \
                 keys are gone from this machine.\nIf it is still listed, its owner deletes it \
                 where they are signed in: zae-tunnel delete {full}"
            ),
        });
    }
    let removed = client(&named.broker)?.remove(&named.name).await;
    removed.map_err(|error| match error {
        Error::NoSuchService(_) => named.missing(&machine),
        _ => advice(&error, &named.broker),
    })?;
    Ok(format!(
        "Deleted {full} through its broker, which ended its sessions and freed its name."
    ))
}
