use std::fs;

use semver::Version;
use serde_json::{json, Value};
use tempfile::TempDir;

use super::*;
use crate::grants::GrantStore;
use crate::safe_mode::SafeModeReason;
use crate::scan::scan;

const ORBIT: Version = Version::new(0, 117, 0);

/// Logs each request next to the plugin folders, then answers with `body`.
fn script(body: &str) -> String {
    format!(
        "
import json, sys
for line in sys.stdin:
    m = json.loads(line)
    text = m['params']['text']
    {body}
    print(json.dumps({{'jsonrpc': '2.0', 'id': m['id'], 'result': result}}), flush=True)
"
    )
}

fn answer(result: Value) -> String {
    script(&format!("result = json.loads({:?})", result.to_string()))
}

const HANG: &str = "import time\nwhile True: time.sleep(60)";

/// Only ends a test that is stuck. The first Python of a busy Windows machine
/// can take more than 10 s to start, and no result depends on how long it took.
const STUCK: Duration = Duration::from_secs(120);

fn ms(ms: u64) -> Duration {
    Duration::from_millis(ms)
}

struct Fixture {
    config: TempDir,
    plugins: Vec<Plugin>,
    supervisor: Supervisor,
    /// The clock every run is given. It moves only when a test moves it, so a
    /// budget runs out exactly where the test says and never by itself.
    now: Instant,
}

/// Installs and approves one Python plugin per `(code, timeout_ms)`, in order.
fn fixture(point: &str, capabilities: &[&str], code: &[(String, u64)]) -> Fixture {
    let config = tempfile::tempdir().unwrap();
    for (index, (code, timeout)) in code.iter().enumerate() {
        let id = format!("dev.example.p{index}");
        let dir = config.path().join("plugins").join(&id).join("1.0.0");
        fs::create_dir_all(&dir).unwrap();
        let mut all = vec!["process:unsandboxed"];
        all.extend(capabilities);
        let manifest = json!({
            "schemaVersion": 1, "id": id, "name": "P", "version": "1.0.0",
            "engines": { "orbit": "*", "pluginApi": "1" },
            "process": { "runtime": "python", "entry": "main.py" },
            "capabilities": all,
            "hooks": [{ "point": point, "timeoutMs": timeout }],
        });
        fs::write(dir.join("plugin.json"), manifest.to_string()).unwrap();
        fs::write(dir.join("main.py"), code).unwrap();
    }
    let report = scan(config.path(), &ORBIT, None);
    assert_eq!(report.rejected, []);
    let mut plugins = report.plugins;
    plugins.sort_by(|a, b| a.manifest.id.cmp(&b.manifest.id));
    let fixture = Fixture {
        config,
        plugins,
        supervisor: Supervisor::new(ORBIT, None),
        now: Instant::now(),
    };
    fixture.approve(0..code.len());
    fixture
}

impl Fixture {
    fn approve(&self, which: std::ops::Range<usize>) {
        let mut grants = GrantStore::default();
        for plugin in &self.plugins[which] {
            grants.approve(plugin);
        }
        self.save(&grants);
    }

    fn save(&self, grants: &GrantStore) {
        let path = self.config.path().join(store::GRANTS_FILE);
        fs::write(path, serde_json::to_vec(grants).unwrap()).unwrap();
    }

    fn start(&self, point: HookPoint, input: HookInput) -> HookRun {
        HookRun::new(point, input, &self.plugins)
    }

    fn advance(&mut self, run: &mut HookRun) -> Option<HookOutcome> {
        run.advance(&mut self.supervisor, self.config.path(), self.now)
    }

    fn handle(&self, run: &mut HookRun, event: &Event) -> bool {
        run.handle(&self.supervisor, self.config.path(), event, self.now)
    }

    /// Waits for the plugins to end the run. Its clock stands still.
    fn finish(&mut self, mut run: HookRun) -> HookOutcome {
        let started = Instant::now();
        loop {
            for event in self.supervisor.poll() {
                self.handle(&mut run, &event);
            }
            if let Some(outcome) = self.advance(&mut run) {
                return outcome;
            }
            assert!(started.elapsed() < STUCK, "the run never ended");
            std::thread::sleep(ms(5));
        }
    }

    fn run(&mut self, point: HookPoint, input: HookInput) -> HookOutcome {
        let run = self.start(point, input);
        self.finish(run)
    }

    /// The next `count` events, in the order of the plugins.
    fn events(&mut self, count: usize) -> Vec<Event> {
        let started = Instant::now();
        let mut events = Vec::new();
        while events.len() < count {
            assert!(started.elapsed() < STUCK, "the plugins never answered");
            events.extend(self.supervisor.poll());
            std::thread::sleep(ms(5));
        }
        events.sort_by(|a, b| a.plugin.cmp(&b.plugin));
        events
    }
}

