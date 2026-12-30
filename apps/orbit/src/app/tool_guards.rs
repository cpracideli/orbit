//! The step where approved plugins see a tool before Claude Code runs it.
//!
//! It runs on the thread of the agent hook, never on the interface. A plugin can deny a tool or
//! make the user decide, and never allows one: a denied tool ends here, one to ask about skips the
//! autonomy level, and the others follow the usual rules.
//!
//! Claude Code reports a tool in `PreToolUse` and then in `PermissionRequest`, if it needs one. The
//! [`ToolLedger`] keeps the first answer for the second. A tab that opened before a guard was
//! approved only has the second, so its tools are checked there.

use std::collections::HashSet;

use orbit_api::hooks::{OnToolUse, ToolReply, ToolStage};
use orbit_core::agent_hooks::{ToolUse, TOOL_BUDGET};
use orbit_core::tool_ledger::{Checked, ToolLedger};
use orbit_plugins::hooks::Reason;

use super::prompt_hooks::printable;
use super::*;
use crate::plugin_host::{PluginHost, ToolGuards};

#[derive(Default)]
struct Shared {
    /// Tabs of Claude Code with hooks.
    claude: HashSet<SessionId>,
    ledger: ToolLedger,
    /// `None` in Safe Mode and without a plugins folder.
    guards: Option<ToolGuards>,
}

#[derive(Default)]
pub(super) struct ToolChecks(Arc<Mutex<Shared>>);

fn lock(shared: &Mutex<Shared>) -> std::sync::MutexGuard<'_, Shared> {
    shared.lock().unwrap_or_else(|e| e.into_inner())
}

fn because(reason: &Reason) -> String {
    let text = truncate_single_line(&printable(&reason.reason), 300);
    format!("{}: {text}", reason.plugin)
}

fn check(
    shared: &Mutex<Shared>,
    session: SessionId,
    tool: &ToolUse,
    stage: ToolStage,
    received: Instant,
) -> ToolReply {
    let guards = {
        let mut shared = lock(shared);
        if !shared.claude.contains(&session) {
            return ToolReply::Pass;
        }
        if stage == ToolStage::Permission {
            match shared.ledger.take(session, tool, Instant::now()) {
                Some(Checked::Pass) => return ToolReply::Pass,
                Some(Checked::Ask) => return ToolReply::Ask(String::new()),
                None => {}
            }
        }
        shared.guards.clone()
    };
    let Some(outcome) = guards.and_then(|g| g.run(tool, received + TOOL_BUDGET)) else {
        return ToolReply::Pass;
    };
    let reply = if let Some(block) = &outcome.block {
        ToolReply::Deny(because(block))
    } else if let Some(ask) = &outcome.ask {
        ToolReply::Ask(because(ask))
    } else if tool.cut {
        ToolReply::Ask("the plugins only got the beginning of this request".to_string())
    } else {
        ToolReply::Pass
    };
    if stage == ToolStage::Use {
        let checked = match reply {
            ToolReply::Deny(_) => return reply,
            ToolReply::Ask(_) => Checked::Ask,
            ToolReply::Pass => Checked::Pass,
        };
        let mut shared = lock(shared);
        // The tab may have closed meanwhile.
        if shared.claude.contains(&session) {
            shared.ledger.record(session, tool, checked, Instant::now());
        }
    }
    reply
}

impl ToolChecks {
    pub(super) fn on_tool_use(&self) -> OnToolUse {
        let shared = Arc::clone(&self.0);
        Arc::new(move |session, tool, stage, received| {
            check(&shared, session, tool, stage, received)
        })
    }

    pub(super) fn follow_claude(&self, session: SessionId) {
        lock(&self.0).claude.insert(session);
    }

    pub(super) fn use_plugins(&self, host: &PluginHost) {
        lock(&self.0).guards = Some(host.tool_guards());
    }

    /// Every tool passes again: there is no worker to ask.
    pub(super) fn drop_plugins(&self) {
        lock(&self.0).guards = None;
    }

    pub(super) fn forget(&self, session: SessionId) {
        let mut shared = lock(&self.0);
        shared.claude.remove(&session);
        shared.ledger.forget(session);
    }
}

