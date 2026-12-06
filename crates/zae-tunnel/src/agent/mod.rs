//! The agent's start at login, by the system's own mechanism for one person: none needs
//! an administrator.

use std::{
    env, fs, io,
    num::NonZeroU64,
    path::{Path, PathBuf},
};
#[cfg(unix)]
use std::{
    ffi::OsStr,
    process::{Command, Stdio},
};

use clap::Subcommand;
use serde_json::{Map, Value};
use zae_tunnel_agent::Lock;
use zae_tunnel_native::files::Draft;

use crate::plain;

// Its tests run wherever its stand-in does.
#[cfg(any(target_os = "macos", all(unix, test)))]
#[cfg_attr(not(target_os = "macos"), expect(dead_code, reason = "macOS's"))]
mod launchd;
#[cfg(windows)]
mod registry;
#[cfg(any(windows, test))]
mod run_key;
pub mod status;
#[cfg(target_os = "linux")]
mod systemd;
#[cfg(target_os = "macos")]
use launchd as system;
#[cfg(windows)]
use registry as system;
#[cfg(target_os = "linux")]
use systemd as system;

/// What makes a file one of ours.
#[cfg(unix)]
const MADE: &str = "Made by `zae-tunnel agent install`";

#[derive(Subcommand)]
pub enum Commands {
    /// Run the tunnels that are registered on this machine, until stopped
    ///
    /// With nothing to serve, it waits, and runs each tunnel that is registered meanwhile.
    Run,
    /// Start the agent now, and whenever you log in
    ///
    /// It starts this program from where it is now. After you move it, or put another
    /// release in its place, uninstall and install again.
    Install,
    /// Stop the agent that `install` started, and remove all that it set
    Uninstall,
    /// Say whether the agent runs, whether it is installed, and what it serves
    Status,
    /// Set what the agent of this machine sends
    ///
    /// The agent that runs takes it up within seconds, in its open sessions too.
    Set {
        /// The most bytes a second that the agent sends in each session, over all of the
        /// session's connections together, or off for no limit
        #[arg(long, value_name = "BYTES|off", value_parser = rate_cap)]
        rate_cap: RateCap,
    },
    /// Start the agent that is installed, as Windows does at login
    #[cfg(windows)]
    #[command(hide = true)]
    Start,
    /// Run the agent that is installed, as `start` does
    #[cfg(windows)]
    #[command(hide = true)]
    Agent,
}

/// The most bytes a second, or no limit.
#[derive(Clone, Copy)]
pub struct RateCap(Option<NonZeroU64>);

fn rate_cap(said: &str) -> Result<RateCap, String> {
    if said == "off" {
        return Ok(RateCap(None));
    }
    let cap = said
        .parse()
        .map_err(|_| "a whole number of bytes above zero, or off")?;
    Ok(RateCap(Some(cap)))
}

/// The agent as it is to start.
struct Agent {
    /// This program.
    program: PathBuf,
    /// The folder that its tunnels are in.
    folder: PathBuf,
}

/// What a system's `install` did.
struct Installed {
    state: State,
    /// What it set, each line of it.
    set: Vec<String>,
}

#[derive(PartialEq, Eq)]
enum State {
    Started,
    /// By an `install` before this one.
    Running,
    /// It starts only when the person logs in next.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code, reason = "macOS's"))]
    AtLogin,
}

pub async fn run(command: &Commands) -> Result<String, String> {
    match command {
        Commands::Run => crate::run_in_foreground().await,
        Commands::Install => install(),
        Commands::Status => status::status(),
        Commands::Set { rate_cap } => set(*rate_cap),
        Commands::Uninstall => {
            let Some(removed) = system::uninstall()? else {
                return Ok(
                    "Nothing is installed: the agent does not start when you log in.".into(),
                );
            };
            let stopped = "The agent is stopped, and no longer starts when you log in.";
            Ok(said([stopped.into()], removed).join("\n"))
        }
        #[cfg(windows)]
        Commands::Start => system::start(),
        #[cfg(windows)]
        Commands::Agent => system::agent().await,
    }
}

fn install() -> Result<String, String> {
    let unknown = |error| format!("this program's own path is not known: {error}");
    let folder = crate::folder()?;
    let absolute = std::path::absolute(&folder);
    let agent = Agent {
        program: env::current_exe().map_err(unknown)?,
        folder: absolute.map_err(failed(&folder))?,
    };
    // Before the lock is looked at, which an agent of the old name holds.
    let earlier = system::replace()?;
    let locked = runs(&agent.folder);
    let Installed { state, mut set } = system::install(&agent, earlier.as_ref())?;
    let first = match state {
        State::Started if locked => {
            "The agent starts when you log in.\n\
             Another agent runs already: stop it, and this one runs within seconds."
        }
        State::Started | State::Running => "The agent runs now, and starts when you log in.",
        State::AtLogin => {
            "The agent starts when you log in.\n\
             It does not run yet: you are not logged in at this machine's screen."
        }
    };
    set.insert(0, format!("program: {}", shown(&agent.program)));
    let mut lines = said([first.into()], set);
    lines.push("To undo this: zae-tunnel agent uninstall".into());
    Ok(lines.join("\n"))
}