fn text(text: &str) -> HookInput {
    HookInput {
        text: text.into(),
        ..HookInput::default()
    }
}

fn failures(outcome: &HookOutcome) -> Vec<Failure> {
    outcome.failures.iter().map(|f| f.failure.clone()).collect()
}

const PRE: &[&str] = &["ai:pre_prompt"];
const GUARD: &[&str] = &["ai:tool_guard"];

fn append(suffix: &str) -> String {
    script(&format!(
        "result = {{'type': 'replace_prompt', 'text': text + '{suffix}'}}"
    ))
}

#[test]
fn each_point_accepts_only_its_variants() {
    use HookPoint::*;
    let all = [
        PromptTransform,
        PromptContext,
        ResponseObserve,
        ToolGuard,
        FlowNodeBefore,
        FlowNodeAfter,
    ];
    let valid = |result: HookResult| {
        all.iter()
            .copied()
            .filter(|p| result.is_valid_at(*p))
            .collect::<Vec<_>>()
    };
    let s = String::new;
    assert_eq!(valid(HookResult::Continue), all);
    assert_eq!(
        valid(HookResult::ReplacePrompt { text: s() }),
        [PromptTransform, FlowNodeBefore, FlowNodeAfter]
    );
    assert_eq!(
        valid(HookResult::AddContext { text: s() }),
        [PromptTransform, PromptContext, FlowNodeBefore]
    );
    assert_eq!(valid(HookResult::AskUser { reason: s() }), [ToolGuard]);
    assert_eq!(
        valid(HookResult::Actions { items: vec![] }),
        [ResponseObserve]
    );
    assert!(!HookResult::Block { reason: s() }.is_valid_at(ResponseObserve));
    assert!(serde_json::from_value::<HookResult>(json!({ "type": "allow" })).is_err());
}

#[test]
fn no_plugins_means_no_work() {
    let mut supervisor = Supervisor::new(ORBIT, None);
    let mut run = HookRun::new(HookPoint::PromptTransform, text("hi"), &[]);
    let outcome = run.advance(&mut supervisor, Path::new("/nonexistent"), Instant::now());
    assert_eq!(outcome.unwrap().text, "hi");
}

#[test]
fn transforms_run_in_the_given_order_and_skip_failures() {
    let code = [
        (append("-a"), 10_000),
        (answer(json!({ "type": "allow" })), 10_000),
        ("raise SystemExit(1)".to_string(), 10_000),
        (append("-b"), 10_000),
    ];
    let mut f = fixture("prompt.transform", PRE, &code);
    let outcome = f.run(HookPoint::PromptTransform, text("x"));
    assert_eq!(outcome.text, "x-a-b");
    assert_eq!(failures(&outcome), [Failure::Invalid, Failure::Unavailable]);
    assert_eq!((outcome.block, outcome.ask), (None, None));
    f.plugins.reverse();
    assert_eq!(f.run(HookPoint::PromptTransform, text("x")).text, "x-b-a");
}

#[test]
fn a_block_ends_the_chain() {
    let code = [
        (answer(json!({ "type": "block", "reason": "no" })), 10_000),
        (append("-b"), 10_000),
    ];
    let mut f = fixture("prompt.transform", PRE, &code);
    let outcome = f.run(HookPoint::PromptTransform, text("x"));
    assert_eq!(outcome.block.unwrap().reason, "no");
    assert_eq!(outcome.text, "x");
}

#[test]
fn a_slow_transform_is_skipped() {
    let code = [(HANG.to_string(), 100), (append("-b"), 10_000)];
    let mut f = fixture("prompt.transform", PRE, &code);
    let mut run = f.start(HookPoint::PromptTransform, text("x"));
    assert_eq!(f.advance(&mut run), None);
    f.now += ms(99);
    assert_eq!(f.advance(&mut run), None);
    assert!(!f.supervisor.is_running("dev.example.p1"));
    f.now += ms(1);
    // The second one has to fit in the total, raised to 10 s by its manifest.
    let outcome = f.finish(run);
    assert_eq!(outcome.text, "x-b");
    assert_eq!(failures(&outcome), [Failure::Timeout]);
}

#[test]
fn the_total_budget_ends_the_run() {
    let code = [(HANG.to_string(), 2_000), (append("-b"), 2_000)];
    let mut f = fixture("prompt.transform", PRE, &code);
    let mut run = f.start(HookPoint::PromptTransform, text("x"));
    assert_eq!(f.advance(&mut run), None);
    f.now += ms(1_999);
    assert_eq!(f.advance(&mut run), None);
    f.now += ms(1);
    let outcome = f.advance(&mut run).unwrap();
    assert_eq!(outcome.text, "x");
    assert_eq!(failures(&outcome), [Failure::Timeout, Failure::Timeout]);
    assert!(!f.supervisor.is_running("dev.example.p1"));
}

