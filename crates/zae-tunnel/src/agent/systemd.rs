//! Linux: a unit of the person's own systemd manager, with lingering where the system
//! lets them turn it on. Without it, the manager and the agent stop when they log out.

use std::{
    fs,
    path::{Path, PathBuf},
};

use rustix::process::getuid;

use super::{Agent, Installed, MADE, State, ask, made, make, remove, shown, text};

const UNIT: &str = "zae-tunnel-agent.service";
/// The unit's name in releases before the agent's command was `agent run`.
const OLD: &str = "zae-tunnel.service";
/// What made a unit of that name, before and after `service install` was `agent install`.
const MADE_THEN: [&str; 2] = [MADE, "Made by `zae-tunnel service install`"];
/// In the unit where it was us who turned lingering on. systemd reads no section of
/// such a name.
const LINGERING: &str = "\n[X-zae-tunnel]\nLingering=turned on\n";

/// An agent that an earlier release installed under the unit's old name, which
/// [`replace`] stopped and removed.
pub struct Earlier {
    file: PathBuf,
    /// Whether it was us who turned lingering on.
    lingering: bool,
}

/// Stops and removes the agent that an earlier release installed under the unit's old
/// name, but not the lingering that it turned on, which the new unit keeps.
pub fn replace() -> Result<Option<Earlier>, String> {
    let Some((file, unit)) = old()? else {
        return Ok(None);
    };
    manager("the agent cannot be stopped", "")?;
    systemctl(&["disable", "--quiet", "--now", OLD])?;
    remove(&file)?;
    // It is refused where there is nothing to forget.
    let _ = systemctl(&["reset-failed", "--quiet", OLD]);
    let lingering = unit.ends_with(LINGERING);
    Ok(Some(Earlier { file, lingering }))
}

/// The unit of the old name and its text, where it was us who made it.
fn old() -> Result<Option<(PathBuf, String)>, String> {
    let file = file()?.with_file_name(OLD);
    // One that cannot be read is nobody's that we know of.
    let unit = fs::read_to_string(&file).ok();
    let ours = unit.filter(|unit| MADE_THEN.iter().any(|made| unit.contains(made)));
    Ok(ours.map(|unit| (file, unit)))
}

pub fn install(agent: &Agent, earlier: Option<&Earlier>) -> Result<Installed, String> {
    let mut unit = unit(agent)?;
    let file = file()?;
    let before = made(&file)?;
    manager(
        "the agent cannot start when you log in",
        "\nTo run it in the foreground: zae-tunnel agent run",
    )?;
    let runs = systemctl(&["is-active", "--quiet", UNIT]).is_ok();
    let uid = getuid().to_string();
    let always = "so the agent starts when this machine does, and runs on when you log out";
    let mut turned_on = false;
    let lingering = if lingers(&uid) {
        let ours = before.as_ref().is_some_and(|it| it.ends_with(LINGERING));
        if ours || earlier.is_some_and(|it| it.lingering) {
            unit += LINGERING;
        }
        format!("on already, {always}")
    } else {
        match loginctl(&["enable-linger", "--no-ask-password", &uid]) {
            Ok(_) => {
                turned_on = true;
                unit += LINGERING;
                format!("turned on, {always}")
            }
            Err(error) => format!(
                "off, so the agent stops when you log out. This system does not let you \
                 turn it on ({error}); an administrator can: loginctl enable-linger {uid}"
            ),
        }
    };
    // One that runs goes on, unless it is another now.
    let same = before.as_ref() == Some(&unit);
    let start = if same { "start" } else { "restart" };
    let written = make(&file, &unit).inspect_err(|_| {
        // No unit says that it was us.
        if turned_on {
            let _ = disable_linger();
        }
    });
    let installed = written
        .and_then(|()| systemctl(&["daemon-reload"]))
        .and_then(|_| systemctl(&["enable", "--quiet", UNIT]))
        .and_then(|_| systemctl(&[if runs { start } else { "start" }, UNIT]));
    if let Err(error) = installed {
        if before.is_none() {
            // What failed is said, and not what fails after it.
            let _ = undo(UNIT, &file, &unit);
            let _ = remove(&file);
        }
        return Err(error);
    }
    let replaced = earlier.map(|it| {
        let file = shown(&it.file);
        format!("replaced: {file}, the agent's unit before it was renamed")
    });
    let set = [
        format!("unit: {}", shown(&file)),
        format!("logs: journalctl --user --unit {UNIT}"),
        format!("lingering: {lingering}"),
    ];
    Ok(Installed {
        state: if runs { State::Running } else { State::Started },
        set: replaced.into_iter().chain(set).collect(),
    })
}

/// The agent's unit, where `install` made it.
pub fn installed() -> Result<Option<String>, String> {
    let file = file()?;
    Ok(made(&file)?.map(|_| format!("unit: {}", shown(&file))))
}

pub fn uninstall() -> Result<Option<Vec<String>>, String> {
    let Some((file, unit)) = old()? else {
        return uninstall_unit();
    };
    manager("the agent cannot be stopped", "")?;
    let undone = undo(OLD, &file, &unit)?;
    // Both are there only where somebody put the old one back: one lingering is said.
    match uninstall_unit()? {
        Some(mut also) => {
            also.insert(0, undone[0].clone());
            Ok(Some(also))
        }
        None => Ok(Some(undone)),
    }
}

