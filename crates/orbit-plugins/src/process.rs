//! One plugin process: how it is launched, its pipes and how its tree is killed.

use std::collections::VecDeque;
use std::ffi::{OsStr, OsString};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;

use crate::manifest::{Manifest, Process, Runtime};
use crate::rpc::{Message, MAX_MESSAGE_BYTES};

/// Messages waiting in each direction. A plugin that writes faster than Orbit
/// reads blocks on its own pipe.
pub(crate) const QUEUE: usize = 32;
/// How much of the end of stderr is kept.
const LOG_BYTES: usize = 64 * 1024;

/// The only variables a plugin receives. Everything else may carry a secret:
/// `ORBIT_HOOK_TOKEN`, vault values, environment profiles, API keys, proxies.
#[cfg(not(windows))]
const ENV_ALLOWED: &[&str] = &["PATH", "HOME", "TMPDIR", "TZ", "LANG", "LC_ALL", "LC_CTYPE"];
#[cfg(windows)]
const ENV_ALLOWED: &[&str] = &[
    "PATH",
    "PATHEXT",
    "SystemRoot",
    "SystemDrive",
    "windir",
    "ComSpec",
    "TEMP",
    "TMP",
    "USERPROFILE",
    "APPDATA",
    "LOCALAPPDATA",
];

pub(crate) type Env = Vec<(OsString, OsString)>;

/// Keeps only the allowed variables, and only absolute folders in `PATH`: the
/// process starts in the plugin folder, so a relative one would search there.
pub(crate) fn clean_env(vars: impl IntoIterator<Item = (OsString, OsString)>) -> Env {
    let is = |name: &OsStr, allowed: &str| {
        if cfg!(windows) {
            name.eq_ignore_ascii_case(allowed)
        } else {
            name == allowed
        }
    };
    vars.into_iter()
        .filter(|(name, _)| ENV_ALLOWED.iter().any(|a| is(name, a)))
        .filter_map(|(name, value)| {
            if !is(&name, "PATH") {
                return Some((name, value));
            }
            let folders = std::env::split_paths(&value).filter(|p| p.is_absolute());
            let value = std::env::join_paths(folders).ok()?;
            // An empty PATH would search the plugin folder itself.
            (!value.is_empty()).then_some((name, value))
        })
        .collect()
}

/// Variables Orbit sets itself for a runtime, on top of the allowed ones.
fn runtime_env(runtime: Runtime) -> &'static [(&'static str, &'static str)] {
    match runtime {
        // No update check over the network, no colors or banners on stderr.
        Runtime::Deno => &[("DENO_NO_UPDATE_CHECK", "1"), ("NO_COLOR", "1")],
        _ => &[],
    }
}

/// What to tell the user when the program of `runtime` cannot be found.
pub(crate) fn missing_runtime(process: &Process) -> String {
    let (program, name) = match process.runtime {
        Runtime::Deno => ("deno", "Deno"),
        Runtime::Node => ("node", "Node.js"),
        Runtime::Python if cfg!(windows) => ("python", "Python 3"),
        Runtime::Python => ("python3", "Python 3"),
        Runtime::Native => {
            return format!(
                "the entry executable {:?}, or the interpreter it names, was not found",
                process.entry
            )
        }
        Runtime::Wasm => unreachable!("rejected by Manifest::parse"),
    };
    format!("{program} is not installed or not in PATH (install {name} to run this plugin)")
}

/// The program and arguments for a process declared by an approved manifest.
fn command_line(dir: &Path, manifest: &Manifest, process: &Process) -> (OsString, Vec<OsString>) {
    // An absolute path, so an entry can never be read as an option.
    let entry = dir.join(&process.entry).into_os_string();
    let (program, mut args): (&str, Vec<OsString>) = match process.runtime {
        Runtime::Deno => {
            // Remote and npm modules are refused because the approved hash
            // does not cover them, and a deno.json above the plugin is ignored.
            let mut args: Vec<OsString> = [
                "run",
                "--no-prompt",
                "--no-remote",
                "--no-npm",
                "--no-config",
                "--no-lock",
            ]
            .map(OsString::from)
            .into();
            if !manifest.net.allow.is_empty() {
                args.push(format!("--allow-net={}", manifest.net.allow.join(",")).into());
            }
            ("deno", args)
        }
        Runtime::Node => ("node", Vec::new()),
        // Without -B, __pycache__ would change the hash of the plugin folder.
        Runtime::Python if cfg!(windows) => ("python", vec!["-B".into()]),
        Runtime::Python => ("python3", vec!["-B".into()]),
        Runtime::Native => return (entry, Vec::new()),
        Runtime::Wasm => unreachable!("rejected by Manifest::parse"),
    };
    args.push(entry);
    (program.into(), args)
}

