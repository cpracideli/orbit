//! Runs the commands that approved plugins add to the Command Palette.
//!
//! A worker thread owns the [`Supervisor`], so reading plugin folders, starting processes and
//! waiting for answers never touch the UI thread. The worker is only created when a plugins folder
//! exists and Safe Mode is off.
//!
//! A command is delivered as the JSON-RPC 2.0 request `command.run` with the params
//! `{"command": "<id>"}`. The plugin answers within [`ANSWER_TIMEOUT`] with any result, or with an
//! error that is shown to the user.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use iced::futures::channel::mpsc::{unbounded, UnboundedReceiver};
use orbit_plugins::rpc::{Id, Message, RpcError};
use orbit_plugins::{
    scan, store, EventKind, GrantStatus, GrantStore, Plugin, StartError, Supervisor,
};
use semver::Version;
use serde_json::json;

use crate::cli_plugin::clean;

/// How long a plugin may take to answer a command before it is stopped.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(10);
/// How often the running plugins are checked.
const TICK: Duration = Duration::from_millis(100);
/// How long closing Orbit waits for the plugins to be killed.
const SHUTDOWN_WAIT: Duration = Duration::from_millis(500);

/// One palette entry. The names are already safe to draw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginCommand {
    pub plugin: String,
    pub plugin_name: String,
    pub command: String,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// Removed, disabled, changed or no longer approved since it was listed.
    Unavailable,
    TimedOut,
    Crashed,
    /// It could not be started or reached, or it answered with an error.
    Error(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Update {
    Commands(Vec<PluginCommand>),
    Failed { name: String, failure: Failure },
}

enum Request {
    Refresh,
    Run { plugin: String, command: String },
    Shutdown,
}

/// The UI side of the worker. Dropping it kills the plugin processes.
pub struct PluginHost {
    requests: Sender<Request>,
    done: Receiver<()>,
}

impl PluginHost {
    pub fn start(config_dir: PathBuf, orbit: Version) -> (Self, UnboundedReceiver<Update>) {
        let (requests, incoming) = std::sync::mpsc::channel();
        let (updates, results) = unbounded();
        let (finished, done) = std::sync::mpsc::channel();
        // If the thread cannot start, the channels close and no plugin command is listed.
        let _ = std::thread::Builder::new()
            .name("orbit-plugins".into())
            .spawn(move || {
                let mut worker = Worker::new(config_dir, orbit);
                loop {
                    let request = if worker.is_idle() {
                        incoming.recv().map_err(|_| RecvTimeoutError::Disconnected)
                    } else {
                        incoming.recv_timeout(TICK)
                    };
                    match request {
                        Ok(Request::Refresh) => worker.refresh(),
                        Ok(Request::Run { plugin, command }) => worker.run(&plugin, &command),
                        Ok(Request::Shutdown) | Err(RecvTimeoutError::Disconnected) => break,
                        Err(RecvTimeoutError::Timeout) => {}
                    }
                    worker.tick(Instant::now());
                    for update in worker.updates.drain(..) {
                        let _ = updates.unbounded_send(update);
                    }
                }
                drop(worker);
                let _ = finished.send(());
            });
        (Self { requests, done }, results)
    }

    /// Reads the installed plugins again; the list arrives as [`Update::Commands`].
    pub fn refresh(&self) {
        let _ = self.requests.send(Request::Refresh);
    }

    pub fn run(&self, plugin: String, command: String) {
        let _ = self.requests.send(Request::Run { plugin, command });
    }
}

impl Drop for PluginHost {
    fn drop(&mut self) {
        let _ = self.requests.send(Request::Shutdown);
        let _ = self.done.recv_timeout(SHUTDOWN_WAIT);
    }
}

struct Pending {
    id: i64,
    plugin: String,
    name: String,
    deadline: Instant,
}

struct Worker {
    config_dir: PathBuf,
    orbit: Version,
    supervisor: Supervisor,
    /// Content hash of each process that was started and has not ended.
    running: HashMap<String, String>,
    stopping: HashSet<String>,
    /// Commands waiting for the previous process of their plugin to end.
    queued: Vec<(String, String)>,
    pending: Vec<Pending>,
    next_id: i64,
    answer_timeout: Duration,
    updates: Vec<Update>,
}

/// The approved plugins that have a process, one version per id (the highest).
fn approved(plugins: Vec<Plugin>, grants: &GrantStore) -> BTreeMap<String, Plugin> {
    let mut found: BTreeMap<String, Plugin> = BTreeMap::new();
    for plugin in plugins {
        if plugin.manifest.process.is_none() || grants.status(&plugin) != GrantStatus::Approved {
            continue;
        }
        let newer = found.get(&plugin.manifest.id).is_none_or(|other| {
            Version::parse(&plugin.manifest.version).ok()
                > Version::parse(&other.manifest.version).ok()
        });
        if newer {
            found.insert(plugin.manifest.id.clone(), plugin);
        }
    }
    found
}

impl Worker {
    fn new(config_dir: PathBuf, orbit: Version) -> Self {
        Self {
            // Safe Mode never creates a worker.
            supervisor: Supervisor::new(orbit.clone(), None),
            config_dir,
            orbit,
            running: HashMap::new(),
            stopping: HashSet::new(),
            queued: Vec::new(),
            pending: Vec::new(),
            next_id: 0,
            answer_timeout: ANSWER_TIMEOUT,
            updates: Vec::new(),
        }
    }

    fn is_idle(&self) -> bool {
        self.running.is_empty()
    }

    /// The approved plugins as they are on disk now. Damaged approvals approve nothing.
    fn load(&self) -> (BTreeMap<String, Plugin>, GrantStore) {
        let grants = store::load_grants(&self.config_dir).unwrap_or_default();
        let report = scan(&self.config_dir, &self.orbit, None);
        (approved(report.plugins, &grants), grants)
    }

    fn refresh(&mut self) {
        let (plugins, _) = self.load();
        let revoked: Vec<String> = self
            .running
            .iter()
            .filter(|(id, sha)| plugins.get(*id).is_none_or(|p| p.sha256 != **sha))
            .map(|(id, _)| id.clone())
            .collect();
        for id in revoked {
            self.stop(&id);
        }
        self.list(&plugins);
    }

    fn list(&mut self, plugins: &BTreeMap<String, Plugin>) {
        let commands = plugins
            .values()
            .filter(|p| !self.supervisor.is_disabled(&p.manifest.id))
            .flat_map(|p| {
                p.manifest
                    .contributes
                    .commands
                    .iter()
                    .map(|c| PluginCommand {
                        plugin: p.manifest.id.clone(),
                        plugin_name: clean(&p.manifest.name),
                        command: c.id.clone(),
                        title: clean(&c.title),
                    })
            })
            .collect();
        self.updates.push(Update::Commands(commands));
    }

    fn stop(&mut self, id: &str) {
        if self.stopping.insert(id.to_string()) {
            self.supervisor.stop(id);
        }
    }

    fn fail(&mut self, name: String, failure: Failure) {
        self.updates.push(Update::Failed { name, failure });
    }

    /// Checks the plugin again, starts it if needed and delivers the command.
    fn run(&mut self, id: &str, command: &str) {
        let (plugins, grants) = self.load();
        let plugin = plugins.get(id).filter(|p| {
            p.manifest
                .contributes
                .commands
                .iter()
                .any(|c| c.id == command)
        });
        let Some(plugin) = plugin else {
            if self.running.contains_key(id) {
                self.stop(id);
            }
            self.fail(id.to_string(), Failure::Unavailable);
            self.list(&plugins);
            return;
        };
        let name = clean(&plugin.manifest.name);
        // A process of older files is replaced before it gets anything.
        if self
            .running
            .get(id)
            .is_some_and(|sha| *sha != plugin.sha256)
        {
            self.stop(id);
        }
        if self.stopping.contains(id) {
            self.queued.push((id.to_string(), command.to_string()));
            return;
        }
        match self.supervisor.start(plugin, &grants) {
            Ok(()) => {
                self.running.insert(id.to_string(), plugin.sha256.clone());
            }
            Err(StartError::AlreadyRunning) => {}
            Err(StartError::NeedsApproval(_) | StartError::Invalid(_)) => {
                self.fail(name, Failure::Unavailable);
                return;
            }
            Err(error) => {
                self.fail(name, Failure::Error(clean(&error.to_string())));
                return;
            }
        }
        self.next_id += 1;
        let request = Message::Request {
            id: Id::Number(self.next_id),
            method: "command.run".into(),
            params: Some(json!({ "command": command })),
        };
        match self.supervisor.send(id, &request) {
            Ok(()) => self.pending.push(Pending {
                id: self.next_id,
                plugin: id.to_string(),
                name,
                deadline: Instant::now() + self.answer_timeout,
            }),
            Err(error) => self.fail(name, Failure::Error(error.to_string())),
        }
    }

    /// Reads answers and ends of processes, and stops the plugins that took too long.
    fn tick(&mut self, now: Instant) {
        let mut retry = Vec::new();
        for event in self.supervisor.poll() {
            let id = event.plugin;
            match event.kind {
                EventKind::Message(Message::Response { id: answer, result }) => {
                    let found = self
                        .pending
                        .iter()
                        .position(|p| p.plugin == id && Id::Number(p.id) == answer);
                    if let Some(at) = found {
                        let pending = self.pending.remove(at);
                        if let Err(error) = result {
                            let text = clean(&error.message).chars().take(200).collect();
                            self.fail(pending.name, Failure::Error(text));
                        }
                    }
                }
                // Plugins cannot ask Orbit for anything yet.
                EventKind::Message(Message::Request { id: asked, .. }) => {
                    let refusal = Message::Response {
                        id: asked,
                        result: Err(RpcError {
                            code: -32601,
                            message: "method not found".into(),
                            data: None,
                        }),
                    };
                    let _ = self.supervisor.send(&id, &refusal);
                }
                EventKind::Message(Message::Notification { .. }) => {}
                EventKind::Stopped => {
                    self.running.remove(&id);
                    self.stopping.remove(&id);
                    let (ready, waiting) = std::mem::take(&mut self.queued)
                        .into_iter()
                        .partition(|(plugin, _)| *plugin == id);
                    self.queued = waiting;
                    retry.extend::<Vec<_>>(ready);
                }
                EventKind::Crashed { disabled, .. } => {
                    self.running.remove(&id);
                    self.stopping.remove(&id);
                    self.queued.retain(|(plugin, _)| *plugin != id);
                    let (failed, pending): (Vec<_>, Vec<_>) = std::mem::take(&mut self.pending)
                        .into_iter()
                        .partition(|p| p.plugin == id);
                    self.pending = pending;
                    if let Some(first) = failed.into_iter().next() {
                        self.fail(first.name, Failure::Crashed);
                    }
                    if disabled {
                        let (plugins, _) = self.load();
                        self.list(&plugins);
                    }
                }
            }
        }
        while let Some(at) = self.pending.iter().position(|p| now >= p.deadline) {
            let late = self.pending.remove(at);
            self.pending.retain(|p| p.plugin != late.plugin);
            self.stop(&late.plugin);
            self.fail(late.name, Failure::TimedOut);
        }
        for (id, command) in retry {
            self.run(&id, &command);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use serde_json::Value;
    use tempfile::TempDir;

    use super::*;

    const ID: &str = "dev.example.a";
    const ORBIT: Version = Version::new(0, 116, 0);
    /// Writes each command to `ran.txt` next to the plugins folder, then answers.
    const RECORD: &str = "
import json, os, sys
for line in sys.stdin:
    m = json.loads(line)
    with open(os.path.join(os.path.dirname(__file__), '..', '..', '..', 'ran.txt'), 'a') as f:
        f.write(m['params']['command'] + '\\n')
    print(json.dumps({'jsonrpc': '2.0', 'id': m['id'], 'result': None}), flush=True)
";

    fn plugin_dir(config: &Path) -> PathBuf {
        config.join("plugins").join(ID).join("1.0.0")
    }

    /// An installed and approved Python plugin with one command, `a.go`.
    fn install(code: &str) -> (TempDir, Worker) {
        let source = tempfile::tempdir().unwrap();
        let manifest: Value = json!({
            "schemaVersion": 1, "id": ID, "name": "A", "version": "1.0.0",
            "engines": { "orbit": "*", "pluginApi": "1" },
            "process": { "runtime": "python", "entry": "main.py" },
            "capabilities": ["process:unsandboxed", "commands"],
            "contributes": { "commands": [{ "id": "a.go", "title": "Go" }] },
        });
        fs::write(source.path().join("plugin.json"), manifest.to_string()).unwrap();
        fs::write(source.path().join("main.py"), code).unwrap();
        let config = tempfile::tempdir().unwrap();
        let inspected = orbit_plugins::inspect(source.path(), &ORBIT).unwrap();
        store::install(config.path(), source.path(), &inspected, &ORBIT).unwrap();
        let worker = Worker::new(config.path().to_path_buf(), ORBIT);
        (config, worker)
    }

    fn listed(worker: &mut Worker) -> Vec<PluginCommand> {
        worker.updates.clear();
        worker.refresh();
        match worker.updates.pop() {
            Some(Update::Commands(commands)) => commands,
            other => panic!("{other:?}"),
        }
    }

    /// Ticks until `done`, failing after a generous limit.
    fn wait(worker: &mut Worker, done: impl Fn(&Worker) -> bool) {
        let limit = Instant::now() + Duration::from_secs(20);
        while !done(worker) {
            assert!(Instant::now() < limit, "{:?}", worker.updates);
            std::thread::sleep(Duration::from_millis(5));
            worker.tick(Instant::now());
        }
    }

    fn failure(worker: &Worker) -> Option<Failure> {
        worker.updates.iter().find_map(|u| match u {
            Update::Failed { failure, .. } => Some(failure.clone()),
            Update::Commands(_) => None,
        })
    }

    #[test]
    fn an_approved_command_is_listed_and_delivered() {
        let (config, mut worker) = install(RECORD);
        let commands = listed(&mut worker);
        assert_eq!(commands.len(), 1);
        assert_eq!(commands[0].plugin_name, "A");
        assert_eq!(commands[0].title, "Go");
        worker.run(ID, "a.go");
        wait(&mut worker, |w| w.pending.is_empty());
        worker.run(ID, "a.go");
        wait(&mut worker, |w| w.pending.is_empty());
        assert_eq!(failure(&worker), None);
        let ran = fs::read_to_string(config.path().join("ran.txt")).unwrap();
        assert_eq!(ran, "a.go\na.go\n");
    }

    #[test]
    fn disabled_and_changed_plugins_are_neither_listed_nor_run() {
        for change in [true, false] {
            let (config, mut worker) = install(RECORD);
            if change {
                fs::write(plugin_dir(config.path()).join("main.py"), "print()").unwrap();
            } else {
                store::disable(config.path(), ID).unwrap();
            }
            worker.run(ID, "a.go");
            assert_eq!(failure(&worker), Some(Failure::Unavailable));
            assert!(worker.is_idle());
            assert!(listed(&mut worker).is_empty());
            assert!(!config.path().join("ran.txt").exists());
        }
    }

    #[test]
    fn disabling_stops_a_running_plugin() {
        let (config, mut worker) = install(RECORD);
        worker.run(ID, "a.go");
        wait(&mut worker, |w| w.pending.is_empty());
        store::disable(config.path(), ID).unwrap();
        assert!(listed(&mut worker).is_empty());
        wait(&mut worker, Worker::is_idle);
    }

    #[test]
    fn a_hanging_plugin_times_out() {
        let (_config, mut worker) = install("import time\nwhile True: time.sleep(60)");
        worker.answer_timeout = Duration::from_millis(50);
        worker.run(ID, "a.go");
        wait(&mut worker, |w| failure(w).is_some());
        assert_eq!(failure(&worker), Some(Failure::TimedOut));
        wait(&mut worker, Worker::is_idle);
    }

    #[test]
    fn a_crashing_plugin_is_reported_and_then_hidden() {
        let (_config, mut worker) = install("import sys\nsys.stdin.readline()\nsys.exit(3)");
        for _ in 0..orbit_plugins::supervisor::MAX_CRASHES {
            worker.updates.clear();
            worker.run(ID, "a.go");
            wait(&mut worker, Worker::is_idle);
            assert_eq!(failure(&worker), Some(Failure::Crashed));
        }
        assert!(listed(&mut worker).is_empty());
    }
}
