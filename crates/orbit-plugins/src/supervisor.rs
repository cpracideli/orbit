//! Starts, stops and watches plugin processes.
//!
//! Orbit owns one [`Supervisor`] and calls [`Supervisor::poll`] regularly.
//! Nothing starts or restarts by itself. Only [`Supervisor::start`] is slow, as
//! it reads the whole plugin folder; keep the supervisor off the UI thread.
//!
//! Processes run as the user and are not sandboxed by Orbit.

use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::sync::mpsc::{TryRecvError, TrySendError};
use std::time::{Duration, Instant};

use semver::Version;

use crate::grants::{GrantStatus, GrantStore};
use crate::manifest::Capability;
use crate::process::{clean_env, missing_runtime, Env, Incoming, Log, Running, QUEUE};
use crate::rpc::{Id, Message, MAX_MESSAGE_BYTES};
use crate::safe_mode::SafeModeReason;
use crate::scan::{reload, Plugin};
use crate::{storage, store};

/// This many crashes within [`CRASH_WINDOW`] disable a plugin.
pub const MAX_CRASHES: usize = 3;
pub const CRASH_WINDOW: Duration = Duration::from_secs(5 * 60);
/// How long a plugin may take to exit after its stdin closes.
pub const STOP_GRACE: Duration = Duration::from_secs(2);
/// How long to wait for the last messages of a process that already ended.
const DRAIN_GRACE: Duration = Duration::from_secs(1);

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum StartError {
    #[error("Safe Mode is on")]
    SafeMode(SafeModeReason),
    #[error("the plugin was disabled after crashing {MAX_CRASHES} times")]
    Disabled,
    #[error("the plugin is already running")]
    AlreadyRunning,
    /// The files on disk are no longer a valid plugin.
    #[error("invalid plugin: {0}")]
    Invalid(String),
    /// Not approved, or not with the files and capabilities it has now.
    #[error("the plugin needs approval")]
    NeedsApproval(GrantStatus),
    #[error("the plugin has no process")]
    NoProcess,
    #[error("could not start the plugin: {0}")]
    Spawn(String),
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum SendError {
    #[error("the plugin is not running")]
    NotRunning,
    #[error("the plugin is not reading its messages")]
    Busy,
    #[error("the message is too large")]
    TooLarge,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub plugin: String,
    pub kind: EventKind,
}

#[derive(Debug, Clone, PartialEq)]
pub enum EventKind {
    Message(Message),
    /// Ended after [`Supervisor::stop`].
    Stopped,
    /// Ended without being asked to, with any exit code, or was killed for
    /// breaking the protocol.
    Crashed {
        reason: String,
        /// Whether this crash disabled the plugin.
        disabled: bool,
    },
}

/// Recent crashes of one plugin.
#[derive(Default)]
struct Crashes(VecDeque<Instant>);

impl Crashes {
    /// Records a crash and returns whether there were too many.
    fn record(&mut self, now: Instant) -> bool {
        self.0
            .retain(|at| now.saturating_duration_since(*at) < CRASH_WINDOW);
        self.0.push_back(now);
        self.0.len() >= MAX_CRASHES
    }
}

struct Active {
    process: Running,
    /// The plugin as it was checked when the process started.
    plugin: Plugin,
    /// Set by `stop`: when to kill it.
    stop_by: Option<Instant>,
    /// Set once it ended: how, and until when to wait for its last messages.
    ended: Option<(String, Instant)>,
}

#[derive(Default)]
struct Slot {
    active: Option<Active>,
    crashes: Crashes,
    disabled: bool,
    log: Log,
}

/// Runs at most one process per plugin id. Dropping it kills all of them.
pub struct Supervisor {
    orbit: Version,
    safe_mode: Option<SafeModeReason>,
    env: Env,
    stop_grace: Duration,
    slots: HashMap<String, Slot>,
}

impl Supervisor {
    pub fn new(orbit: Version, safe_mode: Option<SafeModeReason>) -> Self {
        Self {
            orbit,
            safe_mode,
            env: clean_env(std::env::vars_os()),
            stop_grace: STOP_GRACE,
            slots: HashMap::new(),
        }
    }

    /// Starts the process of an approved plugin.
    ///
    /// The folder is read again and must match `grants` right now, whatever
    /// `plugin` says. The runtime opens the files after this check, so it does
    /// not stop a program that already runs as the user from swapping them in
    /// between.
    pub fn start(&mut self, plugin: &Plugin, grants: &GrantStore) -> Result<(), StartError> {
        if let Some(reason) = self.safe_mode {
            return Err(StartError::SafeMode(reason));
        }
        if let Some(slot) = self.slots.get(&plugin.manifest.id) {
            if slot.disabled {
                return Err(StartError::Disabled);
            }
            if slot.active.is_some() {
                return Err(StartError::AlreadyRunning);
            }
        }
        let current = reload(&plugin.dir, &self.orbit).map_err(StartError::Invalid)?;
        if current.manifest.id != plugin.manifest.id {
            return Err(StartError::Invalid("the plugin id changed".into()));
        }
        match grants.status(&current) {
            GrantStatus::Approved => {}
            status => return Err(StartError::NeedsApproval(status)),
        }
        let manifest = &current.manifest;
        let process = manifest.process.as_ref().ok_or(StartError::NoProcess)?;
        let running = Running::start(&current.dir, manifest, process, &self.env).map_err(|e| {
            StartError::Spawn(match e.kind() {
                std::io::ErrorKind::NotFound => missing_runtime(process),
                _ => e.to_string(),
            })
        })?;
        let slot = self.slots.entry(manifest.id.clone()).or_default();
        slot.log = running.log.clone();
        slot.active = Some(Active {
            process: running,
            plugin: current,
            stop_by: None,
            ended: None,
        });
        Ok(())
    }

    /// Asks a plugin to exit by closing its stdin, without waiting. `poll`
    /// kills it after [`STOP_GRACE`] and reports [`EventKind::Stopped`].
    pub fn stop(&mut self, id: &str) {
        let active = self.slots.get_mut(id).and_then(|s| s.active.as_mut());
        // A process that already ended by itself is still a crash.
        if let Some(active) = active.filter(|a| a.stop_by.is_none() && a.ended.is_none()) {
            active.process.close_input();
            active.stop_by = Some(Instant::now() + self.stop_grace);
        }
    }

    /// Queues a message without waiting for the plugin to read it.
    pub fn send(&mut self, id: &str, message: &Message) -> Result<(), SendError> {
        let outgoing = self
            .slots
            .get(id)
            .and_then(|s| s.active.as_ref())
            .filter(|a| a.ended.is_none())
            .and_then(|a| a.process.outgoing())
            .ok_or(SendError::NotRunning)?;
        let line = message.to_line();
        if line.len() > MAX_MESSAGE_BYTES + 1 {
            return Err(SendError::TooLarge);
        }
        outgoing.try_send(line).map_err(|e| match e {
            TrySendError::Full(_) => SendError::Busy,
            TrySendError::Disconnected(_) => SendError::NotRunning,
        })
    }

    /// Whether the running process of `id` may use `capability` now: Safe Mode off, not being
    /// stopped, and the approvals on disk, read again on every call, still allow it for the files
    /// it was started from. Reads a file, so keep it off the UI thread.
    pub fn allows(&self, config_dir: &Path, id: &str, capability: Capability) -> bool {
        self.safe_mode.is_none()
            && self
                .slots
                .get(id)
                .and_then(|s| s.active.as_ref())
                .filter(|a| a.stop_by.is_none() && a.ended.is_none())
                // Damaged approvals allow nothing.
                .is_some_and(|a| {
                    store::load_grants(config_dir)
                        .is_ok_and(|grants| grants.allows(&a.plugin, capability))
                })
    }

    /// The content hash the running process of `id` was started from.
    pub fn started_hash(&self, id: &str) -> Option<&str> {
        let active = self.slots.get(id)?.active.as_ref()?;
        Some(&active.plugin.sha256)
    }

    /// Answers a `storage.*` request that the process of `id` sent.
    ///
    /// Refused unless Safe Mode is off, the process is running and not being
    /// stopped, and the approvals on disk, read again for every request, still
    /// allow [`Capability::Storage`] for the files it was started from. Reads
    /// and writes files, so keep it off the UI thread.
    pub fn answer_storage(
        &mut self,
        config_dir: &Path,
        id: &str,
        request: Id,
        method: &str,
        params: Option<serde_json::Value>,
    ) -> Result<(), SendError> {
        let plugin = self
            .slots
            .get(id)
            .and_then(|s| s.active.as_ref())
            .filter(|a| {
                self.safe_mode.is_none()
                    && a.stop_by.is_none()
                    && a.ended.is_none()
                    && a.plugin
                        .manifest
                        .capabilities
                        .contains(&Capability::Storage)
            })
            .map(|a| &a.plugin);
        let result = match plugin {
            None => Err(storage::StorageError::Denied),
            Some(plugin) => storage::call(config_dir, id, method, params, || {
                // Damaged approvals allow nothing.
                store::load_grants(config_dir)
                    .is_ok_and(|grants| grants.allows(plugin, Capability::Storage))
            }),
        };
        let response = Message::Response {
            id: request,
            result: result.map_err(Into::into),
        };
        self.send(id, &response)
    }

    /// Collects messages and finished processes. Does not wait for plugins.
    pub fn poll(&mut self) -> Vec<Event> {
        let now = Instant::now();
        let mut events = Vec::new();
        for (id, slot) in &mut self.slots {
            let Some(active) = &mut slot.active else {
                continue;
            };
            let mut emit = |kind| {
                events.push(Event {
                    plugin: id.clone(),
                    kind,
                })
            };
            let Some(reason) = active.poll(now, &mut emit) else {
                continue;
            };
            let stopped = active.stop_by.is_some();
            slot.active = None;
            if stopped {
                emit(EventKind::Stopped);
            } else {
                slot.disabled = slot.crashes.record(now);
                emit(EventKind::Crashed {
                    reason,
                    disabled: slot.disabled,
                });
            }
        }
        events
    }

    /// Whether the plugin has a process, including one that is stopping.
    pub fn is_running(&self, id: &str) -> bool {
        self.slots.get(id).is_some_and(|s| s.active.is_some())
    }

    /// Whether the plugin crashed too often. Lasts until [`Supervisor::enable`]
    /// or until Orbit restarts.
    pub fn is_disabled(&self, id: &str) -> bool {
        self.slots.get(id).is_some_and(|s| s.disabled)
    }

    /// Lets a disabled plugin start again, forgetting its crashes.
    pub fn enable(&mut self, id: &str) {
        if let Some(slot) = self.slots.get_mut(id) {
            slot.disabled = false;
            slot.crashes = Crashes::default();
        }
    }

    /// The end of what the last process of the plugin wrote to stderr.
    pub fn log(&self, id: &str) -> String {
        self.slots
            .get(id)
            .map_or_else(String::new, |s| s.log.text())
    }
}

impl Active {
    /// Emits the waiting messages; returns how the process ended once it did.
    fn poll(&mut self, now: Instant, emit: &mut impl FnMut(EventKind)) -> Option<String> {
        if self.ended.is_none() {
            let how = match self.stop_by {
                Some(at) if now >= at => {
                    let _ = self.process.kill();
                    Some("killed".to_string())
                }
                _ => self.process.ended(),
            };
            self.ended = how.map(|how| (how, now + DRAIN_GRACE));
        }
        // Bounded, so that a plugin that never stops writing cannot hold Orbit.
        for _ in 0..QUEUE {
            match self.process.incoming.try_recv() {
                Ok(Incoming::Message(message)) => emit(EventKind::Message(message)),
                Ok(Incoming::Invalid(reason)) => {
                    let _ = self.process.kill();
                    return Some(reason.to_string());
                }
                Err(TryRecvError::Disconnected) => {
                    return self.ended.take().map(|(how, _)| how);
                }
                Err(TryRecvError::Empty) => break,
            }
        }
        match &self.ended {
            Some((how, until)) if now >= *until => Some(how.clone()),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use serde_json::{json, Value};
    use tempfile::TempDir;

    use super::*;
    use crate::rpc::Id;
    use crate::scan::scan;

    const ID: &str = "dev.example.a";
    const ORBIT: Version = Version::new(0, 115, 0);
    /// Answers every request with its params, until stdin closes.
    const ECHO: &str = "
import json, sys
for line in sys.stdin:
    m = json.loads(line)
    print(json.dumps({'jsonrpc': '2.0', 'id': m['id'], 'result': m['params']}), flush=True)
";

    struct Fixture {
        config: TempDir,
        plugin: Plugin,
        grants: GrantStore,
        supervisor: Supervisor,
        events: VecDeque<Event>,
    }

    fn scan_one(config: &Path) -> Plugin {
        let report = scan(config, &ORBIT, None);
        assert_eq!(report.rejected, []);
        report.plugins.into_iter().next().unwrap()
    }

    /// An approved plugin using `runtime` and `entry`.
    fn runtime_fixture(runtime: &str, entry: &str, code: &str) -> Fixture {
        let config = tempfile::tempdir().unwrap();
        let dir = config.path().join("plugins").join(ID).join("1.0.0");
        fs::create_dir_all(&dir).unwrap();
        let manifest = json!({
            "schemaVersion": 1, "id": ID, "name": "A", "version": "1.0.0",
            "engines": { "orbit": "*", "pluginApi": "1" },
            "process": { "runtime": runtime, "entry": entry },
            "capabilities": ["process:unsandboxed"],
        });
        fs::write(dir.join("plugin.json"), manifest.to_string()).unwrap();
        fs::write(dir.join(entry), code).unwrap();
        let plugin = scan_one(config.path());
        let mut grants = GrantStore::default();
        grants.approve(&plugin);
        Fixture {
            config,
            plugin,
            grants,
            supervisor: Supervisor::new(ORBIT, None),
            events: VecDeque::new(),
        }
    }

    /// An approved Python plugin with this `main.py`.
    fn fixture(code: &str) -> Fixture {
        runtime_fixture("python", "main.py", code)
    }

    impl Fixture {
        fn start(&mut self) -> Result<(), StartError> {
            self.supervisor.start(&self.plugin, &self.grants)
        }

        /// The next event; panics if none comes.
        fn next(&mut self) -> EventKind {
            let limit = Instant::now() + Duration::from_secs(20);
            while Instant::now() < limit {
                self.events.extend(self.supervisor.poll());
                if let Some(event) = self.events.pop_front() {
                    assert_eq!(event.plugin, ID);
                    return event.kind;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            panic!("no event; stderr: {}", self.supervisor.log(ID));
        }

        fn crash(&mut self) -> (String, bool) {
            match self.next() {
                EventKind::Crashed { reason, disabled } => (reason, disabled),
                other => panic!("{other:?}"),
            }
        }

        fn params(&mut self) -> Value {
            match self.next() {
                EventKind::Message(Message::Notification { params, .. }) => params.unwrap(),
                other => panic!("{other:?}"),
            }
        }
    }

    fn request(id: i64, params: Value) -> Message {
        Message::Request {
            id: Id::Number(id),
            method: "echo".into(),
            params: Some(params),
        }
    }

    #[test]
    fn starts_talks_and_stops() {
        let mut f = fixture(ECHO);
        assert_eq!(
            f.supervisor.send(ID, &request(1, json!([]))),
            Err(SendError::NotRunning)
        );
        f.start().unwrap();
        assert_eq!(f.start(), Err(StartError::AlreadyRunning));
        let params = json!({ "text": "two\nlines" });
        f.supervisor.send(ID, &request(7, params.clone())).unwrap();
        assert_eq!(
            f.next(),
            EventKind::Message(Message::Response {
                id: Id::Number(7),
                result: Ok(params)
            })
        );
        let huge = json!(["x".repeat(MAX_MESSAGE_BYTES)]);
        assert_eq!(
            f.supervisor.send(ID, &request(8, huge)),
            Err(SendError::TooLarge)
        );
        f.supervisor.stop(ID);
        assert_eq!(f.next(), EventKind::Stopped);
        assert!(!f.supervisor.is_running(ID));
        // Stopping is not a crash, and the plugin can start again.
        f.start().unwrap();
    }

    #[test]
    fn the_process_gets_a_clean_environment() {
        let mut f = fixture(
            "
import json, os, sys
print(json.dumps({'jsonrpc': '2.0', 'method': 'env', 'params': dict(os.environ)}), flush=True)
sys.stdin.read()
",
        );
        let mut vars: Vec<_> = std::env::vars_os().collect();
        vars.push(("ORBIT_HOOK_TOKEN".into(), "secret".into()));
        vars.push(("VAULT_VALUE".into(), "secret".into()));
        f.supervisor.env = clean_env(vars);
        f.start().unwrap();
        let env = f.params();
        assert!(env.get("PATH").is_some());
        assert!(!env.to_string().contains("secret"));
        assert!(!env.as_object().unwrap().keys().any(|k| k.contains("ORBIT")));
    }

    /// An approved copy of the Deno plugin that `orbit plugin new` writes.
    fn deno_fixture() -> Fixture {
        let config = tempfile::tempdir().unwrap();
        let dir = config.path().join("plugins").join(ID).join("0.1.0");
        crate::scaffold::create(&dir, ID, &ORBIT).unwrap();
        let plugin = scan_one(config.path());
        let mut grants = GrantStore::default();
        grants.approve(&plugin);
        Fixture {
            config,
            plugin,
            grants,
            supervisor: Supervisor::new(ORBIT, None),
            events: VecDeque::new(),
        }
    }

    #[cfg(unix)]
    fn call(f: &mut Fixture, id: i64, method: &str, params: Value) -> Result<Value, Value> {
        let request = Message::Request {
            id: Id::Number(id),
            method: method.into(),
            params: Some(params),
        };
        f.supervisor.send(ID, &request).unwrap();
        match f.next() {
            EventKind::Message(Message::Response { result, .. }) => {
                result.map_err(|e| json!(e.code))
            }
            other => panic!("{other:?}"),
        }
    }

    /// A `deno` that reports how it was started and then answers requests.
    #[cfg(unix)]
    #[test]
    fn deno_is_started_with_its_flags_and_a_clean_environment() {
        use std::os::unix::fs::PermissionsExt as _;

        const SHIM: &str = "#!/usr/bin/env python3
import json, os, sys
def out(m):
    print(json.dumps(dict(m, jsonrpc='2.0')), flush=True)
out({'method': 'started', 'params': {'args': sys.argv[1:], 'env': dict(os.environ)}})
for line in sys.stdin:
    m = json.loads(line)
    out({'id': m['id'], 'result': m['method']})
";
        let bin = tempfile::tempdir().unwrap();
        let shim = bin.path().join("deno");
        fs::write(&shim, SHIM).unwrap();
        fs::set_permissions(&shim, fs::Permissions::from_mode(0o755)).unwrap();

        let mut f = deno_fixture();
        let parent = std::env::var_os("PATH").unwrap_or_default();
        let folders =
            std::iter::once(bin.path().to_path_buf()).chain(std::env::split_paths(&parent));
        f.supervisor.env = clean_env([
            ("PATH".into(), std::env::join_paths(folders).unwrap()),
            ("ORBIT_HOOK_TOKEN".into(), "secret".into()),
            ("ANTHROPIC_API_KEY".into(), "secret".into()),
        ]);
        // A fork elsewhere in the test binary can keep the new file busy.
        let mut started = f.start();
        for _ in 0..50 {
            if !matches!(&started, Err(StartError::Spawn(e)) if e.contains("busy")) {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
            started = f.start();
        }
        started.unwrap();

        let report = f.params();
        let args: Vec<_> = report["args"].as_array().unwrap().clone();
        let flags = [
            "run",
            "--no-prompt",
            "--no-remote",
            "--no-npm",
            "--no-config",
            "--no-lock",
        ];
        assert_eq!(args[..args.len() - 1], flags.map(Value::from));
        let entry = args.last().unwrap().as_str().unwrap();
        assert!(Path::new(entry).is_absolute() && entry.ends_with("main.ts"));
        let env = report["env"].as_object().unwrap();
        assert_eq!(env["DENO_NO_UPDATE_CHECK"], "1");
        assert_eq!(env["NO_COLOR"], "1");
        assert!(!env.contains_key("ORBIT_HOOK_TOKEN"));
        assert!(!env.contains_key("ANTHROPIC_API_KEY"));

        for (id, method) in [(1, "command.run"), (2, "hook.run")] {
            assert_eq!(call(&mut f, id, method, json!({})), Ok(json!(method)));
        }
    }

    /// Runs the scaffolded `main.ts`, only where Deno is installed.
    #[cfg(unix)]
    #[test]
    fn the_scaffold_answers_with_a_real_deno() {
        let found = std::env::var_os("PATH")
            .is_some_and(|p| std::env::split_paths(&p).any(|d| d.join("deno").is_file()));
        if !found {
            return;
        }
        let mut f = deno_fixture();
        f.start().unwrap();
        let hello = json!({ "command": "hello" });
        assert_eq!(
            call(&mut f, 1, "command.run", hello),
            Ok(json!({ "message": "Hello from your plugin!" }))
        );
        let other = json!({ "command": "nope" });
        assert_eq!(call(&mut f, 2, "command.run", other), Err(json!(-32601)));
        assert_eq!(
            call(&mut f, 3, "nope", json!({})),
            Err(json!(-32601)),
            "{}",
            f.supervisor.log(ID)
        );
    }

    #[cfg(windows)]
    fn program_on_path(name: &str) -> bool {
        let exts: Vec<String> = std::env::var_os("PATHEXT")
            .map(|v| {
                v.to_string_lossy()
                    .split(';')
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_else(|| vec![".EXE".into(), ".CMD".into(), ".BAT".into()]);
        std::env::var_os("PATH").is_some_and(|p| {
            std::env::split_paths(&p).any(|dir| {
                dir.join(name).is_file()
                    || exts
                        .iter()
                        .any(|ext| dir.join(format!("{name}{ext}")).is_file())
            })
        })
    }

    #[test]
    fn a_missing_runtime_is_explained_and_is_not_a_crash() {
        let empty = tempfile::tempdir().unwrap();
        let python = if cfg!(windows) { "python" } else { "python3" };
        let cases = [
            (
                "deno",
                deno_fixture(),
                "deno is not installed or not in PATH (install Deno to run this plugin)"
                    .to_string(),
            ),
            (
                "node",
                runtime_fixture("node", "main.js", ""),
                "node is not installed or not in PATH (install Node.js to run this plugin)"
                    .to_string(),
            ),
            (
                python,
                runtime_fixture("python", "main.py", ""),
                format!(
                    "{python} is not installed or not in PATH (install Python 3 to run this plugin)"
                ),
            ),
        ];
        for (program, mut f, expected) in cases {
            // On Windows, `std::process::Command` resolves bare program names
            // against the parent process's PATH, ignoring the child's PATH.
            #[cfg(windows)]
            if program_on_path(program) {
                continue;
            }
            let _ = program;
            f.supervisor.env = vec![("PATH".into(), empty.path().into())];
            for _ in 0..=MAX_CRASHES {
                assert_eq!(f.start(), Err(StartError::Spawn(expected.clone())));
            }
            assert!(!f.supervisor.is_disabled(ID));
        }

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mut f = runtime_fixture(
                "native",
                "main.sh",
                "#!/nonexistent-orbit-test-interpreter\n",
            );
            fs::set_permissions(
                f.plugin.dir.join("main.sh"),
                fs::Permissions::from_mode(0o755),
            )
            .unwrap();
            let expected =
                "the entry executable \"main.sh\", or the interpreter it names, was not found"
                    .to_string();
            for _ in 0..=MAX_CRASHES {
                let mut result = f.start();
                for _ in 0..50 {
                    if !matches!(&result, Err(StartError::Spawn(e)) if e.contains("busy")) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(20));
                    result = f.start();
                }
                assert_eq!(result, Err(StartError::Spawn(expected.clone())));
            }
            assert!(!f.supervisor.is_disabled(ID));
        }
    }

    #[test]
    fn three_crashes_disable_the_plugin() {
        let mut f = fixture("import sys; print('boom', file=sys.stderr); sys.exit(3)");
        for crash in 1..=MAX_CRASHES {
            f.start().unwrap();
            let (reason, disabled) = f.crash();
            assert!(reason.contains('3'), "{reason}");
            assert_eq!(disabled, crash == MAX_CRASHES);
        }
        assert!(f.supervisor.is_disabled(ID));
        assert_eq!(f.start(), Err(StartError::Disabled));
        f.supervisor.enable(ID);
        f.start().unwrap();
        assert!(!f.crash().1);
    }

    #[test]
    fn old_crashes_are_forgotten() {
        let start = Instant::now();
        let mut crashes = Crashes::default();
        assert!(!crashes.record(start));
        assert!(!crashes.record(start + Duration::from_secs(1)));
        assert!(!crashes.record(start + CRASH_WINDOW));
        assert!(crashes.record(start + CRASH_WINDOW));
    }

    #[test]
    fn the_last_messages_come_before_the_crash() {
        let mut f = fixture("print('{\"jsonrpc\":\"2.0\",\"method\":\"bye\",\"params\":[]}')");
        f.start().unwrap();
        assert_eq!(f.params(), json!([]));
        // Leaving with code 0 without being asked to is still a crash.
        f.crash();
    }

    #[test]
    fn breaking_the_protocol_is_a_crash() {
        for (code, expected) in [
            (
                "print('hello', flush=True)",
                "a message is not a JSON object",
            ),
            (
                "sys.stdout.write('x' * (1024 * 1024 + 1)); sys.stdout.flush()",
                "a message is too large",
            ),
        ] {
            let mut f = fixture(&format!("import sys\n{code}\nsys.stdin.read()"));
            f.start().unwrap();
            assert_eq!(f.crash().0, expected);
            assert!(!f.supervisor.is_running(ID));
        }
    }

    #[test]
    fn a_hanging_plugin_never_blocks() {
        let mut f = fixture("import time\nwhile True: time.sleep(60)");
        f.supervisor.stop_grace = Duration::from_millis(100);
        f.start().unwrap();
        let big = request(1, json!(["x".repeat(MAX_MESSAGE_BYTES / 2)]));
        let mut sent = 0;
        while f.supervisor.send(ID, &big).is_ok() {
            sent += 1;
            assert!(sent <= QUEUE + 2);
        }
        assert_eq!(f.supervisor.send(ID, &big), Err(SendError::Busy));
        f.supervisor.stop(ID);
        assert_eq!(f.next(), EventKind::Stopped);
    }

    #[test]
    fn safe_mode_starts_nothing() {
        let mut f = fixture(ECHO);
        for reason in [
            SafeModeReason::Flag,
            SafeModeReason::Environment,
            SafeModeReason::Disabled,
        ] {
            f.supervisor = Supervisor::new(ORBIT, Some(reason));
            assert_eq!(f.start(), Err(StartError::SafeMode(reason)));
            assert!(!f.supervisor.is_running(ID));
        }
    }

    #[test]
    fn the_folder_is_checked_again_before_starting() {
        let mut f = fixture(ECHO);
        // Changed after the scan: `plugin` still carries the approved hash.
        fs::write(f.plugin.dir.join("main.py"), "print('other')").unwrap();
        assert_eq!(
            f.start(),
            Err(StartError::NeedsApproval(GrantStatus::ContentChanged))
        );
        fs::write(f.plugin.dir.join("main.py"), ECHO).unwrap();
        f.start().unwrap();
        f.supervisor.stop(ID);
        assert_eq!(f.next(), EventKind::Stopped);

        // The same applies to every later start, and to revoked grants.
        fs::write(f.plugin.dir.join("extra.py"), "").unwrap();
        assert_eq!(
            f.start(),
            Err(StartError::NeedsApproval(GrantStatus::ContentChanged))
        );
        fs::remove_file(f.plugin.dir.join("extra.py")).unwrap();
        f.grants.revoke(ID, "1.0.0");
        assert_eq!(
            f.start(),
            Err(StartError::NeedsApproval(GrantStatus::NotApproved))
        );
        fs::remove_file(f.plugin.dir.join("main.py")).unwrap();
        assert_eq!(
            f.start(),
            Err(StartError::Invalid("main.py is missing".into()))
        );
        assert!(!f.supervisor.is_running(ID));
    }

    #[test]
    fn running_does_not_change_the_approved_content() {
        let mut f = fixture("import helper");
        fs::write(f.plugin.dir.join("helper.py"), ECHO).unwrap();
        f.plugin = scan_one(f.config.path());
        f.grants.approve(&f.plugin);
        for _ in 0..2 {
            f.start().unwrap();
            f.supervisor.send(ID, &request(1, json!([]))).unwrap();
            assert!(matches!(f.next(), EventKind::Message(_)));
            f.supervisor.stop(ID);
            assert_eq!(f.next(), EventKind::Stopped);
        }
    }

    /// Forwards each notification as a storage request and reports the answer.
    const STORE: &str = "
import json, sys
def out(m): print(json.dumps(m), flush=True)
for line in sys.stdin:
    m = json.loads(line)
    if 'method' in m:
        out({'jsonrpc': '2.0', 'id': 1, 'method': m['method'], 'params': m['params']})
    else:
        out({'jsonrpc': '2.0', 'method': 'answer', 'params': m})
";

    /// Sends one storage request through the plugin and returns the response.
    fn storage_call(f: &mut Fixture, method: &str, params: Value) -> Value {
        let ask = Message::Notification {
            method: method.into(),
            params: Some(params),
        };
        f.supervisor.send(ID, &ask).unwrap();
        let EventKind::Message(Message::Request { id, method, params }) = f.next() else {
            panic!("no request");
        };
        f.supervisor
            .answer_storage(f.config.path(), ID, id, &method, params)
            .unwrap();
        f.params()
    }

    #[test]
    fn storage_needs_the_capability_and_a_current_approval() {
        let set = json!({ "key": "a", "value": 1 });
        let get = json!({ "key": "a" });
        let mut f = fixture(STORE);
        f.start().unwrap();
        let answer = storage_call(&mut f, "storage.set", set.clone());
        assert_eq!(answer["error"]["code"], storage::DENIED);
        assert!(!storage::has_data(f.config.path(), ID));
        assert!(!f.config.path().join("plugin-data").exists());
        f.supervisor.stop(ID);
        assert_eq!(f.next(), EventKind::Stopped);

        let manifest = f.plugin.dir.join("plugin.json");
        let text = fs::read_to_string(&manifest).unwrap();
        let with = text.replace("process:unsandboxed\"", "process:unsandboxed\",\"storage\"");
        fs::write(&manifest, with).unwrap();
        f.plugin = scan_one(f.config.path());
        f.grants.approve(&f.plugin);
        let save = |grants: &GrantStore| {
            let bytes = serde_json::to_vec(grants).unwrap();
            fs::write(f.config.path().join(store::GRANTS_FILE), bytes).unwrap();
        };
        save(&f.grants);
        f.start().unwrap();
        assert!(storage_call(&mut f, "storage.set", set)["error"].is_null());
        let answer = storage_call(&mut f, "storage.get", get.clone());
        assert_eq!(answer["result"], json!({ "found": true, "value": 1 }));

        // Damaged approvals file denies storage without overwriting grants.
        fs::write(f.config.path().join(store::GRANTS_FILE), "{damaged").unwrap();
        let answer = storage_call(&mut f, "storage.get", get.clone());
        assert_eq!(answer["error"]["code"], storage::DENIED);
        let bytes = serde_json::to_vec(&f.grants).unwrap();
        fs::write(f.config.path().join(store::GRANTS_FILE), bytes).unwrap();

        // Revoked while running.
        store::disable(f.config.path(), ID).unwrap();
        let answer = storage_call(&mut f, "storage.get", get);
        assert_eq!(answer["error"]["code"], storage::DENIED);
    }

    #[test]
    fn a_relative_folder_is_refused() {
        let mut f = fixture(ECHO);
        f.plugin.dir = Path::new("plugins").join(ID).join("1.0.0");
        assert!(matches!(f.start(), Err(StartError::Invalid(_))));
        f.plugin.dir = f
            .config
            .path()
            .join("plugins")
            .join(ID)
            .join("..")
            .join(ID)
            .join("1.0.0");
        assert!(matches!(f.start(), Err(StartError::Invalid(_))));
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_that_became_a_link_is_refused() {
        let mut f = fixture(ECHO);
        let moved = f.config.path().join("moved");
        fs::rename(&f.plugin.dir, &moved).unwrap();
        std::os::unix::fs::symlink(&moved, &f.plugin.dir).unwrap();
        assert!(matches!(f.start(), Err(StartError::Invalid(_))));
    }

    /// Whether the process is gone or only waiting to be reaped.
    #[cfg(target_os = "linux")]
    fn is_dead(pid: &Value) -> bool {
        match fs::read_to_string(format!("/proc/{pid}/stat")) {
            Ok(stat) => stat.rsplit(") ").next().unwrap().starts_with(['Z', 'X']),
            Err(_) => true,
        }
    }

    #[cfg(windows)]
    fn is_dead(pid: &Value) -> bool {
        use windows_sys::Win32::Foundation::{CloseHandle, STILL_ACTIVE};
        use windows_sys::Win32::System::Threading::{
            GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        };
        let pid = pid.as_u64().unwrap() as u32;
        // SAFETY: querying a process id and closing the returned handle.
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if handle == 0 {
                return true;
            }
            let mut code = 0u32;
            let ok = GetExitCodeProcess(handle, &mut code) != 0;
            CloseHandle(handle);
            !ok || code != STILL_ACTIVE as u32
        }
    }

    #[cfg(any(target_os = "linux", windows))]
    #[test]
    fn descendants_die_with_the_plugin() {
        // Wait for one line from Orbit first so the process is already in its
        // Job Object on Windows before spawning the descendant.
        let spawn = "
import json, subprocess, sys
sys.stdin.readline()
p = subprocess.Popen([sys.executable, '-c', 'import time; time.sleep(300)'])
print(json.dumps({'jsonrpc': '2.0', 'method': 'child', 'params': [p.pid]}), flush=True)
";
        let wait_dead = |pid: &Value| {
            let limit = Instant::now() + Duration::from_secs(5);
            while !is_dead(pid) {
                assert!(Instant::now() < limit, "{pid} is alive");
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        // It exits by itself, leaving the child behind.
        let mut f = fixture(spawn);
        f.start().unwrap();
        f.supervisor.send(ID, &request(1, json!([]))).unwrap();
        let pid = f.params()[0].clone();
        f.crash();
        wait_dead(&pid);

        // Orbit quits while it is running.
        let mut f = fixture(&format!("{spawn}sys.stdin.read()"));
        f.start().unwrap();
        f.supervisor.send(ID, &request(1, json!([]))).unwrap();
        let pid = f.params()[0].clone();
        assert!(!is_dead(&pid));
        f.supervisor = Supervisor::new(ORBIT, None);
        wait_dead(&pid);
    }
}