pub(crate) enum Incoming {
    Message(Message),
    /// The plugin broke the protocol; nothing else is read from it.
    Invalid(&'static str),
}

/// The end of what a plugin wrote to stderr.
#[derive(Clone, Default)]
pub(crate) struct Log(Arc<Mutex<VecDeque<u8>>>);

impl Log {
    fn push(&self, bytes: &[u8]) {
        let mut log = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        log.extend(bytes);
        let excess = log.len().saturating_sub(LOG_BYTES);
        log.drain(..excess);
    }

    pub(crate) fn text(&self) -> String {
        let mut log = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        String::from_utf8_lossy(log.make_contiguous()).into_owned()
    }
}

/// A started process. Dropping it kills the whole tree.
pub(crate) struct Running {
    child: Child,
    tree: Tree,
    reaped: bool,
    /// `None` after [`Running::close_input`].
    outgoing: Option<SyncSender<Vec<u8>>>,
    pub(crate) incoming: Receiver<Incoming>,
    pub(crate) log: Log,
}

impl Running {
    pub(crate) fn start(
        dir: &Path,
        manifest: &Manifest,
        process: &Process,
        env: &Env,
    ) -> io::Result<Self> {
        let (program, args) = command_line(dir, manifest, process);
        let mut command = Command::new(program);
        command
            .args(args)
            .current_dir(dir)
            .env_clear()
            .envs(env.iter().map(|(k, v)| (k, v)))
            .envs(runtime_env(process.runtime).iter().copied())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        Tree::prepare(&mut command);
        let mut child = command.spawn()?;
        let tree = match Tree::of(&child) {
            Ok(tree) => tree,
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(e);
            }
        };

        let (stdin, stdout, stderr) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take());
        let (outgoing, to_write) = sync_channel::<Vec<u8>>(QUEUE);
        let (parsed, incoming) = sync_channel(QUEUE);
        let log = Log::default();
        // The threads end when the pipes or channels close. They are never
        // joined: a descendant that left the tree may keep a pipe open.
        if let Some(mut stdin) = stdin {
            thread::spawn(move || {
                for line in to_write {
                    if stdin.write_all(&line).is_err() {
                        break;
                    }
                }
            });
        }
        if let Some(stdout) = stdout {
            thread::spawn(move || read_messages(stdout, &parsed));
        }
        if let Some(mut stderr) = stderr {
            let log = log.clone();
            thread::spawn(move || {
                let mut buffer = [0; 4096];
                while let Ok(n @ 1..) = stderr.read(&mut buffer) {
                    log.push(&buffer[..n]);
                }
            });
        }
        Ok(Self {
            child,
            tree,
            reaped: false,
            outgoing: Some(outgoing),
            incoming,
            log,
        })
    }

    pub(crate) fn outgoing(&self) -> Option<&SyncSender<Vec<u8>>> {
        self.outgoing.as_ref()
    }

    /// Closes stdin once the queued messages are written.
    pub(crate) fn close_input(&mut self) {
        self.outgoing = None;
    }

    /// If the process ended, kills what is left of its tree and says how it
    /// ended. Never blocks on a live process.
    pub(crate) fn ended(&mut self) -> Option<String> {
        match self.tree.has_ended(&mut self.child) {
            Ok(false) => None,
            Ok(true) => Some(match self.kill() {
                Ok(status) => status.to_string(),
                Err(e) => e.to_string(),
            }),
            Err(e) => {
                let _ = self.kill();
                Some(e.to_string())
            }
        }
    }

    /// Kills the whole tree and reaps the process.
    pub(crate) fn kill(&mut self) -> io::Result<std::process::ExitStatus> {
        // Once reaped, the process id may belong to someone else.
        if !self.reaped {
            self.tree.kill();
            let _ = self.child.kill();
            self.reaped = true;
        }
        self.child.wait()
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.kill();
    }
}

