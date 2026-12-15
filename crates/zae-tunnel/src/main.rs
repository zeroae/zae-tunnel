//! The one program of zae-tunnel: the agent on a device, and the command-line client.
//!
//! These commands are for a device. They need no sign-in, and no AWS credentials:
//!
//! - `zae-tunnel create`, with no name, registers a tunnel on this machine. It asks for a
//!   registration code and does not show it, or reads it as a line of its standard input
//!   where that is no terminal. It takes the code as no argument, since a process's
//!   arguments are shown to every other user of this machine. The code names the tunnel
//!   and its broker.
//! - `zae-tunnel agent run` is the agent. It runs every tunnel that is registered on this
//!   device, and each that is registered meanwhile, and the saved listeners of this
//!   machine, below, in the foreground until it is stopped. With nothing to serve, it
//!   waits. It reports each tunnel to its broker, and prints a line for what happens to
//!   each. It serves a tunnel's sessions to clients that the broker gave a grant, and
//!   closes any other that this machine turned no plain access on for. Why it did is in the
//!   line that it prints, and not for the caller. Once AWS refuses a tunnel's node, it
//!   asks the broker whether the tunnel's owner removed it; if so, it stops the tunnel,
//!   says so, and removes its keys. A node that AWS no longer knows at all, as after its
//!   owner removed the tunnel while the agent was stopped, cannot ask the broker: the
//!   agent says so and names `zae-tunnel delete` for it, and keeps trying. Once AWS has
//!   refused the node so at every attempt for 10 minutes, the agent removes its keys, as
//!   `delete` does there, and says so; one refusal alone removes nothing.
//! - `zae-tunnel delete [BROKER/]TUNNEL`, on the device that the tunnel is registered on,
//!   tells its broker with the device's own key, which ends its sessions and frees its
//!   name, and then removes its keys. The agent that runs it stops serving it within
//!   seconds. Where the broker does not answer, the tunnel is kept, and a second run, or
//!   `delete` on another machine where its owner is signed in, finishes. Where AWS no
//!   longer knows the tunnel's node, the broker cannot be told, and only its keys are
//!   removed; if the tunnel is still listed, its owner runs `delete` where they are signed
//!   in. It says that it acted on this machine.
//! - `zae-tunnel service add [BROKER/]TUNNEL NAME TARGET` adds a service to a tunnel
//!   registered on this device, `zae-tunnel service set [BROKER/]TUNNEL NAME TARGET` gives it
//!   another target, and `zae-tunnel service remove [BROKER/]TUNNEL NAME` removes it. Each
//!   says that it changed the tunnel on this machine, by its full name, and whether an agent
//!   runs here. `add` refuses a name that the tunnel has, and `set` one that it has not.
//!   `zae-tunnel show` gives a tunnel's services.
//! - `zae-tunnel service allow [BROKER/]TUNNEL TARGET` lets the tunnel's owner add a service
//!   to that target from elsewhere, through the tunnel's broker, and `service disallow`
//!   lets them no more, and removes the services from elsewhere that lead to it, which the
//!   agent stops serving at its next look. The list is empty until a person at the device
//!   allows a target, and is changed on the device alone. `show` gives it.
//! - `zae-tunnel service set [BROKER/]TUNNEL NAME --plain-access <on|off>` turns plain
//!   access to a service on or off, with a target too or alone. **Plain access skips the
//!   encryption and the grant**, as below.
//! - `zae-tunnel set [BROKER/]TUNNEL --encryption hybrid` requires the hybrid key exchange of
//!   every session with the tunnel layer to a tunnel registered on this device, and
//!   `--encryption any`, which a tunnel has until someone sets it, takes either encryption
//!   protocol again (ADR-0003-001, decision 9). For `hybrid` the agent reports the second
//!   encryption protocol alone to the broker, which is told nothing else of it, the core of
//!   each session accepts no other, and the tunnel's sessions of the first protocol end; a
//!   client older than 0.2.0 can no longer reach it, and is refused by the broker with
//!   `protocol_unsupported`. It says that it changed the tunnel on this machine, by its full
//!   name, and whether an agent runs here. Anywhere else it changes nothing, and gives the
//!   command to run at the device. A plain session has no tunnel layer, and so no
//!   encryption, whatever the tunnel requires: for `hybrid` it says so where a service of
//!   the tunnel has plain access, with the command that turns it off. `show` and
//!   `agent status` give each tunnel's setting.
//! - `zae-tunnel agent install` starts the agent now and whenever its person logs in,
//!   and `zae-tunnel agent uninstall` stops it and removes all that `install` set.
//!   Neither needs an administrator, and a second run of either is harmless.
//! - `zae-tunnel agent status` says whether the agent runs, and whether it is installed,
//!   the most it sends, each tunnel registered here by its full name, with its services,
//!   and each saved listener, with whether it listens. Of an agent that runs, these are
//!   what it serves, as it wrote them at its last look: where a list cannot be read, it
//!   serves the last one that could. Of none, they are what this machine's files say,
//!   which an agent serves when it runs. It asks the agent nothing: there is no socket
//!   between the two.
//! - `zae-tunnel agent set --rate-cap <BYTES|off>` sets what the agent sends, as below.
//!
//! A service's name is up to 63 lower case letters and digits, with single hyphens between
//! them. Its target is a port of this machine, as in `8080`, or a host and a port, as in
//! `localhost:3000`, `192.168.1.10:22` or `[::1]:8080`. A tunnel has at most 64. The agent
//! takes up a change within seconds and reports it to the broker, or does when it starts.
//! Where two tunnels of one name are registered here, each is named in full, as
//! `BROKER/TUNNEL`, and two of one full name each with the start of its id, as
//! `BROKER/TUNNEL@ID`. A list that cannot be read, as after an edit by hand, is not written
//! over; the agent says so, and serves as the last one it could read said, its encryption
//! too.
//!
//! A plain session is one with no tunnel layer, as AWS's own client opens it. While plain
//! access to a service is on, AWS can read and alter what such a session carries to it, and
//! whoever the AWS account lets start a session to the device reaches its target. It is off
//! until the command turns it on, and off again for a service that is removed. Nothing else
//! turns it on: the broker has no way to, and is not told of it. A change of the target
//! leaves it as it was. Turned off, it ends the plain sessions that it let in. A session
//! of any other kind than AWS's `Port` is closed whether it is on or off.
//!
//! A plain session names its service with the properties that its document has for it,
//! whose `type` has to be `LocalPortForwarding`:
//!
//! - `portNumber` `1` with no `host` is what the deployment's own document says, which
//!   leaves the caller nothing to choose. It names the service that has plain access,
//!   where one alone has it.
//! - Any other `portNumber`, and the `host` where there is one, names the service with that
//!   target, as in AWS's documents `AWS-StartPortForwardingSession` and
//!   `AWS-StartPortForwardingSessionToRemoteHost`. Without a `host` it is a port of this
//!   device. One that names no service with plain access leads nowhere.
//!
//! The agent sends as fast as it can, unless a person at the device sets a rate cap with
//! `agent set --rate-cap BYTES`: the most bytes a second that it sends in each session,
//! over all of the session's connections together. `agent set --rate-cap off` takes the
//! cap away. The command writes `agent.json` in the folder named below, as in
//! `{"rate_cap": 1000000}`, and refuses to write over one that cannot be read. The agent
//! takes up a change within seconds, in the sessions that are open too, and prints a line
//! for it. While it cannot read the file it says so, and the last cap that it could read
//! holds.
//! What the other end sends is under that end's own cap, as `connect --rate-cap` sets it.
//!
//! `agent install` uses the system's own mechanism for one person, and says what it
//! set and where the agent's log is:
//!
//! - On Linux, a unit of the person's systemd manager, `zae-tunnel-agent.service`, which
//!   starts the agent again after a failure. `install` turns lingering on for the person, so that the agent
//!   runs while they are logged out. Where the system does not allow that, it says that
//!   the agent stops at logout. `uninstall` turns lingering off only where `install`
//!   turned it on. Without a systemd manager there is nothing to install.
//! - On macOS, a LaunchAgent, `com.zeroae.zae-tunnel-agent`, which likewise starts the
//!   agent again. It runs while its
//!   person is logged in at the screen.
//! - On Windows, a value in the person's Run key, `zae-tunnel`. It runs while its person is logged
//!   in, and a console window shows for a moment as it starts. Nothing starts it again
//!   after a failure until the next login.
//!
//! What is installed starts the program from where it was when `install` ran, with the
//! folder that was in use then. A program that is moved or removed does not start from
//! then on, which only Linux's log says: run `agent install` again from
//! the new place. One that is replaced in its place runs on as it was until it is
//! started again: run `agent uninstall` before it is replaced, which Windows needs,
//! and `agent install` after.
//!
//! Releases before `agent run` installed the agent as `zae-tunnel.service` on Linux and
//! `com.zeroae.zae-tunnel` on macOS. `agent install` stops and removes such an agent and
//! installs the one in its place, keeping the lingering that it turned on, and
//! `agent uninstall` removes it as it does the other.
//!
//! These are for signing in to brokers and for an owner's tunnels. A broker is named by
//! its host, as in `tunnel.example.com`, which is the URL `https://tunnel.example.com`, or
//! by its URL: the two name the same broker. Everything else of a deployment is read from
//! its broker. A tunnel is named `[BROKER/]TUNNEL`, as in `tunnel.example.com/desk`, its
//! full name. A bare name is the default broker's, or, on a machine that nobody is signed
//! in on, the one tunnel of that name registered there; the module `name` holds the rule.
//! Two tunnels of one full name registered on a machine are each named with the start of
//! its id after it, as `tunnel.example.com/desk@3f2a91c0`.
//!
//! - `zae-tunnel auth login [BROKER]` signs a person in through their browser. It prints
//!   the address it opens, so a browser that does not open can be given it by hand. The
//!   first broker signed in to on a machine becomes the default broker, and so does one
//!   signed in to while there is no default. With no broker it signs in again to the
//!   default broker.
//! - `zae-tunnel auth whoami` lists every broker that somebody signed in to on this
//!   machine, who is signed in to each, and which is the default. It renews each access
//!   token, to say whether the sign-in still holds, and asks nothing. It fails when one
//!   does not hold, or when nobody is signed in.
//! - `zae-tunnel auth switch <BROKER>` makes a broker that somebody is signed in to the
//!   default.
//! - `zae-tunnel auth token [BROKER]` prints an access token to the broker, or to the
//!   default broker with none named, and a newline, on its standard output and nothing
//!   else there, to a terminal as to a pipe. It renews the sign-in at its issuer at each
//!   call, since a machine keeps no access token, and keeps a refresh token that the issuer
//!   gave in place of the one it took. It is for a program in a language with no sign-in of
//!   ours, which reads no file of this one (spec #360, decision 54). With `--json` it
//!   prints one JSON document in place of the token and its newline: the token as
//!   `access_token`, and the whole seconds it has left as `expires_in`, counted from the
//!   token endpoint's `expires_in`, or else from the token's own `exp`, and `0` where
//!   neither said. Where there is no sign-in to give a token, it prints nothing on its
//!   standard output, with `--json` as without, says so on its standard error, as
//!   `sign-in needed`, and fails.
//! - `zae-tunnel auth logout [BROKER]` removes a sign-in from this machine, and revokes
//!   its refresh token where the issuer's metadata lists a revocation endpoint. Where the
//!   broker lists addresses for a sign-out to come back to, it then opens the issuer's
//!   sign-out page in the browser, so that the next sign-in there asks for the password
//!   again, and waits up to two minutes for the browser to come back. What it leaves as
//!   it is, a refresh token no endpoint revokes or the browser's sign-in, it says once,
//!   and the sign-out is complete (spec #360, decision 10). When any of that fails, as
//!   with no network, it says so and the sign-in is removed all the same. Sign-ins on other machines
//!   and in other browsers hold. With no broker it signs out of the default broker, and
//!   with `--all` out of every one. Signing out of the default broker leaves no default:
//!   while somebody is signed in to another, `auth login` and `auth logout` with no
//!   broker then fail and name the brokers left, until `auth switch` or the next sign-in
//!   sets one. The agent of this machine closes the open saved listeners of a broker
//!   signed out of at its next look, and says "sign-in needed" for them.
//! - `zae-tunnel create [BROKER/]TUNNEL` makes a tunnel at its broker and gets the one-use
//!   code that registers it on a device, with `create` there. It prints the code alone on
//!   its standard output, and on its standard error the tunnel's full name and how long the
//!   code holds. The code is a secret while it holds. With nobody signed in, it says how to
//!   sign in, or to run `create` alone with a code.
//! - `zae-tunnel create [BROKER/]TUNNEL --here`, on the device, makes the tunnel at its
//!   broker and registers it on this machine in the same run. Its code is never printed.
//!   Where registering fails after the tunnel was made, it says so and gives the `delete`
//!   that removes the tunnel. `--here` with no tunnel is refused.
//! - `zae-tunnel list [BROKER]` lists the person's tunnels at every broker they are
//!   signed in to, or at the one named, and the tunnels registered on this machine, each
//!   by its full name with its services. It marks the default broker's, and says whether
//!   each is registered on this machine, and whether its device is online, as its broker
//!   says from what AWS last heard of it: a device that stops is said to be online for up
//!   to 7 minutes after it last pinged, its heartbeat and a margin
//!   (`docs/research/2026-12-04-aws-session-behaviour.md`, fact 11).
//!   One that no device has registered yet is listed while its code holds. One registered
//!   here whose broker nobody is signed in to, or did not answer, is listed from this
//!   machine's record, with its state unknown; a broker that did not answer fails the
//!   command, after the rest is listed.
//! - `zae-tunnel show [BROKER/]TUNNEL` gives one tunnel in full: what `list` says of it,
//!   then each service and its target. On the tunnel's device it gives the device's own
//!   list, with each service's plain access; elsewhere it says that plain access is known
//!   at the device alone. Then each change its owner asked from elsewhere, the earliest
//!   first, with what the device answered: taken, refused and why, or not answered yet.
//! - `--json` makes `list`, `show` and `auth whoami` print one JSON document on their
//!   standard output, and nothing else there. No other command takes it.
//! - `zae-tunnel service add [BROKER/]TUNNEL NAME TARGET`, `service set [BROKER/]TUNNEL NAME
//!   TARGET` and `service remove [BROKER/]TUNNEL NAME`, on any machine but the tunnel's
//!   device, ask its broker for the change as the person signed in, and the device decides:
//!   it adds a service only to a target that a person at it allowed, changes one only to
//!   such a target, and changes or removes only a service that was added from elsewhere.
//!   Each waits up to 30 seconds for the device's answer, and says that the device took it,
//!   that it refused it and why, or that it takes it up when it is next online. Plain access
//!   is refused before the broker is asked: it is set at the device alone.
//! - `zae-tunnel delete [BROKER/]TUNNEL`, on any machine but the tunnel's device, asks its
//!   broker to remove a tunnel of the person's. Its sessions end at once, its device can
//!   serve it no more and stops, and its name is free. A tunnel whose code no device has
//!   used is removed with its code. It prints the tunnel's full name, and that it asked
//!   the broker.
//! - `zae-tunnel connect [BROKER/]TUNNEL [SERVICE[:PORT]]...` opens a port of this machine
//!   for each service named, or for every service that the tunnel's broker lists for it,
//!   until it is stopped. A service that the tunnel has not fails before anything listens,
//!   and the error names those it has. Its standard output has a line for each port, the
//!   address and then the service, as in `127.0.0.1:40123  web`. It prints what ends a
//!   connection on its standard error, by the error's name. Any program on this machine can
//!   use the ports, whoever runs it, and reaches the app on the device as whoever is signed
//!   in. Each port is at `127.0.0.1`, and the system picks it unless it is named as
//!   `SERVICE:PORT`; `--address` is another address for all of them. `--rate-cap` is the
//!   most bytes a second that it sends to the device, over all of them, with no limit by
//!   default.
//!   All are in one session, which the first connection to any of them starts. The
//!   session is kept until the command is stopped, through a network that drops for a
//!   while or a machine that sleeps, and then it is ended. After one that ended or could
//!   not start, the next waits, longer each time up to a minute. As a session starts, a
//!   line on the standard error names its encryption protocol, with `(hybrid)` after one
//!   that has a hybrid key exchange (spec #310, decision 18).
//! - `zae-tunnel connect [BROKER/]TUNNEL SERVICE:PORT... --save` saves a listener of each
//!   service named, at its port, with `--address` and `--rate-cap` as they are given, and
//!   returns. A service saved again has its listener moved. Each service is named with a
//!   port of its own, and once; a service with none, or no service named, is refused
//!   before anything is asked or written, and so is a service that the tunnel has not. The
//!   agent of this machine opens the saved listeners whenever it runs, as whoever is signed
//!   in to the tunnel's broker here, within seconds of their saving: it says so when no
//!   agent runs. At each look it tries again those whose port it could not open, and
//!   prints a line for each that listens, does not, or is closed. A saved listener's
//!   session starts at its first connection, and ends once it has carried no stream for 30
//!   minutes, while its port stays open for the next connection. One whose broker has no
//!   working sign-in here, or was signed out of with `auth logout`, or whose connection
//!   found none, has its port closed, and the
//!   agent and `agent status` say "sign-in needed" for it, with the command that signs in
//!   again; it opens at the agent's first look after a sign-in, with no restart, and the
//!   tunnels registered here are served throughout. `list` marks each service with a saved
//!   listener here, and `show` gives the listener's address.
//! - `zae-tunnel disconnect [BROKER/]TUNNEL [SERVICE]...` forgets the saved listeners of
//!   the services named, or every one of the tunnel's, and the agent closes their ports
//!   within seconds. A service named with no saved listener forgets nothing.
//!
//! A command that fails says why and exits with 1. Those of the second kind print an
//! error of `zae_tunnel_client::Error` by its name, as in `sign-in needed: not signed
//! in to https://broker.example`.
//!
//! What is kept is in files that only their user can read, in the user's own
//! configuration folder: `~/.config/zae-tunnel` (or under `XDG_CONFIG_HOME`) on Linux,
//! `~/Library/Application Support/zae-tunnel` on macOS, `zae-tunnel` in the local
//! profile folder (`%LOCALAPPDATA%`) on Windows. A sign-in is a refresh token, in a
//! file for each broker in the `sign-in` folder there, and `brokers.json` beside it lists
//! the brokers signed in to and the default one. A tunnel that is registered on
//! this machine is a file in a folder of its own in `tunnels`, with the key that proves to
//! AWS that this machine is the tunnel's and with the tunnel's encryption key. Its services
//! are `services.json` there, and what it requires of their encryption `encryption.json`,
//! beside `services.lock`, which a command holds. The saved
//! listeners are `listeners.json`, beside `listeners.lock`, likewise. The agent holds
//! `agent.lock` while it runs, and writes what it serves to `agent-status.json` whenever a
//! look finds that another. Nothing here reads, asks for or stores the AWS
//! credentials of a person.
//!
//! Two environment variables change where things are:
//!
//! - `ZAE_TUNNEL_CONFIG_DIR` is a folder to use in place of the `zae-tunnel` one
//!   above.
//! - `ZAE_TUNNEL_BROWSER` is a program to run in place of the default browser, with
//!   the address as its one argument.
//!
//! Six more are for tests of the agent, with `create` and `agent run`:
//!
//! - `ZAE_TUNNEL_ENDPOINT` is the address on this machine of what stands in for AWS's
//!   services and the broker, as in `http://127.0.0.1:8080`.
//! - `ZAE_TUNNEL_RECORD` is a file to make, in which what crosses to AWS and the
//!   broker is recorded without its secrets, as `zae_tunnel_agent::recording` says.
//! - `ZAE_TUNNEL_UNHEARD` is for how many seconds the client of a session may not be
//!   heard before the agent ends the session, in place of 22 minutes.
//! - `ZAE_TUNNEL_IDLE` is for how many seconds a saved listener's session is kept after its
//!   last stream, in place of 30 minutes.
//! - `ZAE_TUNNEL_DEREGISTERED` is for how many seconds AWS refuses a tunnel's node as
//!   deregistered, at every attempt, before the agent removes the tunnel's keys, in place
//!   of 10 minutes.
//! - `ZAE_TUNNEL_NEW_KEY`, set to `1`, makes each tunnel's node change its key once as
//!   the tunnel starts, as the agent does when AWS asks for another key, which nobody
//!   has seen AWS do yet.
//!
//! And one for tests of the `service` commands from elsewhere:
//!
//! - `ZAE_TUNNEL_PATIENCE` is for how many seconds it waits for the device's answer, in
//!   place of 30.