/// Removes what `install` set under the unit's name.
fn uninstall_unit() -> Result<Option<Vec<String>>, String> {
    let file = file()?;
    if let Some(unit) = made(&file)? {
        manager("the agent cannot be stopped", "")?;
        return undo(UNIT, &file, &unit).map(Some);
    }
    // Whoever removed the unit's file removed no more than that.
    let link = file.with_file_name("default.target.wants").join(UNIT);
    let starts =
        fs::read_link(&link).is_ok_and(|to| to == file || to == Path::new("..").join(UNIT));
    let runs = runs_without(&file);
    if !starts && !runs {
        return Ok(None);
    }
    manager("the agent cannot be stopped", "")?;
    // systemd refuses to stop what it does not have.
    if runs {
        systemctl(&["stop", UNIT])?;
    }
    let mut undone = Vec::new();
    if starts {
        remove(&link)?;
        undone.push(format!("removed: {}", shown(&link)));
    }
    systemctl(&["daemon-reload"])?;
    let _ = systemctl(&["reset-failed", "--quiet", UNIT]);
    undone.push("lingering: left as it is".into());
    Ok(Some(undone))
}

/// Whether the agent runs, or is about to, though its unit's file is gone.
fn runs_without(file: &Path) -> bool {
    let properties = ["--property=ActiveState", "--property=FragmentPath"];
    let said = systemctl(&[&["show", UNIT], &properties[..]].concat()).unwrap_or_default();
    let value = |name| {
        let mut values = said.lines().filter_map(|line| line.strip_prefix(name));
        values.next().unwrap_or_default()
    };
    // systemd may have forgotten where it was from.
    let from = value("FragmentPath=");
    let ours = from.is_empty() || Path::new(from) == file;
    ours && !matches!(value("ActiveState="), "" | "inactive")
}

/// Removes what an `install` of a unit of this name set.
fn undo(name: &str, file: &Path, unit: &str) -> Result<Vec<String>, String> {
    let stopped = systemctl(&["disable", "--quiet", "--now", name]);
    let ours = unit.ends_with(LINGERING);
    let lingering = if ours {
        disable_linger().map(|_| "turned off, as it was before")
    } else {
        Ok("left as it is")
    };
    // What says that lingering was ours stays until it is off.
    stopped?;
    let lingering = lingering?;
    remove(file)?;
    let reloaded = systemctl(&["daemon-reload"]);
    // The manager of a person who is not logged in ended with their lingering, and
    // holds nothing.
    if !ours {
        reloaded?;
    }
    // It is refused where there is nothing to forget.
    let _ = systemctl(&["reset-failed", "--quiet", name]);
    Ok(vec![
        format!("removed: {}", shown(file)),
        format!("lingering: {lingering}"),
    ])
}

/// Sees that the person has a manager.
fn manager(otherwise: &str, instead: &str) -> Result<(), String> {
    match systemctl(&["show-environment"]) {
        Ok(_) => Ok(()),
        Err(error) => Err(format!(
            "you have no systemd manager of your own here, so {otherwise}: {error}{instead}"
        )),
    }
}

fn unit(agent: &Agent) -> Result<String, String> {
    let program = text(&agent.program)?;
    let folder = quoted(&format!("ZAE_TUNNEL_CONFIG_DIR={}", text(&agent.folder)?));
    let odd = |c: char| matches!(c, '\'' | '"' | '\\') || c.is_control();
    let start = if program.contains(odd) {
        // systemd runs no program of such a path.
        let program = quoted(program).replace('$', "$$");
        format!(r#"/bin/sh -c "exec \"$$0\" agent run" {program}"#)
    } else {
        // In the program's own place, a `$` stands for itself.
        format!("{} agent run", quoted(program))
    };
    Ok(format!(
        "# {MADE}. To undo it: zae-tunnel agent uninstall\n\
         [Unit]\n\
         Description=zae-tunnel: the agent of this machine\n\
         \n\
         [Service]\n\
         Type=exec\n\
         ExecStart={start}\n\
         Environment={folder}\n\
         Restart=on-failure\n\
         RestartSec=10\n\
         \n\
         [Install]\n\
         WantedBy=default.target\n",
    ))
}

/// A text as one word of a unit's line, in which `%` begins what systemd fills in.
fn quoted(text: &str) -> String {
    let mut word = String::from("\"");
    for c in text.chars() {
        match c {
            '"' | '\\' => word.extend(['\\', c]),
            '%' => word.push_str("%%"),
            c if c.is_ascii_control() => word.push_str(&format!("\\x{:02x}", u32::from(c))),
            c => word.push(c),
        }
    }
    word + "\""
}

fn file() -> Result<PathBuf, String> {
    let folder = dirs::config_dir().ok_or("no configuration folder is known")?;
    Ok(folder.join("systemd/user").join(UNIT))
}

/// Whether the person's manager runs while they are logged out. One who is neither
/// logged in nor lingers is not known to logind.
fn lingers(uid: &str) -> bool {
    let said = loginctl(&["show-user", uid, "--property=Linger", "--value"]);
    said.is_ok_and(|said| said.trim() == "yes")
}

fn disable_linger() -> Result<String, String> {
    let uid = getuid().to_string();
    loginctl(&["disable-linger", "--no-ask-password", &uid])
}

fn systemctl(arguments: &[&str]) -> Result<String, String> {
    ask("systemctl", ["--user"].iter().chain(arguments))
}

fn loginctl(arguments: &[&str]) -> Result<String, String> {
    ask("loginctl", arguments)
}