fn read_messages(stdout: impl Read, parsed: &SyncSender<Incoming>) {
    let mut reader = BufReader::new(stdout);
    let mut line = Vec::new();
    loop {
        line.clear();
        let limit = MAX_MESSAGE_BYTES as u64 + 1;
        match reader.by_ref().take(limit).read_until(b'\n', &mut line) {
            Ok(1..) => {}
            Ok(0) | Err(_) => return,
        }
        let message = if line.last() == Some(&b'\n') {
            Message::parse(&line)
        } else if line.len() > MAX_MESSAGE_BYTES {
            Err("a message is too large")
        } else {
            // The process ended in the middle of a line.
            return;
        };
        let (incoming, valid) = match message {
            Ok(message) => (Incoming::Message(message), true),
            Err(reason) => (Incoming::Invalid(reason), false),
        };
        if parsed.send(incoming).is_err() || !valid {
            return;
        }
    }
}

/// The process group led by the plugin process.
#[cfg(unix)]
struct Tree(rustix::process::Pid);

#[cfg(unix)]
impl Tree {
    fn prepare(command: &mut Command) {
        use std::os::unix::process::CommandExt as _;
        command.process_group(0);
    }

    fn of(child: &Child) -> io::Result<Self> {
        Ok(Self(rustix::process::Pid::from_child(child)))
    }

    /// Leaves the process unreaped, so its id still names the group.
    fn has_ended(&self, _child: &mut Child) -> io::Result<bool> {
        use rustix::process::{waitid, WaitId, WaitIdOptions};
        let options = WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT;
        Ok(waitid(WaitId::Pid(self.0), options)?.is_some())
    }

    fn kill(&self) {
        let _ = rustix::process::kill_process_group(self.0, rustix::process::Signal::KILL);
    }
}

/// A Job Object that kills its processes when closed, even if Orbit crashes.
#[cfg(windows)]
struct Tree(windows_sys::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl Tree {
    fn prepare(command: &mut Command) {
        use std::os::windows::process::CommandExt as _;
        command.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
    }

    fn of(child: &Child) -> io::Result<Self> {
        use std::os::windows::io::AsRawHandle as _;
        use windows_sys::Win32::System::JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
            SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
            JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        };
        // SAFETY: both pointers may be null; the result is checked below.
        let job = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if job == 0 {
            return Err(io::Error::last_os_error());
        }
        // From here on, dropping `tree` closes the handle.
        let tree = Self(job);
        // SAFETY: the structure is plain data for which all zeros is valid.
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: `job` is open, `info` outlives the call and has the size
        // given, and the child handle is open while `child` is borrowed.
        let ok = unsafe {
            SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                std::ptr::from_ref(&info).cast(),
                std::mem::size_of_val(&info) as u32,
            ) != 0
                && AssignProcessToJobObject(job, child.as_raw_handle() as _) != 0
        };
        if ok {
            Ok(tree)
        } else {
            Err(io::Error::last_os_error())
        }
    }

    fn has_ended(&self, child: &mut Child) -> io::Result<bool> {
        Ok(child.try_wait()?.is_some())
    }

    fn kill(&self) {
        // SAFETY: the handle stays open until `self` is dropped.
        unsafe { windows_sys::Win32::System::JobObjects::TerminateJobObject(self.0, 1) };
    }
}

#[cfg(windows)]
impl Drop for Tree {
    fn drop(&mut self) {
        // SAFETY: the handle was opened by `of` and is closed only here.
        unsafe { windows_sys::Win32::Foundation::CloseHandle(self.0) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest(runtime: &str, extra: &str) -> Manifest {
        let json = format!(
            r#"{{"schemaVersion":1,"id":"dev.example.a","name":"A","version":"1.0.0",
                "engines":{{"orbit":"*","pluginApi":"1"}},
                "process":{{"runtime":"{runtime}","entry":"-A.ts"}},{extra}}}"#
        );
        Manifest::parse(json.as_bytes()).unwrap()
    }