mod agent;
mod auth;
mod connect;
mod encryption;
mod list;
mod name;
#[cfg(test)]
mod reference;
mod saved;
mod service;
#[cfg(test)]
mod tree;
mod tunnel;

use std::{
    env,
    ffi::OsString,
    io::{self, Write},
    net::IpAddr,
    num::NonZeroU64,
    path::{Path, PathBuf},
    process::ExitCode,
    sync::Arc,
    time::{Duration, Instant},
};

use clap::{Parser, Subcommand};
use zae_tunnel_agent::{
    Configuration, Event, Lock, Remote, Settings, Tunnels, recording::Recorder,
};
use zae_tunnel_client::{CONFIG_DIR, Client, Error, configuration_folder};

const BROWSER: &str = "ZAE_TUNNEL_BROWSER";
const ENDPOINT: &str = "ZAE_TUNNEL_ENDPOINT";
const RECORD: &str = "ZAE_TUNNEL_RECORD";
const UNHEARD: &str = "ZAE_TUNNEL_UNHEARD";
const IDLE: &str = "ZAE_TUNNEL_IDLE";
const NEW_KEY: &str = "ZAE_TUNNEL_NEW_KEY";
const DEREGISTERED: &str = "ZAE_TUNNEL_DEREGISTERED";

/// The machine's configuration, in the configuration folder.
const CONFIGURATION: &str = "agent.json";

