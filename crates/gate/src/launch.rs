//! Launching the DSH child and reading its launch line. The child runs with the current
//! environment; its stdout is read until the line with the launch url appears, then both of its
//! outputs keep flowing to this process's stderr with every `token=` value redacted. When the
//! child exits, the gate exits with its code (a service manager restarts it).

use std::ffi::{OsStr, OsString};
use std::process::{ExitStatus, Stdio};
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::{Mutex, oneshot};

use crate::token::{Listener, parse_launch_line, redact};

#[derive(Debug)]
pub enum LaunchError {
    Spawn(std::io::Error),
    /// The child exited before it printed its launch line.
    Exited(ExitStatus),
    /// No launch line within the timeout.
    Timeout(Duration),
}

impl std::fmt::Display for LaunchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LaunchError::Spawn(e) => write!(f, "cannot start DSH: {e}"),
            LaunchError::Exited(status) => write!(f, "DSH exited before it printed its launch line ({status})"),
            LaunchError::Timeout(limit) => write!(f, "DSH printed no launch line within {} s", limit.as_secs()),
        }
    }
}

impl std::error::Error for LaunchError {}

/// A running DSH child whose launch line was read. The token stays private.
pub struct Launched {
    child: Mutex<Child>,
    token: String,
    listener: Listener,
    reaped: Mutex<Option<ExitStatus>>,
}

impl Launched {
    /// The loopback listener DSH advertised.
    pub fn listener(&self) -> &Listener {
        &self.listener
    }

    /// The launch token as a fixed cookie-mint source.
    pub fn token(&self) -> &str {
        &self.token
    }

    /// Stop DSH.
    pub async fn kill(&self) {
        let mut child = self.child.lock().await;
        if let Err(e) = child.kill().await {
            warn!("stopping DSH: {e}");
        }
    }

    /// DSH's exit status, reaped once; later calls return the same status. `None` when the
    /// child could not be waited for (treat it as a failure).
    pub async fn wait(&self) -> Option<ExitStatus> {
        let mut reaped = self.reaped.lock().await;
        if let Some(status) = *reaped {
            return Some(status);
        }
        let status = {
            let mut child = self.child.lock().await;
            match child.wait().await {
                Ok(status) => Some(status),
                Err(e) => {
                    warn!("waiting for DSH: {e}");
                    None
                }
            }
        };
        if status.is_some() {
            *reaped = status;
        }
        status
    }
}

/// Spawn `program args` with the current environment and read its stdout until the launch
/// line appears (at most `limit`). Both outputs are forwarded to stderr, redacted, for as
/// long as the child lives.
pub async fn launch(program: &OsStr, args: &[OsString], limit: Duration) -> Result<Launched, LaunchError> {
    let mut child = Command::new(program)
        .args(args)
        // DSH reads nothing from the terminal; the gate's own stdin is its control channel.
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(LaunchError::Spawn)?;
    let stdout = child.stdout.take().expect("stdout is piped");
    let stderr = child.stderr.take().expect("stderr is piped");
    let (found_tx, found_rx) = oneshot::channel::<(Listener, String)>();
    tokio::spawn(forward_stdout(stdout, found_tx));
    tokio::spawn(forward_stderr(stderr));

    let found = tokio::time::timeout(limit, found_rx).await;
    let (listener, token) = match found {
        Ok(Ok(found)) => found,
        Ok(Err(_)) => {
            // Stdout closed without a launch line: DSH exited (or prints nothing).
            let status = child.wait().await.unwrap_or_default();
            return Err(LaunchError::Exited(status));
        }
        Err(_) => {
            let _ = child.kill().await;
            let _ = child.wait().await;
            return Err(LaunchError::Timeout(limit));
        }
    };
    info!("DSH advertised its listener on {}", listener.authority());
    Ok(Launched { child: Mutex::new(child), token, listener, reaped: Mutex::new(None) })
}

async fn forward_stdout(stdout: tokio::process::ChildStdout, found: oneshot::Sender<(Listener, String)>) {
    let mut lines = BufReader::new(stdout).lines();
    let mut found = Some(found);
    while let Ok(Some(line)) = lines.next_line().await {
        if found.is_some() && let Some((listener, token)) = parse_launch_line(&line) {
            if let Some(sender) = found.take() {
                let _ = sender.send((listener, token));
            }
            continue;
        }
        eprintln!("{}", redact(&line));
    }
}

async fn forward_stderr(stderr: tokio::process::ChildStderr) {
    let mut lines = BufReader::new(stderr).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        eprintln!("{}", redact(&line));
    }
}