    fn line(manifest: &Manifest) -> (OsString, Vec<OsString>) {
        command_line(
            Path::new("/p"),
            manifest,
            manifest.process.as_ref().unwrap(),
        )
    }

    #[test]
    fn deno_gets_only_the_granted_network() {
        let entry = Path::new("/p").join("-A.ts").into_os_string();
        let (program, args) = line(&manifest("deno", r#""capabilities":[]"#));
        assert_eq!(program, "deno");
        for flag in [
            "--no-prompt",
            "--no-remote",
            "--no-npm",
            "--no-config",
            "--no-lock",
        ] {
            assert!(args.contains(&flag.into()), "missing {flag}");
        }
        assert!(!args
            .iter()
            .any(|a| a.to_string_lossy().starts_with("--allow")));
        assert_eq!(args.last(), Some(&entry));

        let (_, args) = line(&manifest(
            "deno",
            r#""capabilities":["net:allowlist"],"net":{"allow":["a.example.com:443","b.example.com:80"]}"#,
        ));
        let allowed: Vec<_> = args
            .iter()
            .filter(|a| a.to_string_lossy().starts_with("--allow"))
            .collect();
        assert_eq!(allowed, ["--allow-net=a.example.com:443,b.example.com:80"]);
    }

    #[test]
    fn only_deno_gets_extra_variables() {
        assert!(runtime_env(Runtime::Deno).contains(&("DENO_NO_UPDATE_CHECK", "1")));
        assert!(runtime_env(Runtime::Deno).contains(&("NO_COLOR", "1")));
        for runtime in [Runtime::Node, Runtime::Python, Runtime::Native] {
            assert!(runtime_env(runtime).is_empty());
        }
    }

    #[test]
    fn missing_runtime_names_each_runtime() {
        let process = |runtime, entry: &str| Process {
            runtime,
            entry: entry.into(),
        };
        assert_eq!(
            missing_runtime(&process(Runtime::Deno, "main.ts")),
            "deno is not installed or not in PATH (install Deno to run this plugin)"
        );
        assert_eq!(
            missing_runtime(&process(Runtime::Node, "main.js")),
            "node is not installed or not in PATH (install Node.js to run this plugin)"
        );
        let python = if cfg!(windows) { "python" } else { "python3" };
        assert_eq!(
            missing_runtime(&process(Runtime::Python, "main.py")),
            format!(
                "{python} is not installed or not in PATH (install Python 3 to run this plugin)"
            )
        );
        assert_eq!(
            missing_runtime(&process(Runtime::Native, "bin/plugin")),
            "the entry executable \"bin/plugin\", or the interpreter it names, was not found"
        );
    }

    #[test]
    fn a_path_without_absolute_folders_is_dropped() {
        let separators = if cfg!(windows) { ";;;" } else { ":::" };
        for path in ["", ".", "bin", separators] {
            assert!(clean_env([("PATH".into(), path.into())]).is_empty());
        }
    }

    #[test]
    fn the_environment_is_an_allowlist() {
        let keep = std::env::temp_dir();
        let path = std::env::join_paths([Path::new("."), &keep, Path::new("bin")]).unwrap();
        let vars = [
            ("PATH", path.as_os_str()),
            ("ORBIT_HOOK_TOKEN", OsStr::new("t")),
            ("ORBIT_API_URL", OsStr::new("u")),
            ("ANTHROPIC_API_KEY", OsStr::new("k")),
            ("HTTPS_PROXY", OsStr::new("http://user:pass@proxy")),
            ("LD_PRELOAD", OsStr::new("x.so")),
            ("NODE_OPTIONS", OsStr::new("--require=x")),
        ];
        let env = clean_env(vars.map(|(k, v)| (k.into(), v.into())));
        assert_eq!(env, [("PATH".into(), keep.into_os_string())]);
    }

    #[test]
    fn the_log_keeps_the_end() {
        let log = Log::default();
        log.push(&vec![b'a'; LOG_BYTES]);
        log.push(b"end");
        let text = log.text();
        assert_eq!(text.len(), LOG_BYTES);
        assert!(text.ends_with("aend"));
    }
}