/// How long the agent waits for its lock, and between two attempts.
const PATIENCE: Duration = Duration::from_secs(2);
const PAUSE: Duration = Duration::from_millis(100);

/// The top help, by hand, since `clap` has no headings for commands (ADR-0001-006). A test
/// keeps it the same as the commands.
const HELP: &str = "\
{about}

{usage-heading} {usage}

\x1b[1;4mTunnels:\x1b[0m
  \x1b[1mlist\x1b[0m        List your tunnels at every broker, and those registered on this machine
  \x1b[1mshow\x1b[0m        Show one tunnel in full: its services and their targets
  \x1b[1mset\x1b[0m         Set what a tunnel of this machine requires of its sessions: the hybrid key exchange
  \x1b[1mcreate\x1b[0m      Make a tunnel, and register it on a device with a one-use code, or here at once
  \x1b[1mdelete\x1b[0m      Remove a tunnel: on its device, or through its broker anywhere else
  \x1b[1mconnect\x1b[0m     Open ports of this machine that lead to a tunnel's services, or save them
  \x1b[1mdisconnect\x1b[0m  Forget a tunnel's saved listeners, and close their ports

\x1b[1;4mCommand groups:\x1b[0m
  \x1b[1mservice\x1b[0m     What the tunnels of this machine lead to: add, set, remove, allow, disallow
  \x1b[1mauth\x1b[0m        Sign in to brokers and out of them, choose the default, and give a program a token: login, logout, whoami, switch, token
  \x1b[1magent\x1b[0m       The agent of this machine, which runs its tunnels and saved listeners: run, install, uninstall, status, set

\x1b[1;4mOptions:\x1b[0m
{options}{after-help}";

/// What the top help says after the options: how a tunnel and a broker are named, and the
/// environment.
const AFTER: &str = "\
A tunnel is named [BROKER/]TUNNEL, as in tunnel.example.com/desk. A broker is named by its
host, as in tunnel.example.com, or by its URL. The first broker you sign in to on a machine
is the default broker, until `auth switch` chooses another, and `auth login` and
`auth logout` with no broker named are for it.

A bare name, as desk, is the default broker's. On a machine that nobody is signed in on, it
is the one tunnel of that name registered there. Where that is not one tunnel, the error
gives the full names to choose from.

Where two tunnels of one full name are registered on a machine, as two people's, or one
deleted elsewhere beside a new one of its name, each is named with the start of its id
after it, as in tunnel.example.com/desk@3f2a91c0: the fewest characters that tell the two
apart, and at least 8. `list` and the error for the name alone give each in that form.

Environment:
  ZAE_TUNNEL_CONFIG_DIR  The folder that sign-ins and tunnels are kept in, in place of
                         the user's own configuration folder
  ZAE_TUNNEL_BROWSER     The program run with the address to open, in place of the
                         default browser";

/// Reaches a local port on a device through a tunnel in your own AWS account.
#[derive(Parser)]
#[command(version, help_template = HELP, after_help = AFTER)]
struct Arguments {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Decide what the tunnels of this machine lead to
    #[command(subcommand)]
    Service(service::Commands),
    /// The agent of this machine, which runs its tunnels and saved listeners
    #[command(subcommand)]
    Agent(agent::Commands),
    /// Sign in to brokers and out of them, choose the default, and give a program a token
    #[command(subcommand)]
    Auth(auth::Commands),
    /// Make a tunnel, and register it on a device with a one-use code, or here at once
    ///
    /// With a name, it makes the tunnel at its broker, as you, and prints its code. With
    /// --here too, it registers the tunnel on this machine in the same run, and the code is
    /// never shown. With no name, it asks for a code and registers its tunnel on this
    /// machine, which needs no sign-in. The code is not shown as it is pasted. Where the
    /// standard input is no terminal, its first line is the code.
    Create {
        /// The tunnel to make, as [BROKER/]TUNNEL: its name is up to 63 lower case letters
        /// and digits, with single hyphens between them. None registers one here
        tunnel: Option<String>,
        /// Register it on this machine too, in the same run, with a code that nobody sees
        #[arg(long, requires = "tunnel")]
        here: bool,
    },
    /// Remove a tunnel: on its device, or through its broker anywhere else
    ///
    /// On the device it is registered on, it tells the tunnel's broker with the device's own
    /// key, which needs no sign-in, and removes the tunnel's keys. Anywhere else it asks the
    /// tunnel's broker, as you. Either way the broker ends the tunnel's sessions and frees
    /// its name.
    Delete {
        /// The tunnel, as [BROKER/]TUNNEL
        tunnel: String,
    },
    /// Set what a tunnel of this machine requires of its sessions: the hybrid key exchange
    ///
    /// With --encryption hybrid, what the tunnel carries stays private even from someone who
    /// records a session today and can break today's encryption years from now, as a
    /// quantum computer may; it does not hide who reached which service, and it changes
    /// nothing of who is let in. A client older than 0.2.0 can no longer reach the tunnel,
    /// and its sessions without the hybrid key exchange end. --encryption any, which a
    /// tunnel has until you set it, takes either. It is set on the tunnel's device alone,
    /// and the agent that runs there takes it up within seconds. A plain session, to a
    /// service with plain access, has no encryption whatever the tunnel requires.
    Set {
        /// The tunnel, as [BROKER/]TUNNEL
        tunnel: String,
        /// What its sessions' encryption has to be: hybrid, the hybrid key exchange alone,
        /// or any
        #[arg(long, value_name = "hybrid|any")]
        encryption: encryption::Required,
    },
    /// Show one tunnel in full: its services and their targets
    Show {
        /// The tunnel, as [BROKER/]TUNNEL
        tunnel: String,
        /// Print it as one JSON document
        #[arg(long)]
        json: bool,
    },
    /// List your tunnels at every broker, and those registered on this machine
    List {
        /// The broker's host or URL, for its tunnels alone
        broker: Option<String>,
        /// Print them as one JSON document
        #[arg(long)]
        json: bool,
    },
    /// Open ports of this machine that lead to a tunnel's services, or save them
    ///
    /// It opens a port for each service named, or for every service of the tunnel, all in
    /// one session, until stopped, and prints where each is with its service. Each is at a
    /// port that the system picks, or at the one named with it. As the session starts, it
    /// prints its encryption protocol, with (hybrid) after one that has a hybrid key
    /// exchange. Any program on this machine can use the ports, whoever runs it, and
    /// reaches the app on the tunnel's device as you. With --save it saves them in place of
    /// opening them, and the agent of this machine opens them whenever it runs.
    Connect {
        /// The tunnel, as [BROKER/]TUNNEL
        tunnel: String,
        /// A service, at a port that the system picks, or at its own as SERVICE:PORT. None
        /// is every service of the tunnel
        #[arg(value_name = "SERVICE[:PORT]")]
        services: Vec<connect::Wanted>,
        /// The address to listen at. At any but a loopback address, whoever reaches this
        /// machine over the network can use the ports too
        #[arg(long, default_value = "127.0.0.1")]
        address: IpAddr,
        /// The most bytes a second to send to the tunnel's device, over all connections together
        #[arg(long, value_name = "BYTES")]
        rate_cap: Option<NonZeroU64>,
        /// Save the listeners, each named as SERVICE:PORT, for the agent of this machine to
        /// open whenever it runs, and return
        #[arg(long)]
        save: bool,
    },
    /// Forget the saved listeners of a tunnel's services, and close their ports
    ///
    /// The agent of this machine closes their ports within seconds.
    Disconnect {
        /// The tunnel, as [BROKER/]TUNNEL
        tunnel: String,
        /// A service whose saved listener to forget. None is every one of the tunnel's
        #[arg(value_name = "SERVICE")]
        services: Vec<String>,
    },
}

fn main() -> ExitCode {
    let Arguments { command } = Arguments::parse();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build();
    let result = match runtime {
        Ok(runtime) => runtime.block_on(run(command)),
        Err(error) => Err(error.to_string()),
    };
    match result {
        Ok(said) => match writeln!(io::stdout(), "{said}") {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("the output cannot be written: {error}");
                ExitCode::FAILURE
            }
        },
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

/// Runs a command, and returns what it says or the error to print.
async fn run(command: Commands) -> Result<String, String> {
    match command {
        Commands::Service(command) => {
            let folder = folder()?;
            let runs = || matches!(Lock::take(&lock(&folder)), Ok(None));
            service::run(command, &folder, &tunnels(&folder), runs).await
        }
        Commands::Agent(command) => agent::run(&command).await,
        Commands::Auth(command) => auth::run(command, &folder()?).await,
        Commands::Create { tunnel: None, .. } => tunnel::register_with_a_code().await,
        Commands::Create {
            tunnel: Some(tunnel),
            here,
        } => {
            let folder = folder()?;
            let tunnels = tunnels(&folder);
            match here {
                true => tunnel::create_and_register(&tunnel, &folder, &tunnels).await,
                false => tunnel::create_at_broker(&tunnel, &folder, &tunnels).await,
            }
        }
        Commands::Delete { tunnel } => {
            let folder = folder()?;
            tunnel::delete(&tunnel, &folder, &tunnels(&folder)).await
        }
        Commands::Set { tunnel, encryption } => {
            let folder = folder()?;
            let runs = || matches!(Lock::take(&lock(&folder)), Ok(None));
            encryption::set(&tunnel, encryption, &folder, &tunnels(&folder), runs).await
        }
        Commands::Show { tunnel, json } => {
            let folder = folder()?;
            list::show(&tunnel, json, &folder, &tunnels(&folder)).await
        }
        Commands::List { broker, json } => {
            let folder = folder()?;
            list::list(broker, json, &folder, &tunnels(&folder)).await
        }
        Commands::Connect {
            tunnel,
            services,
            address,
            rate_cap,
            save,
        } => {
            let folder = folder()?;
            let options = connect::Options {
                address,
                rate_cap,
                save,
            };
            connect::connect(&tunnel, services, options, &folder, &tunnels(&folder)).await
        }
        Commands::Disconnect { tunnel, services } => {
            let folder = folder()?;
            connect::disconnect(&tunnel, services, &folder, &tunnels(&folder)).await
        }
    }
}

pub(crate) async fn run_in_foreground() -> Result<String, String> {
    let folder = folder()?;
    let file = lock(&folder);
    let until = Instant::now() + PATIENCE;
    // Whoever looks whether an agent runs has the lock for a moment.
    let lock = loop {
        let lock = Lock::take(&file);
        let lock = lock.map_err(|error| format!("{}: {error}", folder.display()))?;
        match lock {
            Some(lock) => break lock,
            None if Instant::now() < until => tokio::time::sleep(PAUSE).await,
            None => {
                let why = "an agent runs already: it runs every tunnel of yours on this machine";
                return Err(why.into());
            }
        }
    };
    run_tunnels(&folder, lock, stopped()).await
}

/// Runs every tunnel in a folder, and its saved listeners, until it is to stop.
async fn run_tunnels(
    folder: &Path,
    _lock: Lock,
    stop: impl Future<Output = ()>,
) -> Result<String, String> {
    let remote = remote()?;
    let unheard = seconds(UNHEARD)?;
    let idle_limit = seconds(IDLE)?.unwrap_or(agent::listening::IDLE_LIMIT);
    let deregistered = seconds(DEREGISTERED)?;
    let report = |tunnel: &str, event: &Event| {
        // The tunnels run on without somebody who reads this.
        let _ = writeln!(io::stdout(), "{}: {event}", plain(tunnel));
    };
    let mut settings = Settings {
        configuration: Configuration::new(folder.join(CONFIGURATION)),
        ..Settings::default()
    };
    settings.tunnel.away = unheard.unwrap_or(settings.tunnel.away);
    settings.deregistered = deregistered.unwrap_or(settings.deregistered);
    settings.new_key = variable(NEW_KEY).is_some_and(|value| value == "1");
    agent::status::forget(folder);
    let serving = settings.serving.subscribe();
    let told = |why: &str| {
        let _ = writeln!(io::stdout(), "this machine: {why}");
    };
    let listened = tokio::sync::watch::Sender::new(Vec::new());
    let said = Arc::new(|line: &str| {
        // The listeners listen on without somebody who reads this.
        let _ = writeln!(io::stdout(), "{line}");
    });
    let mut listening =
        agent::listening::Listening::new(folder, listened.clone(), idle_limit, said);
    eprintln!("Running the tunnels and saved listeners of this machine. To stop: Ctrl+C");
    let tunnels = tunnels(folder);
    let run = zae_tunnel_agent::run(&tunnels, &remote, &settings, Arc::new(report), stop);
    let status = agent::status::tell(folder, serving, listened.subscribe(), settings.look, told);
    tokio::select! {
        biased;
        () = run => {}
        () = status => {}
        () = listening.run(settings.look) => {}
    }
    // What the saved listeners connected ends with their sessions, which are not left live
    // in the account.
    listening.close().await;
    Ok("Stopped.".into())
}

/// Waits until the program is told to stop.
#[cfg(unix)]
async fn stopped() {
    use tokio::signal::unix::{SignalKind, signal};

    let asked = async |kind| match signal(kind) {
        Ok(mut signal) => {
            signal.recv().await;
        }
        // Then it ends the program as it does any other.
        Err(_) => std::future::pending().await,
    };
    // Not at a hangup, which `nohup` keeps from its program.
    tokio::select! {
        () = asked(SignalKind::interrupt()) => {}
        () = asked(SignalKind::terminate()) => {}
    }
}

#[cfg(not(unix))]
async fn stopped() {
    if tokio::signal::ctrl_c().await.is_err() {
        std::future::pending().await
    }
}

/// AWS's services, or what is in their place.
fn remote() -> Result<Remote, String> {
    let mut remote = Remote::aws().map_err(|error| error.to_string())?;
    if let Some(endpoint) = variable(ENDPOINT) {
        let endpoint = endpoint.to_string_lossy();
        let at = remote.at(&endpoint);
        remote = at.map_err(|_| format!("{ENDPOINT} is no address of this machine"))?;
    }
    if let Some(file) = variable(RECORD) {
        let recorder = Recorder::create(Path::new(&file));
        let failed = |error| format!("{}: {error}", file.display());
        remote = remote.recorded(recorder.map_err(failed)?);
    }
    Ok(remote)
}

/// A time that a variable for tests says, in seconds.
fn seconds(name: &str) -> Result<Option<Duration>, String> {
    let Some(seconds) = variable(name) else {
        return Ok(None);
    };
    let seconds = seconds.to_str().and_then(|seconds| seconds.parse().ok());
    match seconds {
        Some(seconds) if seconds > 0 => Ok(Some(Duration::from_secs(seconds))),
        _ => Err(format!("{name} is no whole number of seconds above zero")),
    }
}

fn tunnels(folder: &Path) -> Tunnels {
    Tunnels::new(folder.join("tunnels"))
}

fn lock(folder: &Path) -> PathBuf {
    folder.join("agent.lock")
}

/// Prints on the standard output, for a command that also fails.
fn print(said: &str) -> Result<(), String> {
    let written = writeln!(io::stdout(), "{said}");
    written.map_err(|error| format!("the output cannot be written: {error}"))
}

/// What another program said, with nothing in it that controls the terminal or begins
/// another line.
fn plain(said: &str) -> String {
    let shown = |c: char| -> String {
        match c {
            '\'' | '"' | '\\' => c.into(),
            _ => c.escape_debug().collect(),
        }
    };
    said.chars().map(shown).collect()
}

/// The time in minutes, the last one begun.
fn minutes(seconds: u64) -> String {
    match seconds.div_ceil(60) {
        1 => "1 minute".into(),
        minutes => format!("{minutes} minutes"),
    }
}

/// The client of whoever is signed in to the broker that a person named.
fn client(broker: &str) -> Result<Client, String> {
    let broker = auth::url(broker);
    let sign_in = auth::sign_in(&broker, &folder()?)?;
    let client = Client::new(&broker, move || {
        let sign_in = sign_in.clone();
        async move { sign_in.access_token().await }
    });
    client.map_err(|error| error.to_string())
}

/// The error, and what to do about it where that is known.
fn advice(error: &Error, broker: &str) -> String {
    match error {
        Error::SignInNeeded(_) => format!("{error}\nTo sign in: {}", sign_in_command(broker)),
        _ => error.to_string(),
    }
}

/// The command that signs in to a broker again.
fn sign_in_command(broker: &str) -> String {
    let broker = auth::url(broker);
    format!("zae-tunnel auth login {}", auth::shown(&broker))
}

/// The folder that everything is kept in.
fn folder() -> Result<PathBuf, String> {
    configuration_folder()
        .ok_or_else(|| format!("no configuration folder is known: set {CONFIG_DIR}"))
}

/// An environment variable that says something.
fn variable(name: &str) -> Option<OsString> {
    env::var_os(name).filter(|value| !value.is_empty())
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;

    use super::*;

    /// The commands that a part of the top help lists, each with what it says after its
    /// name.
    fn part(heading: &str) -> Vec<(String, String)> {
        let plain = strip(HELP);
        let heading = format!("{heading}:");
        let mut lines = plain.lines().skip_while(|line| *line != heading).skip(1);
        let mut listed = Vec::new();
        while let Some(line) = lines.next().filter(|line| line.starts_with("  ")) {
            let (name, about) = line.trim_start().split_once(' ').unwrap();
            listed.push((name.to_owned(), about.trim_start().to_owned()));
        }
        listed
    }

    /// The text with no escape that styles it.
    pub(super) fn strip(text: &str) -> String {
        let mut plain = String::new();
        let mut rest = text;
        while let Some((before, after)) = rest.split_once('\x1b') {
            plain.push_str(before);
            rest = after.split_once('m').map_or("", |(_, after)| after);
        }
        plain + rest
    }

    pub(super) fn shown(command: &clap::Command) -> impl Iterator<Item = &clap::Command> {
        let shown = command.get_subcommands();
        shown.filter(|it| !it.is_hide_set() && it.get_name() != "help")
    }

    #[test]
    fn the_top_help_lists_every_command_in_its_part() {
        let program = Arguments::command();
        let mut tunnels = Vec::new();
        let mut groups = Vec::new();
        for command in shown(&program) {
            let name = command.get_name().to_owned();
            match command.has_subcommands() {
                false => tunnels.push((name, Vec::new())),
                true => groups.push((
                    name,
                    shown(command).map(|it| it.get_name().into()).collect(),
                )),
            }
        }
        let sorted = |mut listed: Vec<(String, Vec<String>)>| {
            listed.sort();
            listed
        };
        let tunnels_listed = part("Tunnels")
            .into_iter()
            .map(|(name, _)| (name, Vec::new()));
        // A group's line ends with its commands.
        let groups_listed = part("Command groups").into_iter().map(|(name, about)| {
            let commands = about.rsplit_once(": ").map_or("", |(_, commands)| commands);
            (name, commands.split(", ").map(str::to_owned).collect())
        });

        assert_eq!(sorted(tunnels_listed.collect()), sorted(tunnels));
        assert_eq!(sorted(groups_listed.collect()), sorted(groups));
    }

    /// Every command, hidden or not, by its full spelling.
    fn every(command: &clap::Command, path: &str, found: &mut Vec<(String, clap::Command)>) {
        for it in command.get_subcommands() {
            let spelled = format!("{path} {}", it.get_name()).trim_start().to_owned();
            every(it, &spelled, found);
            found.push((spelled, it.clone()));
        }
    }

    #[test]
    fn only_list_show_auth_whoami_and_auth_token_take_json() {
        let mut found = Vec::new();
        every(&Arguments::command(), "", &mut found);
        let mut taking: Vec<String> = found
            .into_iter()
            .filter(|(_, command)| {
                command
                    .get_arguments()
                    .any(|it| it.get_long() == Some("json"))
            })
            .map(|(spelled, _)| spelled)
            .collect();
        taking.sort();
        assert_eq!(taking, ["auth token", "auth whoami", "list", "show"]);
    }
}
