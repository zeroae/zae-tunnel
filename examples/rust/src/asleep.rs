//! A client that sleeps: this program starts itself as a client of its own, which holds a
//! stream, and stops that process for a while, as a machine that sleeps does, and then
//! lets it go on. What the client said afterwards is what came of it.

use std::{fmt, path::Path, process::Stdio, time::Duration};

use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::Command,
    time::{sleep, timeout},
};
use zae_tunnel_client::Error;

/// What the sleeping client printed once it went on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asleep {
    pub slept: Duration,
    /// Whether it exited with 0, and what it printed.
    pub passed: bool,
    pub said: String,
}

/// How long the client has to be ready, and to say what came of it once it goes on.
const TAKING: Duration = Duration::from_secs(300);

/// Runs `program` with `arguments`, a client that prints `ready` once it holds a stream,
/// and has it echo once more after a line of its standard input. Once it is ready, it is
/// stopped for `slept`, then continued, and given the line.
pub async fn asleep(program: &Path, arguments: &[&str], slept: Duration) -> Result<Asleep, Error> {
    let failed = |why: String| Error::SessionLost(format!("the sleeping client: {why}"));
    let mut child = Command::new(program)
        .args(arguments)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|error| failed(error.to_string()))?;
    let id = child.id().ok_or_else(|| failed("it has no id".into()))?;
    let mut stdout = BufReader::new(child.stdout.take().expect("it is piped"));
    let mut first = String::new();
    let read = timeout(TAKING, stdout.read_line(&mut first)).await;
    if first.trim() != "ready" {
        let why = match read {
            Ok(_) => format!("it printed {first:?}, and not ready"),
            Err(_) => "it was not ready in time".into(),
        };
        return Err(failed(why));
    }

    signal("-STOP", id).await.map_err(failed)?;
    sleep(slept).await;
    signal("-CONT", id).await.map_err(failed)?;

    let mut stdin = child.stdin.take().expect("it is piped");
    stdin
        .write_all(b"\n")
        .await
        .map_err(|error| failed(error.to_string()))?;
    drop(stdin);
    let mut said = String::new();
    let ended = async {
        stdout.read_to_string(&mut said).await?;
        child.wait().await
    };
    let status = timeout(TAKING, ended).await;
    let status = status.map_err(|_| failed("it did not end in time".into()))?;
    let status = status.map_err(|error| failed(error.to_string()))?;
    Ok(Asleep {
        slept,
        passed: status.success(),
        said: said.trim().to_owned(),
    })
}

/// Sends a signal to a process, through `kill`, which is there wherever a process can be
/// stopped.
async fn signal(signal: &str, id: u32) -> Result<(), String> {
    let status = Command::new("kill")
        .args([signal, &id.to_string()])
        .status()
        .await
        .map_err(|error| format!("kill {signal}: {error}"))?;
    match status.success() {
        true => Ok(()),
        false => Err(format!("kill {signal} exited with {status}")),
    }
}

impl fmt::Display for Asleep {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "the client was stopped for {} s", self.slept.as_secs())?;
        write!(f, "{}", self.said)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A client that says when it was stopped for at least `slept`, by the time that
    /// passed between its `ready` and the line it read.
    #[cfg(unix)]
    const CLIENT: &str = r#"
        began=$(date +%s); echo ready; read -r line
        echo "stopped for at least: $(( $(date +%s) - began ))"
    "#;

    // Only where a process can be stopped: on Windows, the `kill` of Git's shell cannot
    // stop a native process (it exited with 1 on GitHub's runner, 2026-12-04), and the
    // full list runs on Linux alone.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_client_that_is_ready_is_stopped_continued_and_given_a_line() {
        let shell = Path::new("sh");

        let asleep = asleep(shell, &["-c", CLIENT], Duration::from_secs(2)).await;

        let asleep = asleep.unwrap();
        assert!(asleep.passed);
        let seconds: u64 = asleep.said.rsplit(' ').next().unwrap().parse().unwrap();
        assert!(seconds >= 2, "{}", asleep.said);
    }

    #[tokio::test]
    async fn a_client_that_is_not_ready_fails() {
        let asleep = asleep(Path::new("sh"), &["-c", "echo no"], Duration::ZERO).await;

        let error = asleep.unwrap_err().to_string();
        assert!(
            error.contains("printed \"no\\n\", and not ready"),
            "{error}"
        );
    }
}