/// Why plugins stay off, or `None`. `enabled` is `[plugins] enabled`.
pub(super) fn safe_mode_reason(enabled: bool) -> Option<orbit_plugins::SafeModeReason> {
    let args: Vec<_> = std::env::args_os().collect();
    let env = std::env::var_os(orbit_plugins::safe_mode::ENV_VAR);
    orbit_plugins::safe_mode(&args, env.as_deref(), enabled)
}

/// Whether the approvals on disk include a guard. Reads one small file and no plugin folder.
fn guard_approved(config_dir: &Path) -> bool {
    orbit_plugins::store::load_grants(config_dir)
        .is_ok_and(|grants| grants.any_with(orbit_plugins::Capability::AiToolGuard))
}

impl OrbitApp {
    /// Safe Mode: by flag, environment or configuration.
    pub(super) fn plugins_off(&self) -> bool {
        safe_mode_reason(self.config.plugins.enabled).is_some()
    }

    /// Whether a new tab of Claude Code should report every tool before it runs.
    pub(super) fn wants_tool_guard(&mut self, safe_mode: bool) -> bool {
        if safe_mode || !guard_approved(self.storage.config_dir()) {
            return false;
        }
        // The tab must not open before there is something to answer it.
        match &self.plugin_host {
            Some(host) if !host.has_tool_guards() => host.refresh(),
            Some(_) => {}
            None => self.start_plugin_host(),
        }
        self.plugin_host.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbit_core::agent_hooks::{parse, Decision, Signal};
    use orbit_core::autonomy::AutonomyLevel;
    use serde_json::{json, Value};
    use std::io::{Read, Write};

    /// Notes each command in `seen.txt`. Blocks "rm", asks about "ls" and gives no usable answer
    /// to "pwd".
    const GUARD: &str = r#"
import json, os, sys
seen = os.path.join(os.path.dirname(__file__), '..', '..', '..', 'seen.txt')
for line in sys.stdin:
    m = json.loads(line)
    command = json.loads(m['params']['text'])['command']
    with open(seen, 'a') as f:
        f.write(command + '\n')
    r = {'ls': {'type': 'ask_user', 'reason': 'sure?'}, 'pwd': {'type': 'allow'},
         'rm': {'type': 'block', 'reason': 'no\x1b rm'}}.get(command, {'type': 'continue'})
    print(json.dumps({'jsonrpc': '2.0', 'id': m['id'], 'result': r}), flush=True)
"#;

    fn install_guard(config: &Path) {
        let orbit = semver::Version::parse(env!("CARGO_PKG_VERSION")).unwrap();
        let source = tempfile::tempdir().unwrap();
        let manifest = json!({
            "schemaVersion": 1, "id": "dev.g", "name": "G", "version": "1.0.0",
            "engines": { "orbit": "*", "pluginApi": "1" },
            "process": { "runtime": "python", "entry": "main.py" },
            "capabilities": ["process:unsandboxed", "ai:tool_guard"],
            "hooks": [{ "point": "tool.guard", "timeoutMs": 10_000 }],
        });
        std::fs::write(source.path().join("plugin.json"), manifest.to_string()).unwrap();
        std::fs::write(source.path().join("main.py"), GUARD).unwrap();
        let inspected = orbit_plugins::inspect(source.path(), &orbit).unwrap();
        orbit_plugins::store::install(config, source.path(), &inspected, &orbit).unwrap();
    }

    fn app() -> (OrbitApp, SessionId, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let (app, _startup) = OrbitApp::with_storage(OrbitStorage::new(dir.path().to_path_buf()));
        (app, SessionId::new_v4(), dir)
    }

    fn body(event: &str, command: &str) -> Value {
        json!({"hook_event_name": event, "tool_name": "Bash", "tool_input": {"command": command}})
    }

    fn tool(command: &str) -> ToolUse {
        match parse(&body("PreToolUse", command)) {
            Some(Signal::ToolUse(tool)) => *tool,
            other => panic!("{other:?}"),
        }
    }

    fn report(app: &OrbitApp, sid: SessionId, command: &str, stage: ToolStage) -> ToolReply {
        (app.prompt_hooks.tools.on_tool_use())(sid, &tool(command), stage, Instant::now())
    }

    fn recorded(app: &OrbitApp) -> usize {
        lock(&app.prompt_hooks.tools.0).ledger.len()
    }

    #[test]
    fn the_safe_mode_switch_stops_the_worker_and_is_saved() {
        use crate::plugins_settings::Msg;
        let (mut app, _, dir) = app();
        std::fs::create_dir_all(dir.path().join("plugins")).unwrap();
        app.start_plugin_host();
        assert!(app.plugin_host.is_some());

        let _ = app.handle_plugins(Msg::SafeMode(true));
        assert!(app.plugins_off() && app.plugin_host.is_none());
        assert!(!app.storage.load_config().plugins.enabled);

        let _ = app.handle_plugins(Msg::SafeMode(false));
        assert!(!app.plugins_off() && app.plugin_host.is_some());
        assert!(app.storage.load_config().plugins.enabled);
    }

    #[test]
    fn tabs_report_their_tools_only_with_an_approved_guard_outside_safe_mode() {
        let (mut app, sid, dir) = app();
        assert!(!app.wants_tool_guard(false));
        assert!(
            app.plugin_host.is_none(),
            "nothing starts without approvals"
        );
        app.prompt_hooks.tools.follow_claude(sid);
        assert_eq!(report(&app, sid, "rm", ToolStage::Use), ToolReply::Pass);

        install_guard(dir.path());
        assert!(!app.wants_tool_guard(true));
        assert!(app.plugin_host.is_none());
        assert!(app.wants_tool_guard(false));
        // The tab that opens now is already guarded.
        assert!(matches!(
            report(&app, sid, "rm", ToolStage::Use),
            ToolReply::Deny(_)
        ));

        orbit_plugins::store::disable(dir.path(), "dev.g").unwrap();
        // Disabling takes effect immediately, even while the worker still holds the old state.
        assert!(!app.wants_tool_guard(false));
        app.plugin_host = None;
        assert!(!app.wants_tool_guard(false));
    }

    #[test]
    fn guard_installed_after_host_starts_is_not_bypassed_by_new_tabs() {
        let (mut app, sid, dir) = app();
        // An existing plugins folder starts the worker with zero guards and leaves it idle.
        std::fs::create_dir_all(dir.path().join("plugins")).unwrap();
        app.start_plugin_host();
        assert!(app.plugin_host.is_some());
        app.prompt_hooks.tools.follow_claude(sid);
        // Wait for the initial refresh to mark the guard state as known empty.
        assert_eq!(report(&app, sid, "rm", ToolStage::Use), ToolReply::Pass);

        // Installing a guard afterwards must refresh the existing host before the new tab runs.
        install_guard(dir.path());
        assert!(app.wants_tool_guard(false));
        assert!(matches!(
            report(&app, sid, "rm", ToolStage::Use),
            ToolReply::Deny(_)
        ));

        // A stale grant without a plugins folder does not start a host or register PreToolUse.
        app.plugin_host = None;
        std::fs::remove_dir_all(dir.path().join("plugins")).unwrap();
        assert!(!app.wants_tool_guard(false));
    }

    #[test]
    fn a_tool_is_checked_once_and_a_tab_without_the_first_report_in_the_second() {
        let (mut app, sid, dir) = app();
        install_guard(dir.path());
        assert!(app.wants_tool_guard(false));
        let seen = || std::fs::read_to_string(dir.path().join("seen.txt")).unwrap_or_default();
        // Another agent only notifies.
        assert_eq!(report(&app, sid, "rm", ToolStage::Use), ToolReply::Pass);
        assert_eq!(seen(), "");
        app.prompt_hooks.tools.follow_claude(sid);

        let ask = ToolReply::Ask("dev.g: sure?".into());
        assert_eq!(report(&app, sid, "ls", ToolStage::Use), ask);
        assert!(matches!(
            report(&app, sid, "ls", ToolStage::Permission),
            ToolReply::Ask(_)
        ));
        assert_eq!(report(&app, sid, "ok", ToolStage::Use), ToolReply::Pass);
        assert_eq!(
            report(&app, sid, "ok", ToolStage::Permission),
            ToolReply::Pass
        );
        assert_eq!(seen(), "ls\nok\n");
        assert_eq!(recorded(&app), 0);

        let deny = ToolReply::Deny("dev.g: no rm".into());
        assert_eq!(report(&app, sid, "rm", ToolStage::Use), deny);
        assert_eq!(recorded(&app), 0, "a denied tool asks for nothing");
        assert_eq!(report(&app, sid, "rm", ToolStage::Permission), deny);
        assert_eq!(report(&app, sid, "ls", ToolStage::Permission), ask);
        assert!(seen().ends_with("rm\nrm\nls\n"));

        let _ = report(&app, sid, "ls", ToolStage::Use);
        assert_eq!(recorded(&app), 1);
        app.forget_prompt_hooks(sid);
        assert_eq!(recorded(&app), 0);
        assert_eq!(report(&app, sid, "ls", ToolStage::Use), ToolReply::Pass);

        // The guards are there and the worker is not.
        app.prompt_hooks.tools.follow_claude(sid);
        app.plugin_host = None;
        assert!(matches!(
            report(&app, sid, "ok", ToolStage::Use),
            ToolReply::Ask(_)
        ));
    }

    #[test]
    fn a_request_the_guards_only_saw_in_part_asks() {
        let (mut app, sid, dir) = app();
        install_guard(dir.path());
        assert!(app.wants_tool_guard(false));
        app.prompt_hooks.tools.follow_claude(sid);
        let mut part = tool("ok");
        part.cut = true;
        let reply =
            (app.prompt_hooks.tools.on_tool_use())(sid, &part, ToolStage::Use, Instant::now());
        assert!(matches!(reply, ToolReply::Ask(_)));
    }

    /// Sends one hook as Claude Code does and returns the answer.
    fn post(port: u16, token: &str, sid: SessionId, body: &Value) -> Value {
        let body = body.to_string();
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        write!(
            stream,
            "POST /hook/{sid} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {token}\r\n\
             Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).unwrap();
        serde_json::from_str(answer.split_once("\r\n\r\n").unwrap().1).unwrap()
    }

    #[test]
    fn a_question_of_a_plugin_comes_before_the_autonomy_level() {
        for level in [AutonomyLevel::FullAuto, AutonomyLevel::SafeReadOnly] {
            let (mut app, sid, dir) = app();
            install_guard(dir.path());
            app.config.autonomy.level = level;
            assert!(app.wants_tool_guard(false));
            app.prompt_hooks.tools.follow_claude(sid);
            app.agent_trackers.insert(
                sid,
                orbit_core::AgentStateMachine::new(AgentKind::Claude, Utc::now()),
            );
            let (port, token) = app.hook_address().unwrap();

            // With and without the first report, for a question and for an unusable answer. "git
            // status" passes the guard.
            for (command, first, waits) in [
                ("ls", true, true),
                ("ls", false, true),
                ("pwd", true, true),
                ("pwd", false, true),
                ("git status", true, false),
                ("git status", false, false),
            ] {
                if first {
                    let reply = post(port, &token, sid, &body("PreToolUse", command));
                    let decision = &reply["hookSpecificOutput"]["permissionDecision"];
                    assert_eq!(*decision == "ask", waits, "{reply}");
                }
                let request = body("PermissionRequest", command);
                let agent = {
                    let token = token.clone();
                    std::thread::spawn(move || post(port, &token, sid, &request))
                };
                let limit = Instant::now() + StdDuration::from_secs(15);
                while !agent.is_finished() && app.first_ask(sid).is_none() {
                    assert!(Instant::now() < limit, "{command}");
                    let _ = app.drain_agent_hooks();
                    std::thread::sleep(StdDuration::from_millis(5));
                }
                let ask = app.first_ask(sid);
                assert_eq!(ask.is_some(), waits, "{level:?} {command} {first}");
                if let Some(id) = ask {
                    assert!(app.decide_ask(id, &Decision::Allow));
                }
                let reply = agent.join().unwrap();
                assert_eq!(reply["hookSpecificOutput"]["decision"]["behavior"], "allow");
                while app.first_ask(sid).is_some() {
                    assert!(Instant::now() < limit);
                    let _ = app.drain_agent_hooks();
                    std::thread::sleep(StdDuration::from_millis(5));
                }
            }

            // A block wins over every level, and nobody is asked.
            for event in ["PreToolUse", "PermissionRequest"] {
                let reply = post(port, &token, sid, &body(event, "rm"));
                let _ = app.drain_agent_hooks();
                assert!(reply.to_string().contains("deny"), "{reply}");
                assert!(app.first_ask(sid).is_none());
            }
        }
    }
}
