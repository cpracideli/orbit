use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::thread;

use portable_pty::{native_pty_system, CommandBuilder, MasterPty, PtySize};
use thiserror::Error;

use crate::osc133::{Osc133Event, Osc133Parser};

#[derive(Debug, Error)]
pub enum PtyError {
    #[error("failed to open PTY: {0}")]
    Open(String),
    #[error("failed to spawn shell '{program}': {reason}")]
    Spawn { program: String, reason: String },
    #[error("failed to acquire PTY stream: {0}")]
    Stream(String),
    #[error("failed to write to PTY: {0}")]
    Write(String),
    #[error("failed to resize PTY: {0}")]
    Resize(String),
}

#[derive(Debug, Clone)]
pub struct ShellConfig {
    pub program: String,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    pub cols: u16,
    pub rows: u16,
}

impl ShellConfig {
    pub fn for_cwd(cwd: impl Into<PathBuf>) -> Self {
        let (program, args) = default_shell();
        Self {
            program,
            args,
            cwd: cwd.into(),
            cols: 120,
            rows: 32,
        }
    }

    pub fn with_size(mut self, cols: u16, rows: u16) -> Self {
        self.cols = cols.max(2);
        self.rows = rows.max(1);
        self
    }
}

/// Detect the default interactive shell for the current operating system.
pub fn default_shell() -> (String, Vec<String>) {
    #[cfg(windows)]
    {
        if std::env::var_os("PATH")
            .map(|paths| std::env::split_paths(&paths).any(|dir| dir.join("pwsh.exe").is_file()))
            .unwrap_or(false)
        {
            return ("pwsh.exe".to_string(), vec!["-NoLogo".to_string()]);
        }

        if std::env::var_os("PATH")
            .map(|paths| {
                std::env::split_paths(&paths).any(|dir| dir.join("powershell.exe").is_file())
            })
            .unwrap_or(false)
        {
            return ("powershell.exe".to_string(), vec!["-NoLogo".to_string()]);
        }

        let comspec = std::env::var("COMSPEC").unwrap_or_else(|_| "cmd.exe".to_string());
        (comspec, Vec::new())
    }

    #[cfg(not(windows))]
    {
        if let Ok(shell) = std::env::var("SHELL") {
            if !shell.trim().is_empty() {
                return (shell, Vec::new());
            }
        }
        if std::path::Path::new("/bin/bash").exists() {
            ("/bin/bash".to_string(), Vec::new())
        } else {
            ("/bin/sh".to_string(), Vec::new())
        }
    }
}

pub type PtyWaker = Arc<dyn Fn() + Send + Sync>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PtyEvent {
    /// Raw bytes emitted by the PTY for terminal emulation.
    Output(Vec<u8>),
    /// Semantic shell integration markers parsed in parallel from the same bytes.
    Osc133(Osc133Event),
    Exited,
    Error(String),
}

/// Manages a local PTY shell session with a background reader thread.
pub struct LocalPtySession {
    shell_name: String,
    master: Mutex<Box<dyn MasterPty + Send>>,
    writer: Mutex<Box<dyn Write + Send>>,
    rx: Mutex<Receiver<PtyEvent>>,
}

impl LocalPtySession {
    pub fn spawn(config: ShellConfig) -> Result<Self, PtyError> {
        Self::spawn_with_waker(config, None)
    }

