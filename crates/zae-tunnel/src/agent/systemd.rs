//! Linux: a unit of the person's own systemd manager, with lingering where the system
//! lets them turn it on. Without it, the manager and the agent stop when they log out.

use std::{
    fs,
    path::{Path, PathBuf},
};

use rustix::process::getuid;

use super::{Agent, Installed, MADE, State, ask, made, make, remove, shown, text};

const UNIT: &str = "zae-tunnel.service";
/// In the unit where it was us who turned lingering on. systemd reads no section of
/// such a name.
const LINGERING: &str = "\n[X-zae-tunnel]\nLingering=turned on\n";

pub fn install(agent: &Agent) -> Result<Installed, String> {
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
        if before.as_ref().is_some_and(|it| it.ends_with(LINGERING)) {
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
            let _ = undo(&unit);
            let _ = remove(&file);
        }
        return Err(error);
    }
    Ok(Installed {
        state: if runs { State::Running } else { State::Started },
        set: vec![
            format!("unit: {}", shown(&file)),
            format!("logs: journalctl --user --unit {UNIT}"),
            format!("lingering: {lingering}"),
        ],
    })
}

pub fn uninstall() -> Result<Option<Vec<String>>, String> {
    let file = file()?;
    if let Some(unit) = made(&file)? {
        manager("the agent cannot be stopped", "")?;
        return undo(&unit).map(Some);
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

/// Removes what an `install` of this unit set.
fn undo(unit: &str) -> Result<Vec<String>, String> {
    let file = file()?;
    let stopped = systemctl(&["disable", "--quiet", "--now", UNIT]);
    let ours = unit.ends_with(LINGERING);
    let lingering = if ours {
        disable_linger().map(|_| "turned off, as it was before")
    } else {
        Ok("left as it is")
    };
    // What says that lingering was ours stays until it is off.
    stopped?;
    let lingering = lingering?;
    remove(&file)?;
    let reloaded = systemctl(&["daemon-reload"]);
    // The manager of a person who is not logged in ended with their lingering, and
    // holds nothing.
    if !ours {
        reloaded?;
    }
    // It is refused where there is nothing to forget.
    let _ = systemctl(&["reset-failed", "--quiet", UNIT]);
    Ok(vec![
        format!("removed: {}", shown(&file)),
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
        format!(r#"/bin/sh -c "exec \"$$0\" run" {program}"#)
    } else {
        // In the program's own place, a `$` stands for itself.
        format!("{} run", quoted(program))
    };
    Ok(format!(
        "# {MADE}. To undo it: zae-tunnel agent uninstall\n\
         [Unit]\n\
         Description=zae-tunnel: the tunnels of this machine\n\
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
