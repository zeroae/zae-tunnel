//! Windows: the person's own Run key. Its command is `zae-tunnel agent start`, whose
//! console window is there for a moment: it starts `zae-tunnel agent agent` without
//! one, with a log, and ends.

use std::{
    env,
    ffi::c_void,
    io,
    os::windows::{io::AsRawHandle, process::CommandExt},
    path::Path,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use windows_registry::{CURRENT_USER, Key};
use windows_sys::Win32::{
    Foundation::{HANDLE_FLAG_INHERIT, SetHandleInformation},
    System::Threading::CREATE_NO_WINDOW,
};
use zae_tunnel_agent::Lock;

use super::{
    Agent, Installed, State, failed,
    run_key::{Kept, START, command},
    shown, text,
};
use crate::{CONFIG_DIR, plain};

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// Where Windows keeps that a person turned an entry of the Run key off.
const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
const NAME: &str = "zae-tunnel";
/// `ERROR_FILE_NOT_FOUND`, as the result of a call: a key or a value is not there.
const NOT_FOUND: i32 = 0x8007_0002_u32.cast_signed();

/// How long the agent may take to start, and to stop.
const PATIENCE: Duration = Duration::from_secs(30);
const PAUSE: Duration = Duration::from_millis(100);

/// None: the Run key's value keeps its name, and `install` writes over the value of an
/// earlier release.
pub enum Earlier {}

pub fn replace() -> Result<Option<Earlier>, String> {
    Ok(None)
}

pub fn install(agent: &Agent, _: Option<&Earlier>) -> Result<Installed, String> {
    let program = text(&agent.program)?;
    let command = command(program, |name| env::var_os(name).is_some())?;
    let folder = text(&agent.folder)?;
    let kept = kept()?;
    let before = entry()?;
    let same = before.as_ref() == Some(&command) && kept.folder()?.as_deref() == Some(folder);
    let runs = kept.runs();
    // Where a person turned it off, it would start no more than before.
    forget(APPROVED)?;
    if !(same && runs) {
        let started = kept
            .stop(PATIENCE)
            .and_then(|()| kept.keep(folder))
            .and_then(|()| {
                let key = CURRENT_USER.create(RUN).map_err(refused)?;
                key.set_string(NAME, &command).map_err(refused)?;
                start_at(&agent.program, &kept)
            });
        if let Err(error) = started {
            if before.is_none() {
                // What failed is said, and not what fails after it.
                let _ = undo(&kept);
            }
            return Err(error);
        }
    }
    Ok(Installed {
        state: if runs { State::Running } else { State::Started },
        set: vec![
            format!(r"registry: HKEY_CURRENT_USER\{RUN}, value {NAME}"),
            format!("logs: {}", shown(&kept.log())),
        ],
    })
}

/// The agent's value in the Run key, where `install` set it.
pub fn installed() -> Result<Option<String>, String> {
    let set = entry()?.is_some();
    Ok(set.then(|| format!(r"registry: HKEY_CURRENT_USER\{RUN}, value {NAME}")))
}

pub fn uninstall() -> Result<Option<Vec<String>>, String> {
    let kept = kept()?;
    if entry()?.is_none() && kept.folder()?.is_none() && !kept.log().exists() {
        return Ok(None);
    }
    undo(&kept)?;
    Ok(Some(vec![
        format!(r"removed: HKEY_CURRENT_USER\{RUN}, value {NAME}"),
        format!("removed: {}", shown(&kept.log())),
    ]))
}

/// The command in the Run key, which starts an agent that is installed.
pub fn start() -> Result<String, String> {
    let kept = kept()?;
    if !kept.runs() {
        let program = env::current_exe();
        let unknown = |error| format!("this program's own path is not known: {error}");
        start_at(&program.map_err(unknown)?, &kept)?;
    }
    Ok("The agent runs.".into())
}

/// The agent itself, which stops when it is uninstalled.
pub async fn agent() -> Result<String, String> {
    let kept = kept()?;
    let folder = crate::folder()?;
    if kept.folder()?.is_none() {
        return Err(not_installed());
    }
    // Whoever looks whether it runs has the lock for a moment.
    let running = retry(Duration::from_secs(2), || {
        Lock::take(&kept.running()).map_err(failed(&kept.running()))
    })?;
    let Some(_running) = running else {
        return Err("it runs already".into());
    };
    let stop = async {
        tokio::select! {
            () = kept.gone() => {}
            () = crate::stopped() => {}
        }
    };
    tokio::pin!(stop);
    // One in the foreground goes first.
    let lock = loop {
        let lock = Lock::take(&crate::lock(&folder));
        if let Some(lock) = lock.map_err(failed(&folder))? {
            break lock;
        }
        tokio::select! {
            () = &mut stop => return Ok("Stopped.".into()),
            () = tokio::time::sleep(Duration::from_secs(5)) => {}
        }
    };
    crate::run_tunnels(&folder, lock, stop).await
}

/// Starts the agent that is installed, and sees that it runs.
fn start_at(program: &Path, kept: &Kept) -> Result<(), String> {
    let folder = kept.folder()?.ok_or_else(not_installed)?;
    let place = kept.log();
    let log = kept.open_log().map_err(failed(&place))?;
    let errors = log.try_clone().map_err(failed(&place))?;
    keep_to_itself();
    let mut command = Command::new(program);
    command
        .args(["agent", "agent"])
        .env(CONFIG_DIR, folder)
        .stdin(Stdio::null())
        .stdout(log)
        .stderr(errors)
        .creation_flags(CREATE_NO_WINDOW);
    if let Some(folder) = program.parent() {
        // It holds no folder of another's.
        command.current_dir(folder);
    }
    let mut agent = command.spawn().map_err(failed(program))?;
    let until = Instant::now() + PATIENCE;
    while !kept.runs() {
        let ended = agent.try_wait().map_err(failed(program))?;
        if ended.is_some() || Instant::now() >= until {
            return Err(format!("the agent does not start: see {}", shown(&place)));
        }
        thread::sleep(PAUSE);
    }
    Ok(())
}

/// Has no process that this one starts hold what this one writes to, so that whoever
/// reads that sees it end when this process does.
fn keep_to_itself() {
    for handle in [
        io::stdin().as_raw_handle(),
        io::stdout().as_raw_handle(),
        io::stderr().as_raw_handle(),
    ] {
        let handle: *mut c_void = handle;
        // SAFETY: it takes any value for a handle. One that is none, it refuses.
        unsafe { SetHandleInformation(handle, HANDLE_FLAG_INHERIT, 0) };
    }
}

/// Stops the agent, and removes all that `install` set.
fn undo(kept: &Kept) -> Result<(), String> {
    kept.stop(PATIENCE)?;
    forget(RUN)?;
    forget(APPROVED)?;
    // The agent has its log open until its very end.
    let cleared = retry(Duration::from_secs(5), || {
        Ok::<_, String>(kept.clear().is_ok().then_some(()))
    });
    match cleared? {
        Some(()) => Ok(()),
        None => kept.clear(),
    }
}

/// Our command in the Run key, if there is one.
fn entry() -> Result<Option<String>, String> {
    let Some(key) = found(CURRENT_USER.open(RUN))? else {
        return Ok(None);
    };
    match found(key.get_string(NAME))? {
        Some(command) if !command.ends_with(START) => Err(format!(
            r"HKEY_CURRENT_USER\{RUN}, value {NAME}: `zae-tunnel agent install` did not make this value, so it is left as it is"
        )),
        command => Ok(command),
    }
}

/// Removes our value from a key, if there is one.
fn forget(key: &str) -> Result<(), String> {
    let mut options = CURRENT_USER.options();
    let opened: windows_registry::Result<Key> = options.read().write().open(key);
    if let Some(key) = found(opened)? {
        found(key.remove_value(NAME))?;
    }
    Ok(())
}

/// What the registry has, if it has it.
fn found<T>(result: windows_registry::Result<T>) -> Result<Option<T>, String> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(error) if error.code().0 == NOT_FOUND => Ok(None),
        Err(error) => Err(refused(error)),
    }
}

fn refused(error: impl std::fmt::Display) -> String {
    format!("the registry: {}", plain(&error.to_string()))
}

/// Tries until there is something, or the time is up.
fn retry<T, E>(
    patience: Duration,
    attempt: impl Fn() -> Result<Option<T>, E>,
) -> Result<Option<T>, E> {
    let until = Instant::now() + patience;
    loop {
        let result = attempt()?;
        if result.is_some() || Instant::now() >= until {
            return Ok(result);
        }
        thread::sleep(PAUSE);
    }
}

fn not_installed() -> String {
    "the agent is not installed: to do so, zae-tunnel agent install".into()
}

/// In the local profile folder, whatever folder the tunnels are in: a person has one
/// Run key.
fn kept() -> Result<Kept, String> {
    let folder = dirs::data_local_dir().ok_or("no local profile folder is known")?;
    Ok(Kept::new(folder.join("zae-tunnel").join("agent")))
}