#[test]
fn the_caller_limit_beats_the_manifest() {
    let mut f = fixture("prompt.context", PRE, &[(HANG.to_string(), 10_000)]);
    let mut run = f
        .start(HookPoint::PromptContext, text("x"))
        .until(f.now + ms(300));
    assert_eq!(f.advance(&mut run), None);
    f.now += ms(299);
    assert_eq!(f.advance(&mut run), None);
    f.now += ms(1);
    let outcome = f.advance(&mut run).unwrap();
    assert_eq!(failures(&outcome), [Failure::Timeout]);
}

#[test]
fn a_failing_guard_asks_and_a_block_wins() {
    let mut f = fixture("tool.guard", GUARD, &[(HANG.to_string(), 100)]);
    let mut run = f.start(HookPoint::ToolGuard, text("{}"));
    assert_eq!(f.advance(&mut run), None);
    f.now += ms(100);
    let outcome = f.advance(&mut run).unwrap();
    assert_eq!(outcome.ask.as_ref().unwrap().plugin, "dev.example.p0");
    assert_eq!(failures(&outcome), [Failure::Timeout]);

    let code = [
        (HANG.to_string(), 5_000),
        (answer(json!({ "type": "block", "reason": "rm" })), 10_000),
    ];
    let mut f = fixture("tool.guard", GUARD, &code);
    // Guards run at once, so the hanging one does not delay the block: its time
    // never runs out here.
    let outcome = f.run(HookPoint::ToolGuard, text("{}"));
    assert_eq!(failures(&outcome), []);
    assert_eq!(outcome.block.unwrap().reason, "rm");
}

#[test]
fn unapproved_changed_revoked_and_safe_mode_plugins_get_nothing() {
    let code = [(append("-a"), 10_000)];
    let mut f = fixture("prompt.transform", PRE, &code);
    let run = |f: &mut Fixture| {
        let outcome = f.run(HookPoint::PromptTransform, text("x"));
        assert_eq!(outcome.failures, []);
        outcome.text
    };
    f.save(&GrantStore::default());
    assert_eq!(run(&mut f), "x");
    assert!(!f.supervisor.is_running("dev.example.p0"));

    f.approve(0..1);
    f.supervisor = Supervisor::new(ORBIT, Some(SafeModeReason::Flag));
    assert_eq!(run(&mut f), "x");

    f.supervisor = Supervisor::new(ORBIT, None);
    assert_eq!(run(&mut f), "x-a");
    // A rescan found other content while the old process still runs.
    let hash = std::mem::replace(&mut f.plugins[0].sha256, "other".into());
    assert_eq!(run(&mut f), "x");
    f.plugins[0].sha256 = hash;
    f.save(&GrantStore::default());
    assert_eq!(run(&mut f), "x");

    // Changed on disk before the start.
    f.approve(0..1);
    f.supervisor = Supervisor::new(ORBIT, None);
    fs::write(f.plugins[0].dir.join("main.py"), "print()").unwrap();
    assert_eq!(run(&mut f), "x");
}

#[test]
fn actions_need_a_capability_and_stop_at_depth_one() {
    let actions = answer(json!({
        "type": "actions", "items": [{ "type": "queue_prompt", "text": "more" }]
    }));
    let code = [(actions, 10_000)];
    let mut f = fixture("response.observe", &["ai:post_response"], &code);
    let outcome = f.run(HookPoint::ResponseObserve, text("done"));
    assert_eq!(outcome.prompts, []);
    assert_eq!(failures(&outcome), [Failure::Invalid]);

    let both = ["ai:post_response", "agents:prompt"];
    let mut f = fixture("response.observe", &both, &code);
    let outcome = f.run(HookPoint::ResponseObserve, text("done"));
    let origin = outcome.prompts[0].origin.clone();
    assert_eq!(origin.depth, 1);
    let mut input = text("done");
    input.origin = Some(origin);
    let outcome = f.run(HookPoint::ResponseObserve, input);
    assert_eq!((outcome.prompts, outcome.failures), (vec![], vec![]));

    // Safe Mode runs no observers.
    f.supervisor = Supervisor::new(ORBIT, Some(SafeModeReason::Flag));
    let outcome = f.run(HookPoint::ResponseObserve, text("done"));
    assert_eq!((outcome.prompts, outcome.failures), (vec![], vec![]));
}