    pub fn spawn_with_waker(
        config: ShellConfig,
        waker: Option<PtyWaker>,
    ) -> Result<Self, PtyError> {
        let pty_system = native_pty_system();
        let pair = pty_system
            .openpty(PtySize {
                rows: config.rows,
                cols: config.cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|err| PtyError::Open(err.to_string()))?;

        let mut cmd = CommandBuilder::new(&config.program);
        for arg in &config.args {
            cmd.arg(arg);
        }
        if config.cwd.exists() {
            cmd.cwd(&config.cwd);
        }
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");

        let mut child = pair
            .slave
            .spawn_command(cmd)
            .map_err(|err| PtyError::Spawn {
                program: config.program.clone(),
                reason: err.to_string(),
            })?;

        drop(pair.slave);

        let mut reader = pair
            .master
            .try_clone_reader()
            .map_err(|err| PtyError::Stream(err.to_string()))?;

        let writer = pair
            .master
            .take_writer()
            .map_err(|err| PtyError::Stream(err.to_string()))?;

        let (tx, rx) = mpsc::channel::<PtyEvent>();

        thread::Builder::new()
            .name("orbit-pty-reader".to_string())
            .spawn(move || {
                let mut parser = Osc133Parser::new();
                let mut buf = [0u8; 4096];

                loop {
                    match reader.read(&mut buf) {
                        Ok(0) => {
                            let _ = tx.send(PtyEvent::Exited);
                            if let Some(ref wake) = waker {
                                wake();
                            }
                            break;
                        }
                        Ok(n) => {
                            let chunk = &buf[..n];
                            if tx.send(PtyEvent::Output(chunk.to_vec())).is_err() {
                                return;
                            }
                            for event in parser.feed(chunk) {
                                if tx.send(PtyEvent::Osc133(event)).is_err() {
                                    return;
                                }
                            }
                            if let Some(ref wake) = waker {
                                wake();
                            }
                        }
                        Err(err) => {
                            let _ = tx.send(PtyEvent::Error(err.to_string()));
                            let _ = tx.send(PtyEvent::Exited);
                            if let Some(ref wake) = waker {
                                wake();
                            }
                            break;
                        }
                    }
                }

                let _ = child.wait();
            })
            .map_err(|err| PtyError::Stream(err.to_string()))?;

        Ok(Self {
            shell_name: config.program,
            master: Mutex::new(pair.master),
            writer: Mutex::new(writer),
            rx: Mutex::new(rx),
        })
    }

    pub fn shell_name(&self) -> &str {
        &self.shell_name
    }

    pub fn send_command(&self, command: &str) -> Result<(), PtyError> {
        #[cfg(windows)]
        let line_ending = "\r\n";
        #[cfg(not(windows))]
        let line_ending = "\n";

        let payload = format!("{command}{line_ending}");
        self.write_bytes(payload.as_bytes())
    }

    pub fn send_interrupt(&self) -> Result<(), PtyError> {
        self.write_bytes(&[0x03])
    }

    pub fn write_bytes(&self, bytes: &[u8]) -> Result<(), PtyError> {
        let mut writer = self
            .writer
            .lock()
            .map_err(|_| PtyError::Write("writer lock poisoned".to_string()))?;
        writer
            .write_all(bytes)
            .map_err(|err| PtyError::Write(err.to_string()))?;
        writer
            .flush()
            .map_err(|err| PtyError::Write(err.to_string()))?;
        Ok(())
    }

    pub fn resize(&self, cols: u16, rows: u16) -> Result<(), PtyError> {
        let master = self
            .master
            .lock()
            .map_err(|_| PtyError::Resize("master lock poisoned".to_string()))?;
        master
            .resize(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|err| PtyError::Resize(err.to_string()))
    }

    pub fn drain_events(&self) -> Vec<PtyEvent> {
        let mut drained = Vec::new();
        if let Ok(rx) = self.rx.lock() {
            while let Ok(ev) = rx.try_recv() {
                drained.push(ev);
            }
        }
        drained
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_shell_returns_non_empty_program() {
        let (program, _args) = default_shell();
        assert!(!program.trim().is_empty());
    }

    #[test]
    fn shell_config_clamps_minimum_dimensions() {
        let cfg = ShellConfig::for_cwd(".").with_size(1, 0);
        assert_eq!(cfg.cols, 2);
        assert_eq!(cfg.rows, 1);

        let normal = ShellConfig::for_cwd(".").with_size(132, 42);
        assert_eq!(normal.cols, 132);
        assert_eq!(normal.rows, 42);
    }
}
