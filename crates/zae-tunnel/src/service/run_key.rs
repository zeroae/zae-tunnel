//! What is of Windows' Run key, and calls nothing of Windows.

use std::{
    fs::{self, File},
    io,
    path::PathBuf,
    thread,
    time::{Duration, Instant},
};

use zae_tunnel_agent::Lock;

use super::{failed, make, remove};
use crate::plain;

/// What the command has after the program.
pub const START: &str = " service start";

/// What Windows takes of a command in the Run key.
const LONGEST: usize = 260;

const LONGEST_LOG: u64 = 1 << 20;

/// The command that starts the agent from a program. `set` says whether there is an
/// environment variable of a name, which Windows puts in its place where the name is
/// between two `%`. Nothing keeps it from that.
pub fn command(program: &str, set: impl Fn(&str) -> bool) -> Result<String, String> {
    let names = program.split('%').skip(1);
    // What follows the last `%` is no name.
    let names = names.take(program.matches('%').count().saturating_sub(1));
    for name in names {
        if !name.is_empty() && set(name) {
            return Err(format!(
                "{}: Windows would put the variable {} in this path, so the program cannot \
                 start from it",
                plain(program),
                plain(name),
            ));
        }
    }
    // No path on Windows has a quotation mark in it.
    let command = format!("\"{program}\"{START}");
    if command.encode_utf16().count() > LONGEST {
        return Err(format!(
            "{}: this path is too long for Windows to start the program from it",
            plain(program),
        ));
    }
    Ok(command)
}

/// A folder that is there while the agent is installed, with what it needs to start and
/// to be stopped: no signal can ask a process without a console to stop.
pub struct Kept {
    place: PathBuf,
}

impl Kept {
    pub fn new(place: PathBuf) -> Kept {
        Kept { place }
    }

    /// The folder that the agent's tunnels are in, while it is installed.
    pub fn folder(&self) -> Result<Option<String>, String> {
        let file = self.installed();
        match fs::read_to_string(&file) {
            Ok(folder) => Ok(Some(folder)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(failed(&file)(error)),
        }
    }

    pub fn keep(&self, folder: &str) -> Result<(), String> {
        make(&self.installed(), folder)
    }

    /// The file that the agent has a lock on while it runs.
    pub fn running(&self) -> PathBuf {
        self.place.join("running")
    }

    pub fn runs(&self) -> bool {
        let running = self.running();
        running.exists() && matches!(Lock::take(&running), Ok(None))
    }

    /// Waits until the agent is no longer installed.
    pub async fn gone(&self) {
        let installed = self.installed();
        while installed.exists() {
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    }

    /// Has the agent stop.
    pub fn stop(&self, patience: Duration) -> Result<(), String> {
        remove(&self.installed())?;
        let until = Instant::now() + patience;
        while self.runs() {
            if Instant::now() >= until {
                return Err("the agent does not stop".into());
            }
            thread::sleep(Duration::from_millis(100));
        }
        Ok(())
    }

    /// Removes all of it.
    pub fn clear(&self) -> Result<(), String> {
        match fs::remove_dir_all(&self.place) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            removed => removed.map_err(failed(&self.place)),
        }
    }

    pub fn log(&self) -> PathBuf {
        self.place.join("agent.log")
    }

    /// The log, for an agent that starts.
    pub fn open_log(&self) -> io::Result<File> {
        let log = self.log();
        if fs::metadata(&log).is_ok_and(|log| log.len() > LONGEST_LOG) {
            fs::remove_file(&log)?;
        }
        File::options().create(true).append(true).open(log)
    }

    fn installed(&self) -> PathBuf {
        self.place.join("folder")
    }
}

#[cfg(test)]
mod tests {
    use std::{
        fs, thread,
        time::{Duration, Instant},
    };

    use zae_tunnel_agent::Lock;

    use super::*;

    #[test]
    fn the_command_is_the_program_with_its_path_quoted() {
        let set = |name: &str| name == "TEMP";
        for program in [
            r"C:\Users\me\zae-tunnel.exe",
            r"C:\Users\Zoë & 'me'\100% é\zae-tunnel.exe",
            // No variable of that name.
            r"C:\%no such%\%TEMP\zae-tunnel.exe",
        ] {
            let command = command(program, set);
            assert_eq!(command.unwrap(), format!("\"{program}\" service start"));
        }
    }

    #[test]
    fn a_program_that_windows_would_not_find_is_refused() {
        let set = |name: &str| name.eq_ignore_ascii_case("temp");
        assert_eq!(
            command(r"C:\100%\%Temp%\zae-tunnel.exe", set).unwrap_err(),
            "C:\\100%\\%Temp%\\zae-tunnel.exe: Windows would put the variable Temp in this \
             path, so the program cannot start from it"
        );
        // The whole command is 260 letters at most, in Windows' own count.
        let longest = format!(r"C:\{}\zae-tunnel.exe", "é".repeat(226));
        assert_eq!(command(&longest, set).unwrap().encode_utf16().count(), 260);
        let longer = longest.replace("é\\", "éé\\");
        assert!(
            command(&longer, set)
                .unwrap_err()
                .ends_with("this path is too long for Windows to start the program from it"),
        );
    }

    #[test]
    fn an_agent_stops_once_it_is_no_longer_installed() {
        let place = tempfile::tempdir().unwrap();
        let kept = Kept::new(place.path().join("service"));
        assert_eq!(kept.folder().unwrap(), None);
        kept.keep(r"C:\é").unwrap();
        assert_eq!(kept.folder().unwrap().as_deref(), Some(r"C:\é"));
        assert!(!kept.runs());

        let agents = Kept::new(place.path().join("service"));
        let running = Lock::take(&agents.running()).unwrap().unwrap();
        let agent = thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            runtime.block_on(agents.gone());
            drop(running);
        });
        assert!(kept.runs());

        kept.stop(Duration::from_secs(20)).unwrap();
        assert!(!kept.runs());
        agent.join().unwrap();
        assert_eq!(kept.folder().unwrap(), None);
        kept.clear().unwrap();
        assert!(!place.path().join("service").exists());
        // A second time is harmless.
        kept.stop(Duration::ZERO).unwrap();
        kept.clear().unwrap();
        assert!(!place.path().join("service").exists());
    }

    #[test]
    fn an_agent_that_does_not_stop_is_said() {
        let place = tempfile::tempdir().unwrap();
        let kept = Kept::new(place.path().to_owned());
        let _running = Lock::take(&kept.running()).unwrap().unwrap();
        let begun = Instant::now();
        let refused = kept.stop(Duration::from_millis(300)).unwrap_err();
        assert_eq!(refused, "the agent does not stop");
        assert!(begun.elapsed() >= Duration::from_millis(300));
    }

    #[test]
    fn a_long_log_begins_again_at_the_agents_next_start() {
        let place = tempfile::tempdir().unwrap();
        let kept = Kept::new(place.path().to_owned());
        for (length, left) in [(1 << 20, 1 << 20), ((1 << 20) + 1, 0)] {
            fs::write(kept.log(), vec![b'x'; length]).unwrap();
            drop(kept.open_log().unwrap());
            assert_eq!(fs::metadata(kept.log()).unwrap().len(), left);
        }
    }
}