#[test]
fn oversized_results_are_refused() {
    let code = [(
        script("result = {'type': 'replace_prompt', 'text': 'a' * (256 * 1024 + 1)}"),
        10_000,
    )];
    let mut f = fixture("prompt.transform", PRE, &code);
    let outcome = f.run(HookPoint::PromptTransform, text("x"));
    assert_eq!(outcome.text, "x");
    assert_eq!(failures(&outcome), [Failure::Invalid]);
}

#[test]
fn total_added_context_is_capped() {
    let half_plus = script("result = {'type': 'add_context', 'text': 'c' * (128 * 1024 + 1)}");
    let code = [(half_plus.clone(), 10_000), (half_plus, 10_000)];
    let mut f = fixture("prompt.context", PRE, &code);
    let outcome = f.run(HookPoint::PromptContext, text("x"));
    assert_eq!(outcome.context.len(), 1);
    assert_eq!(outcome.context[0].0, "dev.example.p0");
    assert_eq!(failures(&outcome), [Failure::Invalid]);
}

#[test]
fn late_reply_is_ignored() {
    let late = script("result = {'type': 'replace_prompt', 'text': 'late'}");
    let code = [(late, 50), (append("-ok"), 10_000)];
    let mut f = fixture("prompt.transform", PRE, &code);
    let mut run = f.start(HookPoint::PromptTransform, text("x"));
    assert_eq!(f.advance(&mut run), None);
    // Its time is over before its answer is read, and the next one is asked.
    f.now += ms(50);
    assert_eq!(f.advance(&mut run), None);
    let events = f.events(2);
    assert!(!f.handle(&mut run, &events[0]));
    assert!(f.handle(&mut run, &events[1]));
    let outcome = f.advance(&mut run).unwrap();
    assert_eq!(outcome.text, "x-ok");
    assert_eq!(failures(&outcome), [Failure::Timeout]);
}

#[test]
fn disabled_tool_guard_still_asks() {
    let crash = "raise SystemExit(1)".to_string();
    let mut f = fixture("tool.guard", GUARD, &[(crash, 10_000)]);
    // Exhaust MAX_CRASHES so the supervisor disables the plugin.
    for _ in 0..crate::supervisor::MAX_CRASHES {
        let outcome = f.run(HookPoint::ToolGuard, text("{}"));
        assert!(outcome.ask.is_some());
        assert_eq!(failures(&outcome), [Failure::Unavailable]);
    }
    // Now disabled: a subsequent guard run must still fall back to asking.
    let outcome = f.run(HookPoint::ToolGuard, text("{}"));
    assert_eq!(outcome.ask.as_ref().unwrap().plugin, "dev.example.p0");
    assert_eq!(failures(&outcome), [Failure::Unavailable]);
}

#[test]
fn revoked_plugin_answer_in_flight_is_dropped() {
    let bad = script("result = {'type': 'replace_prompt', 'text': 'bad'}");
    let mut f = fixture("prompt.transform", PRE, &[(bad, 10_000)]);
    let mut run = f.start(HookPoint::PromptTransform, text("x"));
    assert_eq!(f.advance(&mut run), None);
    // Revoke approval before the answer is read.
    f.save(&GrantStore::default());
    let outcome = f.finish(run);
    assert_eq!(outcome.text, "x");
    assert_eq!(outcome.failures, []);
}

#[test]
fn first_block_wins_when_multiple_guards_block_together() {
    let code = [
        (
            answer(json!({ "type": "block", "reason": "first" })),
            10_000,
        ),
        (
            answer(json!({ "type": "block", "reason": "second" })),
            10_000,
        ),
    ];
    let mut f = fixture("tool.guard", GUARD, &code);
    let mut run = f.start(HookPoint::ToolGuard, text("{}"));
    assert_eq!(f.advance(&mut run), None);
    // Feed both responses before calling advance again.
    for event in f.events(2) {
        f.handle(&mut run, &event);
    }
    let outcome = f.advance(&mut run).unwrap();
    assert_eq!(outcome.block.unwrap().reason, "first");
}

#[test]
fn a_guard_whose_process_is_being_stopped_asks_until_it_is_revoked() {
    let pass = answer(json!({ "type": "continue" }));
    let mut f = fixture("tool.guard", GUARD, &[(pass, 10_000)]);
    assert_eq!(f.run(HookPoint::ToolGuard, text("{}")).ask, None);
    f.supervisor.stop("dev.example.p0");
    let mut run = f.start(HookPoint::ToolGuard, text("{}"));
    let outcome = f.advance(&mut run).unwrap();
    assert!(outcome.ask.is_some());
    assert_eq!(failures(&outcome), [Failure::Unavailable]);

    f.save(&GrantStore::default());
    let outcome = f.run(HookPoint::ToolGuard, text("{}"));
    assert_eq!((outcome.ask, outcome.failures), (None, Vec::new()));
}