/// Writes the machine's configuration, which the agent reads at each look.
fn set(RateCap(cap): RateCap) -> Result<String, String> {
    let folder = crate::folder()?;
    let file = folder.join(crate::CONFIGURATION);
    let broken = |why: String| {
        format!(
            "{}: {why}\nIt is left as it is: mend it, or remove it, and set the rate cap again.",
            shown(&file)
        )
    };
    let mut kept = match configuration(&file) {
        Ok(kept) => kept,
        Err(Unread::Files(error)) => return Err(error),
        Err(Unread::Broken(why)) => return Err(broken(why)),
    };
    let said = match cap {
        Some(cap) => {
            kept.insert("rate_cap".into(), cap.get().into());
            format!("sends at most {cap} bytes a second in each session")
        }
        None => {
            kept.remove("rate_cap");
            "sends with no rate cap".into()
        }
    };
    let text = serde_json::to_string_pretty(&kept).map_err(|error| error.to_string())? + "\n";
    let written = Draft::new(&folder).and_then(|mut draft| {
        draft.write(text.as_bytes())?;
        draft.keep(&file)
    });
    written.map_err(failed(&file))?;
    let then = match runs(&folder) {
        true => "The agent that runs takes this up within seconds, in its open sessions too.",
        false => "It takes this up when it runs: zae-tunnel agent run",
    };
    Ok(format!("The agent of this machine {said}.\n{then}"))
}

/// Why the machine's configuration was not read.
enum Unread {
    /// It cannot be, and this is said of its file.
    Files(String),
    /// It is no configuration, and why.
    Broken(String),
}

/// What the machine's configuration holds, which is nothing where there is none.
fn configuration(file: &Path) -> Result<Map<String, Value>, Unread> {
    match fs::read(file) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Map::new()),
        Err(error) => Err(Unread::Files(failed(file)(error))),
        Ok(text) => match serde_json::from_slice(&text) {
            Ok(Value::Object(kept)) => Ok(kept),
            Ok(_) => Err(Unread::Broken("this is no JSON object".into())),
            Err(error) => Err(Unread::Broken(plain(&error.to_string()))),
        },
    }
}

/// Whether an agent holds the lock of this folder now.
fn runs(folder: &Path) -> bool {
    let lock = crate::lock(folder);
    lock.exists() && matches!(Lock::take(&lock), Ok(None))
}

fn said(first: [String; 1], details: Vec<String>) -> Vec<String> {
    let details = details.iter().map(|detail| format!("  {detail}"));
    first.into_iter().chain(details).collect()
}

/// A file that a system's `install` made, or that there is none.
#[cfg(unix)]
fn made(file: &Path) -> Result<Option<String>, String> {
    let text = match fs::read(file) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        text => text.map_err(failed(file))?,
    };
    match String::from_utf8(text) {
        Ok(text) if text.contains(MADE) => Ok(Some(text)),
        _ => Err(format!(
            "{}: `zae-tunnel agent install` did not make this file, so it is left as it is",
            shown(file),
        )),
    }
}

/// Makes such a file, whole or not at all, in a folder that is made where there is none.
fn make(file: &Path, text: &str) -> Result<(), String> {
    if let Some(folder) = file.parent() {
        fs::create_dir_all(folder).map_err(failed(folder))?;
    }
    let mut draft = file.as_os_str().to_owned();
    // No system takes one of this name for its own.
    draft.push(".new");
    let draft = PathBuf::from(draft);
    let written = fs::write(&draft, text).and_then(|()| fs::rename(&draft, file));
    written.map_err(|error| {
        let _ = fs::remove_file(&draft);
        failed(file)(error)
    })
}

/// Removes a file, if there is one.
fn remove(file: &Path) -> Result<(), String> {
    match fs::remove_file(file) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        removed => removed.map_err(failed(file)),
    }
}

/// A path as it is printed.
fn shown(path: &Path) -> String {
    plain(&path.to_string_lossy())
}

/// The path as a file of text can hold it.
fn text(path: &Path) -> Result<&str, String> {
    path.to_str()
        .ok_or_else(|| format!("{}: this path is not in UTF-8", shown(path)))
}

/// The words for an error of a file's.
fn failed(path: &Path) -> impl Fn(io::Error) -> String {
    let path = shown(path);
    move |error| format!("{path}: {error}")
}

/// The tool's name, without where it is.
#[cfg(unix)]
fn name(tool: &Path) -> String {
    shown(Path::new(tool.file_name().unwrap_or_default()))
}

/// Asks a tool of the system's, and gives what it printed or why it failed.
#[cfg(unix)]
fn ask<I: AsRef<OsStr>>(
    tool: impl AsRef<Path>,
    arguments: impl IntoIterator<Item = I>,
) -> Result<String, String> {
    let tool = tool.as_ref();
    let output = Command::new(tool)
        .args(arguments)
        .stdin(Stdio::null())
        .output()
        .map_err(|error| format!("{}: {error}", name(tool)))?;
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
    }
    let said = String::from_utf8_lossy(&output.stderr);
    let said: Vec<_> = said.lines().map(plain).collect();
    Err(match said.join(" ").trim() {
        "" => format!("{}: {}", name(tool), output.status),
        said => format!("{}: {said}", name(tool)),
    })
}
