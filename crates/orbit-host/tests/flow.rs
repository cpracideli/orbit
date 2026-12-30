//! Flow runs against real git repositories. A shell script stands in for the agent CLI.
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use orbit_core::auto_tasks::{default_route, AutoTasksSettings};
use orbit_core::flow::{FlowRunStatus, FlowView};
use orbit_core::orchestrator_history::ConvergenceStatus;
use orbit_core::remote::{flow_errors, FlowNodeDetails, RemoteMessage};
use orbit_core::worktree_setup::WorktreeSetup;
use orbit_core::{
    AgentKind, NodeOutcome, PlanSubtask, SubtaskRun, SubtaskState, TaskTier, Verdict,
};
use orbit_core::{FlowBudget, SquadPolicy};
use orbit_host::flow_node::{node_details, node_diff};
use orbit_host::flow_process::OnLine;
use orbit_host::flow_runner::{
    FlowHookReason, FlowHookReply, FlowHooks, FlowRunner, Phase, RunnerConfig, SemanticSetup,
};
use orbit_host::flow_worktree::{prepare, NodeError, NodeRequest, NodeWorkspace};

/// Temporary folder with a repository in `repo`, removed at the end.
struct Lab {
    base: PathBuf,
    repo: PathBuf,
}

impl Lab {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::SeqCst);
        let base = std::env::temp_dir().join(format!("orbit-flow-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let repo = base.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        let lab = Self {
            base: base.canonicalize().unwrap(),
            repo: repo.canonicalize().unwrap(),
        };
        lab.git(&["init", "-q", "-b", "main"]);
        lab.git(&["config", "user.name", "t"]);
        lab.git(&["config", "user.email", "t@t"]);
        lab.write("shared.txt", "original\n");
        lab.write(".gitignore", ".env\n");
        lab.git(&["add", "."]);
        lab.git(&["commit", "-qm", "init"]);
        lab
    }

    fn write(&self, rel: &str, text: &str) {
        std::fs::write(self.repo.join(rel), text).unwrap();
    }

    fn git_in(&self, dir: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .args(args)
            .current_dir(dir)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    fn git(&self, args: &[&str]) -> String {
        self.git_in(&self.repo, args)
    }

    /// Runner in the middle of `plan`, where `script` plays every agent.
    fn start(&self, plan: &str, script: &str) -> FlowRunner {
        self.start_with(plan, script, |cfg| cfg)
    }

    fn start_with(
        &self,
        plan: &str,
        script: &str,
        setup: impl FnOnce(RunnerConfig) -> RunnerConfig,
    ) -> FlowRunner {
        let path = self.base.join("plan.json");
        std::fs::write(&path, plan).unwrap();
        let mut flow = FlowRunner::new(self.base.join("history"));
        let cfg = RunnerConfig {
            kind: AgentKind::Claude,
            provider_name: "Claude Code".into(),
            program: "unused".into(),
            base_args: Vec::new(),
            cwd: self.repo.clone(),
            fake_plan: Some(path),
            fake_cmd: Some(script.into()),
            manual: None,
            advisor: None,
            squad: None,
            auto: None,
            vault_context: None,
            vaults: Default::default(),
            session_env: Vec::new(),
            worktree_setup: WorktreeSetup::default(),
            skip_permissions: false,
            limits: Default::default(),
            semantic: None,
            flow_hooks: None,
            converge: false,
        };
        flow.start(setup(cfg), "task".into(), Vec::new());
        flow
    }

    fn run(&self, plan: &str, script: &str) -> FlowRunner {
        let mut flow = self.start(plan, script);
        finish(&mut flow);
        flow
    }

    fn worktree(&self, flow: &FlowRunner, id: &str) -> PathBuf {
        self.base
            .join(".orbit-worktrees")
            .join(flow.run_id())
            .join(id)
    }

    /// The person's own checkout must never change.
    fn assert_checkout_untouched(&self) {
        assert_eq!(self.git(&["status", "--porcelain"]), "");
        assert_eq!(self.git(&["rev-list", "--count", "main"]), "1");
        assert_eq!(self.git(&["rev-parse", "--abbrev-ref", "HEAD"]), "main");
    }
}

impl Drop for Lab {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

fn finish(flow: &mut FlowRunner) {
    let started = Instant::now();
    while flow.is_active() {
        assert!(started.elapsed() < Duration::from_secs(30), "timed out");
        std::thread::sleep(Duration::from_millis(10));
        flow.poll(Instant::now());
    }
    assert_eq!(flow.phase, Phase::Finished);
}

/// `(id, changes_code, depends_on)`
fn plan(nodes: &[(&str, bool, &[&str])]) -> String {
    let nodes: Vec<_> = nodes
        .iter()
        .map(|(id, code, deps)| {
            serde_json::json!({
                "id": id, "title": format!("Step {id}"), "prompt": format!("task-{id}"),
                "tier": "light", "changes_code": code, "depends_on": deps,
            })
        })
        .collect();
    serde_json::json!({ "subtasks": nodes }).to_string()
}

fn run_of<'a>(flow: &'a FlowRunner, id: &str) -> &'a SubtaskRun {
    flow.runs.iter().find(|r| r.id == id).unwrap()
}

fn outcome<'a>(flow: &'a FlowRunner, id: &str) -> &'a NodeOutcome {
    let run = run_of(flow, id);
    assert_eq!(run.state, SubtaskState::Done, "{id}: {}", run.output_tail);
    run.outcome.as_ref().unwrap()
}

fn commit<'a>(flow: &'a FlowRunner, id: &str) -> &'a str {
    outcome(flow, id).commit.as_deref().unwrap()
}

#[test]
fn single_dependency_starts_from_its_commit_and_receives_its_outcome() {
    let lab = Lab::new();
    let script = r#"
        case "$ORBIT_SUBTASK_ID" in
          1) echo "RAW-LOG-LINE"; echo; echo one > one.txt
             echo '<node_outcome>{"summary":"added one","tests":{"passed":true,"summary":"3 ok"}}</node_outcome>';;
          2) cat one.txt; printf '%s' "$ORBIT_SUBTASK_PROMPT" > "$(git rev-parse --absolute-git-dir)/prompt"
             echo two > two.txt;;
        esac"#;
    let flow = lab.run(&plan(&[("1", true, &[]), ("2", true, &["1"])]), script);

    let first = outcome(&flow, "1");
    assert_eq!(first.summary, "added one");
    assert_eq!(first.tests.as_ref().unwrap().summary, "3 ok");
    assert_eq!(first.files.len(), 1);
    assert_eq!(
        (first.files[0].path.as_str(), first.files[0].additions),
        ("one.txt", 1)
    );
    assert!(!run_of(&flow, "1").output_tail.contains("node_outcome"));

    // The second commit sits right on top of the first and only counts its own file.
    let (one, two) = (commit(&flow, "1"), commit(&flow, "2"));
    assert_eq!(lab.git(&["rev-parse", &format!("{two}^")]), one);
    assert_eq!(outcome(&flow, "2").files[0].path, "two.txt");
    assert_eq!(outcome(&flow, "2").files.len(), 1);
    assert_eq!(lab.git(&["log", "-1", "--format=%s", one]), "Step 1");

    let tree = lab.worktree(&flow, "2");
    let git_dir = lab.git_in(&tree, &["rev-parse", "--absolute-git-dir"]);
    let prompt = std::fs::read_to_string(Path::new(&git_dir).join("prompt")).unwrap();
    assert!(prompt.starts_with("task-2"));
    assert!(prompt.contains("<dependency_outcome node_id=\"1\">"));
    assert!(prompt.contains("added one") && prompt.contains(one));
    assert!(!prompt.contains("RAW-LOG-LINE"));
    lab.assert_checkout_untouched();

    // The outcome is saved with the run.
    let record = flow.to_record().unwrap();
    assert_eq!(
        record.subtasks[0].outcome.as_ref(),
        Some(outcome(&flow, "1"))
    );
    let mut reopened = FlowRunner::new(lab.base.join("other"));
    reopened.open_record(&record, Instant::now());
    assert_eq!(outcome(&reopened, "1").summary, "added one");
}

#[test]
fn the_semantic_context_reaches_the_prompt_of_a_step() {
    let lab = Lab::new();
    let body = "    // a long line about what happens in here\n".repeat(120);
    let code = format!("pub fn load_orders(path: &str) -> usize {{\n{body}    path.len()\n}}\n");
    lab.write("orders.rs", &code);
    lab.git(&["add", "."]);
    lab.git(&["commit", "-qm", "orders"]);
    let plan = serde_json::json!({ "subtasks": [{
        "id": "1", "title": "Step 1", "prompt": "Fix load_orders in @orders.rs",
        "tier": "light", "changes_code": false,
    }]})
    .to_string();
    let script = r#"printf '%s' "$ORBIT_SUBTASK_PROMPT" > ../prompt; echo ran"#;
    let prompt = || std::fs::read_to_string(lab.base.join("prompt")).unwrap();

    let mut off = lab.start(&plan, script);
    finish(&mut off);
    assert!(prompt().starts_with("Fix load_orders in @orders.rs\n\nEnd your answer"));

    let mut on = lab.start_with(&plan, script, |mut cfg| {
        cfg.semantic = Some(SemanticSetup {
            engine: Default::default(),
            diagnostics: true,
        });
        cfg
    });
    finish(&mut on);
    let text = prompt();
    assert!(text.starts_with("Fix load_orders in orders.rs\n\n<semantic_context>"));
    assert!(text.contains("1-123 pub fn load_orders(path: &str) -> usize"));
    assert!(
        text.contains("</semantic_context>\n\nEnd your answer"),
        "{text}"
    );
    let output = &run_of(&on, "1").output_tail;
    assert!(output.contains("Semantic context: orders.rs sent as signatures"));
    assert!(output.contains("ran"));
}

#[test]
fn clients_follow_a_run_from_planning_to_the_step_that_needs_them() {
    let lab = Lab::new();
    assert_eq!(FlowRunner::new(lab.base.join("other")).flow_summary(), None);
    let mut flow = lab.start(&plan(&[("a", false, &[])]), "sleep 0.3; echo done");
    let planning = flow.flow_summary().unwrap();
    assert_eq!(planning.status, FlowRunStatus::Planning);
    assert_eq!((planning.task.as_str(), planning.nodes.len()), ("task", 0));
    let started = Instant::now();
    while flow.phase == Phase::Planning {
        assert!(started.elapsed() < Duration::from_secs(30), "timed out");
        std::thread::sleep(Duration::from_millis(5));
        flow.poll(Instant::now());
    }
    let running = flow.flow_summary().unwrap();
    assert_eq!(running.status, FlowRunStatus::Running);
    assert_eq!(running.id, planning.id);
    assert_eq!(running.started_at_ms, planning.started_at_ms);
    // Time alone does not change it.
    std::thread::sleep(Duration::from_millis(5));
    assert_eq!(flow.flow_summary().unwrap(), running);

    finish(&mut flow);
    let done = flow.flow_summary().unwrap();
    assert_eq!(done.status, FlowRunStatus::Completed);
    assert!(done.finished_at_ms.is_some());
    assert_eq!((done.nodes_done, done.nodes_total), (1, 1));
    assert_eq!(done.nodes[0].summary, "done");
    // It is the run of the history, so a view has it once.
    let view = FlowView::build(Vec::new(), Some(done), &flow.history, vec![], vec![]);
    assert_eq!(view.runs.len(), 1);

    flow.phase = Phase::Error("the planner did not answer".into());
    let failed = flow.flow_summary().unwrap();
    assert_eq!(failed.status, FlowRunStatus::Failed);
    assert_eq!(failed.error.as_deref(), Some("the planner did not answer"));
}

#[test]
fn several_dependencies_are_merged() {
    let lab = Lab::new();
    let script = r#"case "$ORBIT_SUBTASK_ID" in 3) cat 1.txt 2.txt > both.txt;; *) echo "$ORBIT_SUBTASK_ID" > "$ORBIT_SUBTASK_ID.txt";; esac"#;
    let nodes = plan(&[("1", true, &[]), ("2", true, &[]), ("3", true, &["1", "2"])]);
    let flow = lab.run(&nodes, script);
    let third = commit(&flow, "3");
    for id in ["1", "2"] {
        lab.git(&["merge-base", "--is-ancestor", commit(&flow, id), third]);
    }
    assert_eq!(lab.git(&["show", &format!("{third}:both.txt")]), "1\n2");
    // What came from the dependencies is not counted again.
    let files: Vec<_> = outcome(&flow, "3").files.iter().map(|f| &f.path).collect();
    assert_eq!(files, ["both.txt"]);
    lab.assert_checkout_untouched();
}

#[test]
fn merge_conflict_needs_attention_and_continues_once_solved() {
    let lab = Lab::new();
    let script = r#"case "$ORBIT_SUBTASK_ID" in 1|2) echo "$ORBIT_SUBTASK_ID" > shared.txt;; *) echo ran > "$ORBIT_SUBTASK_ID.txt";; esac"#;
    let nodes = plan(&[
        ("1", true, &[]),
        ("2", true, &[]),
        ("3", true, &["1", "2"]),
        ("4", true, &["3"]),
    ]);
    let mut flow = lab.run(&nodes, script);
    let third = run_of(&flow, "3");
    assert_eq!(third.state, SubtaskState::Attention);
    let report = third.outcome.as_ref().unwrap();
    assert_eq!(report.verdict, Some(Verdict::Blocked));
    assert_eq!(report.files[0].path, "shared.txt");
    assert!(third.output_tail.contains("shared.txt"));
    assert_eq!(run_of(&flow, "4").state, SubtaskState::Skipped);

    // The merge was aborted, the agent did not run and both commits are intact.
    let tree = lab.worktree(&flow, "3");
    assert_eq!(lab.git_in(&tree, &["status", "--porcelain"]), "");
    assert_eq!(
        lab.git_in(&tree, &["rev-parse", "HEAD"]),
        commit(&flow, "1")
    );
    assert!(!tree.join("3.txt").exists());

    // The person solves it in that worktree and runs the step again.
    let second = commit(&flow, "2").to_string();
    let merge = Command::new("git")
        .args(["merge", "--no-edit", &second])
        .current_dir(&tree)
        .output()
        .unwrap();
    assert!(!merge.status.success());
    std::fs::write(tree.join("shared.txt"), "1 and 2\n").unwrap();
    lab.git_in(&tree, &["commit", "-qam", "solve"]);
    flow.rerun_node("3");
    finish(&mut flow);
    assert!(flow.runs.iter().all(|r| r.state == SubtaskState::Done));
    let last = commit(&flow, "4");
    assert_eq!(lab.git(&["show", &format!("{last}:shared.txt")]), "1 and 2");
    assert_eq!(lab.git(&["show", &format!("{last}:3.txt")]), "ran");
    lab.assert_checkout_untouched();
}

#[test]
fn review_runs_detached_at_the_commit_and_the_fix_builds_on_it() {
    let lab = Lab::new();
    let script = r#"
        case "$ORBIT_SUBTASK_ID" in
          code) echo v1 > code.txt;;
          review) git rev-parse HEAD; git symbolic-ref -q HEAD || echo DETACHED; cat code.txt
             echo '<node_outcome>{"summary":"needs work","verdict":"changes_requested"}</node_outcome>';;
          fix) echo v2 >> code.txt;;
        esac"#;
    let nodes = plan(&[
        ("code", true, &[]),
        ("review", false, &["code"]),
        ("fix", true, &["review"]),
    ]);
    let flow = lab.run(&nodes, script);
    let code = commit(&flow, "code");
    let review = outcome(&flow, "review");
    let seen = &run_of(&flow, "review").output_tail;
    assert!(seen.contains(code) && seen.contains("DETACHED") && seen.contains("v1"));
    assert_eq!(review.verdict, Some(Verdict::ChangesRequested));
    assert_eq!(review.commit, None);
    // Nothing was left in the review checkout, so it is gone.
    assert!(!lab.worktree(&flow, "review").exists());
    assert_eq!(
        lab.git(&["rev-parse", &format!("{}^", commit(&flow, "fix"))]),
        code
    );
    lab.assert_checkout_untouched();
}

#[test]
fn copied_files_stay_out_of_the_commit() {
    let lab = Lab::new();
    lab.write(".env", "TOKEN=1\n");
    // The agent stops ignoring the file, so a plain `git add -A` would take it.
    let script = "test -f .env && : > .gitignore && echo code > code.txt";
    let flow = lab.run(&plan(&[("1", true, &[])]), script);
    let files = lab.git(&["ls-tree", "--name-only", commit(&flow, "1")]);
    assert_eq!(files, ".gitignore\ncode.txt\nshared.txt");
    assert!(lab.worktree(&flow, "1").join(".env").exists());
}

#[test]
fn secrets_block_the_commit_and_the_dependents() {
    let key = format!("sk-{}", "a1".repeat(12));
    let cases = [
        // A secret in a normal file, a credential file, and both committed by the agent itself.
        (format!("echo 'k = \"{key}\"' > a.rs"), "a.rs:1"),
        ("echo x > .env.production".to_string(), ".env.production"),
        (
            format!("echo '{key}' > b.txt; git add b.txt; git commit -qm x; echo clean > b.txt"),
            "b.txt:1",
        ),
        ("git add -f .env; git commit -qm x".to_string(), ".env"),
        (
            format!("git config color.diff always; echo 'k = \"{key}\"' > c.rs"),
            "c.rs:1",
        ),
        (
            "git checkout -qb side; git add -f .env; git commit -qm side; git checkout -q -; git merge --no-ff -qm m side".to_string(),
            ".env",
        ),
        (
            format!("git checkout -qb side; echo 'k = \"{key}\"' > m.rs; git add m.rs; git commit -qm side; git checkout -q -; git merge --no-ff -qm m side"),
            "m.rs:1",
        ),
        // Introduced by the merge commit itself, so only its first-parent diff shows it.
        (
            "git checkout -qb side; echo s > s.txt; git add s.txt; git commit -qm side; git checkout -q -; git merge --no-ff --no-commit -q side; git add -f .env; git commit -qm m".to_string(),
            ".env",
        ),
        (
            format!("git checkout -qb side; echo s > s.txt; git add s.txt; git commit -qm side; git checkout -q -; git merge --no-ff --no-commit -q side; echo 'k = \"{key}\"' > e.rs; git add e.rs; git commit -qm m; echo clean > e.rs"),
            "e.rs:1",
        ),
    ];
    for (script, place) in cases {
        let lab = Lab::new();
        lab.write(".env", "TOKEN=1\n");
        let nodes = plan(&[("1", true, &[]), ("2", true, &["1"])]);
        let flow = lab.run(&nodes, &script);
        let run = run_of(&flow, "1");
        assert_eq!(run.state, SubtaskState::Failed, "{script}");
        assert!(run.outcome.is_none());
        assert!(run.output_tail.contains("may expose secrets"));
        assert!(run.output_tail.contains(place), "{}", run.output_tail);
        assert!(!run.output_tail.contains(&key));
        assert_eq!(run_of(&flow, "2").state, SubtaskState::Skipped);
        // Nothing stays staged; the work is still in the worktree.
        let tree = lab.worktree(&flow, "1");
        assert_eq!(lab.git_in(&tree, &["diff", "--cached", "--name-only"]), "");
        lab.assert_checkout_untouched();
    }
}

#[test]
fn worktree_failure_fails_the_node_and_spares_the_project() {
    let lab = Lab::new();
    let blocker = lab.base.join(".orbit-worktrees");
    std::fs::write(&blocker, "not a folder").unwrap();
    let nodes = plan(&[("1", true, &[]), ("2", false, &["1"])]);
    let mut flow = lab.run(&nodes, "echo ran > ran.txt");
    let run = run_of(&flow, "1");
    assert_eq!(run.state, SubtaskState::Failed);
    assert!(run
        .output_tail
        .contains("Could not prepare the git worktree"));
    assert_eq!(run_of(&flow, "2").state, SubtaskState::Skipped);
    assert!(!lab.repo.join("ran.txt").exists());
    lab.assert_checkout_untouched();

    // With the cause gone, the same step can run.
    std::fs::remove_file(&blocker).unwrap();
    flow.rerun_node("1");
    finish(&mut flow);
    assert!(outcome(&flow, "1").commit.is_some());
}

#[test]
fn several_code_nodes_outside_git_fail_instead_of_sharing_the_folder() {
    let lab = Lab::new();
    std::fs::remove_dir_all(lab.repo.join(".git")).unwrap();
    let flow = lab.run(
        &plan(&[("1", true, &[]), ("2", true, &[])]),
        "echo ran > ran.txt",
    );
    assert!(flow.runs.iter().all(|r| r.state == SubtaskState::Failed));
    assert!(run_of(&flow, "1")
        .output_tail
        .contains("not a git repository"));
    assert!(!lab.repo.join("ran.txt").exists());
    // A plan with one step has nothing to be isolated from.
    let flow = lab.run(&plan(&[("1", true, &[])]), "echo ran > ran.txt");
    assert_eq!(outcome(&flow, "1").commit, None);
    assert!(lab.repo.join("ran.txt").exists());
}

#[test]
fn a_node_without_changes_hands_over_no_commit() {
    let lab = Lab::new();
    let nodes = plan(&[("1", true, &[]), ("2", true, &["1"])]);
    let script = r#"[ "$ORBIT_SUBTASK_ID" = 1 ] || echo x > x.txt"#;
    let flow = lab.run(&nodes, script);
    assert_eq!(outcome(&flow, "1").commit, None);
    assert!(outcome(&flow, "1").files.is_empty());
    let parent = lab.git(&["rev-parse", &format!("{}^", commit(&flow, "2"))]);
    assert_eq!(parent, lab.git(&["rev-parse", "main"]));
}

#[test]
fn a_failing_commit_hook_fails_the_node() {
    use std::os::unix::fs::PermissionsExt as _;
    let lab = Lab::new();
    let hook = lab.repo.join(".git/hooks/pre-commit");
    std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
    std::fs::write(&hook, "#!/bin/sh\necho lint broke >&2\nexit 1\n").unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    let flow = lab.run(&plan(&[("1", true, &[])]), "echo x > x.txt");
    let run = run_of(&flow, "1");
    assert_eq!(run.state, SubtaskState::Failed);
    assert!(run.output_tail.contains("could not commit"));
    assert!(run.output_tail.contains("lint broke"));
    assert!(lab.worktree(&flow, "1").join("x.txt").exists());
}

#[test]
fn setup_runs_once_and_again_after_an_interruption() {
    let lab = Lab::new();
    lab.write(".env", "A=1");
    let setup = WorktreeSetup {
        copy: None,
        command: "echo ready > setup.txt && echo setup-ran".into(),
    };
    let node = |id: &str, changes_code| PlanSubtask {
        id: id.into(),
        title: String::new(),
        prompt: "p".into(),
        tier: TaskTier::Light,
        reason: String::new(),
        depends_on: Vec::new(),
        changes_code,
        ..PlanSubtask::default()
    };
    let lines = Arc::new(Mutex::new(Vec::new()));
    let sink = lines.clone();
    let on_line: OnLine = Arc::new(move |_, s| sink.lock().unwrap().push(s));
    let cancel = AtomicBool::new(false);
    let start = |node: &PlanSubtask| -> Result<NodeWorkspace, NodeError> {
        let request = NodeRequest {
            start: None,
            run_id: "run1",
            node,
            commits: &[],
            multi_node: true,
        };
        prepare(&lab.repo, &setup, &request, &cancel, &on_line)
    };
    let count = |text: &str| {
        let lines = lines.lock().unwrap();
        lines.iter().filter(|l| *l == text).count()
    };

    let first = start(&node("s1", true)).unwrap();
    assert_eq!(first.cwd, lab.base.join(".orbit-worktrees/run1/s1"));
    assert_eq!(
        std::fs::read_to_string(first.cwd.join(".env")).unwrap(),
        "A=1"
    );
    assert!(first.cwd.join("setup.txt").exists() && !lab.repo.join("setup.txt").exists());
    // A rerun keeps the worktree, its base and the list of copied files.
    assert_eq!(start(&node("s1", true)).unwrap(), first);
    assert_eq!((count("setup-ran"), count("copied: .env")), (1, 1));
    // Read-only and independent of code: the project folder itself.
    let shared = start(&node("s2", false)).unwrap();
    assert_eq!((shared.cwd, shared.worktree), (lab.repo.clone(), None));

    // Interrupted during the setup: prepared again, once.
    cancel.store(true, Ordering::SeqCst);
    let third = start(&node("s3", true)).unwrap().cwd;
    assert!(!third.join("setup.txt").exists());
    cancel.store(false, Ordering::SeqCst);
    start(&node("s3", true)).unwrap();
    assert!(third.join("setup.txt").exists());
    std::fs::remove_file(third.join("setup.txt")).unwrap();
    start(&node("s3", true)).unwrap();
    assert!(!third.join("setup.txt").exists());

    // The branch exists but its worktree is gone: an error, never the project folder.
    std::fs::remove_dir_all(&first.cwd).unwrap();
    lab.git(&["worktree", "prune"]);
    assert!(matches!(
        start(&node("s1", true)),
        Err(NodeError::Failed(_))
    ));
}

const SQUAD_PLAN: &str = r#"{"subtasks":[
    {"id":"code","prompt":"p","tier":"light","role":"coder","changes_code":true},
    {"id":"review","prompt":"p","tier":"light","role":"critic","reviews":"code"},
    {"id":"after","prompt":"p","tier":"light","depends_on":["code"]}]}"#;

fn squad(cfg: RunnerConfig, budget: FlowBudget) -> RunnerConfig {
    cfg.with_squad(SquadPolicy::default(), budget, &[])
}

#[test]
fn a_review_that_requests_changes_reopens_the_author_a_limited_number_of_times() {
    let lab = Lab::new();
    // The reviewer is never satisfied; every author attempt appends to the same file.
    let script = r#"if [ "$ORBIT_SUBTASK_ID" = review ]; then
            printf '<node_outcome>{"summary":"missing test","verdict":"changes_requested"}</node_outcome>\n'
        else
            echo "$ORBIT_SUBTASK_ID" >> work.txt
            printf '%s\n' "$ORBIT_SUBTASK_PROMPT" > prompt-"$ORBIT_SUBTASK_ID".log
        fi"#;
    let mut flow = lab.start_with(SQUAD_PLAN, script, |cfg| squad(cfg, FlowBudget::default()));
    finish(&mut flow);
    assert_eq!(flow.review_rounds("code"), 2);
    assert_eq!(flow.attempt_count("code"), 3);
    assert_eq!(flow.attempt_count("review"), 3);
    // Dependents start once, after the last review.
    assert_eq!(flow.attempt_count("after"), 1);
    assert_eq!(run_of(&flow, "after").state, SubtaskState::Done);
    // Author and reviewer are different providers.
    assert_ne!(
        flow.subtask_provider_name("code", TaskTier::Light),
        flow.subtask_provider_name("review", TaskTier::Light)
    );
    let prompt = std::fs::read_to_string(lab.worktree(&flow, "code").join("prompt-code.log"));
    assert!(prompt
        .unwrap()
        .contains("<dependency_outcome node_id=\"review\">"));
    lab.assert_checkout_untouched();
}

#[test]
fn an_exhausted_budget_stops_new_steps() {
    let lab = Lab::new();
    let budget = FlowBudget {
        max_nodes: Some(1),
        ..FlowBudget::default()
    };
    let mut flow = lab.start_with(SQUAD_PLAN, "true", |cfg| squad(cfg, budget));
    finish(&mut flow);
    assert_eq!(flow.phase, Phase::Finished);
    assert_eq!(run_of(&flow, "code").state, SubtaskState::Done);
    assert_eq!(run_of(&flow, "review").state, SubtaskState::Skipped);
    assert_eq!(run_of(&flow, "after").state, SubtaskState::Skipped);
    assert_eq!(flow.budget_notice(), Some("step budget reached (1 of 1)"));
    assert!(flow
        .summary
        .as_deref()
        .unwrap()
        .contains("step budget reached"));
}

/// Shell line of a reviewer that always asks for changes.
const REQUEST_CHANGES: &str = r#"printf '<node_outcome>{"summary":"missing test","verdict":"changes_requested"}</node_outcome>\n'"#;

#[test]
fn a_reopened_step_also_reruns_what_was_built_on_it() {
    let lab = Lab::new();
    let plan = r#"{"subtasks":[
        {"id":"code","prompt":"p","tier":"light","changes_code":true},
        {"id":"test","prompt":"p","tier":"light","changes_code":true,"depends_on":["code"]},
        {"id":"review","prompt":"p","tier":"light","reviews":"code","depends_on":["test"]}]}"#;
    let script = format!(
        r#"if [ "$ORBIT_SUBTASK_ID" = review ]; then {REQUEST_CHANGES}
        else echo x >> "$ORBIT_SUBTASK_ID.txt"; fi"#
    );
    let mut flow = lab.start_with(plan, &script, |cfg| squad(cfg, FlowBudget::default()));
    finish(&mut flow);
    for id in ["code", "test", "review"] {
        assert_eq!(flow.attempt_count(id), 3, "{id}");
    }
    // The last test ran on the last version of the code.
    lab.git(&[
        "merge-base",
        "--is-ancestor",
        commit(&flow, "code"),
        commit(&flow, "test"),
    ]);
    let code = lab.git(&["show", &format!("{}:code.txt", commit(&flow, "test"))]);
    assert_eq!(code.lines().count(), 3);
}

#[test]
fn requested_changes_count_even_when_another_reviewer_cannot_run() {
    let plan = r#"{"subtasks":[
        {"id":"code","prompt":"p","tier":"light","changes_code":true},
        {"id":"other","prompt":"p","tier":"light","changes_code":true},
        {"id":"r1","prompt":"p","tier":"light","reviews":"code"},
        {"id":"r2","prompt":"p","tier":"light","reviews":"code","depends_on":["other"]}]}"#;
    let cases = [
        // Both write the same file: the second reviewer stops at the merge conflict.
        ("echo other > code.txt", SubtaskState::Attention),
        // Something is in the way of its worktree.
        ("echo other > other.txt; touch ../r2", SubtaskState::Failed),
        // It never starts, because a step it needs failed.
        ("exit 1", SubtaskState::Skipped),
    ];
    for (other, state) in cases {
        let lab = Lab::new();
        let script = format!(
            r#"case "$ORBIT_SUBTASK_ID" in
                code) echo code >> code.txt ;;
                other) sleep 1; {other} ;;
                *) {REQUEST_CHANGES} ;;
            esac"#
        );
        let mut flow = lab.start_with(plan, &script, |cfg| squad(cfg, FlowBudget::default()));
        finish(&mut flow);
        assert_eq!(run_of(&flow, "r2").state, state);
        assert_eq!(flow.review_rounds("code"), 2, "{state:?}");
        assert_eq!(flow.attempt_count("r1"), 3, "{state:?}");
    }
}

#[test]
fn reported_cost_and_tokens_count_towards_the_budget() {
    let script = r#"printf '{"type":"result","result":"ok","usage":{"input_tokens":50,"output_tokens":10},"total_cost_usd":0.6}\n'"#;
    let cost = FlowBudget {
        max_cost_micros: Some(1_000_000),
        ..FlowBudget::default()
    };
    let tokens = FlowBudget {
        max_tokens: Some(100),
        ..FlowBudget::default()
    };
    for (budget, notice) in [
        (cost, "cost budget reached ($1.20 of $1.00)"),
        (tokens, "token budget reached (120 of 100)"),
    ] {
        let lab = Lab::new();
        let mut flow = lab.start_with(SQUAD_PLAN, script, |cfg| squad(cfg, budget));
        finish(&mut flow);
        // The first step is under the limit, the second one crosses it.
        assert_eq!(run_of(&flow, "code").state, SubtaskState::Done);
        assert_eq!(run_of(&flow, "review").state, SubtaskState::Done);
        assert_eq!(run_of(&flow, "after").state, SubtaskState::Skipped);
        assert_eq!(flow.budget_notice(), Some(notice));
    }
}

#[test]
fn a_rerun_over_budget_keeps_the_finished_steps() {
    let lab = Lab::new();
    let budget = FlowBudget {
        max_nodes: Some(3),
        ..FlowBudget::default()
    };
    let mut flow = lab.start_with(SQUAD_PLAN, "true", |cfg| squad(cfg, budget));
    finish(&mut flow);
    assert!(!flow.can_rerun_node("code"));
    flow.rerun_node("code");
    assert_eq!(flow.phase, Phase::Finished);
    for id in ["code", "review", "after"] {
        assert_eq!(run_of(&flow, id).state, SubtaskState::Done, "{id}");
        assert_eq!(flow.attempt_count(id), 1, "{id}");
    }
}

#[test]
fn a_review_round_that_does_not_fit_the_budget_keeps_the_finished_steps() {
    // `test` is already done when the review asks for changes.
    let plan = r#"{"subtasks":[
        {"id":"code","prompt":"p","tier":"light","changes_code":true},
        {"id":"test","prompt":"p","tier":"light","depends_on":["code"]},
        {"id":"review","prompt":"p","tier":"light","reviews":"code","depends_on":["test"]}]}"#;
    let script = format!(
        r#"if [ "$ORBIT_SUBTASK_ID" = review ]; then {REQUEST_CHANGES}
        else echo x >> "$ORBIT_SUBTASK_ID.txt"; fi"#
    );
    // Three steps ran; a round needs three more. One or two left are not enough.
    for max in [4, 5] {
        let lab = Lab::new();
        let budget = FlowBudget {
            max_nodes: Some(max),
            ..FlowBudget::default()
        };
        let mut flow = lab.start_with(plan, &script, |cfg| squad(cfg, budget));
        finish(&mut flow);
        assert_eq!(flow.review_rounds("code"), 0, "{max}");
        for id in ["code", "test", "review"] {
            assert_eq!(run_of(&flow, id).state, SubtaskState::Done, "{max} {id}");
            assert_eq!(flow.attempt_count(id), 1, "{max} {id}");
        }
    }
    let lab = Lab::new();
    let budget = FlowBudget {
        max_nodes: Some(6),
        ..FlowBudget::default()
    };
    let mut flow = lab.start_with(plan, &script, |cfg| squad(cfg, budget));
    finish(&mut flow);
    assert_eq!(flow.review_rounds("code"), 1);
    assert_eq!(flow.attempt_count("review"), 2);
}

#[test]
fn rerunning_a_reviewed_step_drops_the_old_verdict() {
    let lab = Lab::new();
    let script = format!(r#"if [ "$ORBIT_SUBTASK_ID" = review ]; then {REQUEST_CHANGES}; fi"#);
    let mut flow = lab.start_with(SQUAD_PLAN, &script, |cfg| squad(cfg, FlowBudget::default()));
    finish(&mut flow);
    assert!(run_of(&flow, "review").outcome.is_some());
    flow.rerun_node("code");
    let review = run_of(&flow, "review");
    assert_eq!(review.state, SubtaskState::Pending);
    assert_eq!(review.outcome, None);
    finish(&mut flow);
    // The new version was reviewed again.
    assert_eq!(flow.attempt_count("review"), 6);
}

#[test]
fn a_rerun_keeps_the_cross_review_and_a_stored_run_cannot_be_rerun_in_place() {
    let lab = Lab::new();
    let mut flow = lab.start_with(SQUAD_PLAN, "true", |cfg| squad(cfg, FlowBudget::default()));
    finish(&mut flow);
    let names = |flow: &FlowRunner| {
        ["code", "review"].map(|id| flow.subtask_provider_name(id, TaskTier::Light))
    };
    let before = names(&flow);
    assert_ne!(before[0], before[1]);
    let record = flow.to_record().unwrap();
    flow.rerun();
    finish(&mut flow);
    assert_eq!(names(&flow), before);

    let mut reopened = FlowRunner::new(lab.base.join("history"));
    reopened.open_record(&record, Instant::now());
    assert_eq!(names(&reopened), before);
    assert!(!reopened.can_rerun_node("code"));
    reopened.rerun();
    assert!(!reopened.is_active());
}

fn locked(mut cfg: RunnerConfig) -> RunnerConfig {
    cfg.limits.require_approval = true;
    cfg.limits.max_parallel = Some(1);
    cfg.limits.budget.max_nodes = Some(2);
    cfg
}

const INDEPENDENT_PLAN: &str = r#"{"subtasks":[
    {"id":"a","prompt":"p","tier":"light"},
    {"id":"b","prompt":"p","tier":"light"},
    {"id":"c","prompt":"p","tier":"light"}]}"#;

#[test]
fn run_limits_hold_the_plan_and_cap_steps_outside_squad_mode() {
    let lab = Lab::new();
    let mut flow = lab.start_with(INDEPENDENT_PLAN, "true", locked);
    let started = Instant::now();
    while flow.phase == Phase::Planning {
        assert!(started.elapsed() < Duration::from_secs(30), "timed out");
        std::thread::sleep(Duration::from_millis(10));
        flow.poll(Instant::now());
    }
    assert_eq!(flow.phase, Phase::Review);
    assert!(flow.runs.iter().all(|r| r.state == SubtaskState::Pending));
    flow.confirm_run();
    // One step at a time.
    let running = flow
        .runs
        .iter()
        .filter(|r| r.state == SubtaskState::Running);
    assert_eq!(running.count(), 1);
    finish(&mut flow);
    assert_eq!(run_of(&flow, "c").state, SubtaskState::Skipped);
    assert_eq!(flow.budget_notice(), Some("step budget reached (2 of 2)"));
}

#[test]
fn a_step_is_read_by_run_and_node_id_alone() {
    let lab = Lab::new();
    let plan = r#"{"subtasks":[
        {"id":"code","title":"Write it","prompt":"p","tier":"light","changes_code":true},
        {"id":"read","prompt":"p","tier":"light"}]}"#;
    let script = r#"if [ "$ORBIT_SUBTASK_ID" = code ]; then
            echo added-line > work.txt
            printf '<node_outcome>{"summary":"wrote it","tests":{"passed":true,"summary":"1 ok"}}</node_outcome>\n'
        fi"#;
    let flow = lab.run(plan, script);
    let record = flow.to_record().unwrap();
    let repos = [lab.repo.clone()];

    let done = node_diff(&record, "code", &repos).unwrap();
    assert!(done.commit.is_some() && !done.truncated);
    assert!(done.diff.contains("+added-line"), "{}", done.diff);

    let RemoteMessage::FlowNodeDetails(details) = node_details("q", &record, "code").unwrap()
    else {
        panic!("not the details");
    };
    let FlowNodeDetails {
        title,
        status,
        summary,
        tests,
        files,
        commit,
        ..
    } = *details;
    assert_eq!((title.as_str(), status.as_str()), ("Write it", "done"));
    assert_eq!(summary.as_deref(), Some("wrote it"));
    assert_eq!(tests.as_deref(), Some("passed: 1 ok"));
    assert_eq!(files.len(), 1);
    assert_eq!(commit, done.commit);

    assert_eq!(
        node_diff(&record, "read", &repos),
        Err(flow_errors::NO_DIFF)
    );
    for missing in ["nope", "../code", "HEAD"] {
        assert_eq!(
            node_diff(&record, missing, &repos),
            Err(flow_errors::NODE_NOT_FOUND)
        );
        assert!(node_details("q", &record, missing).is_err());
    }
    // A project that does not have the commit gives nothing.
    let other = Lab::new();
    let mut elsewhere = record.clone();
    elsewhere.id = "gone".into();
    assert_eq!(
        node_diff(&elsewhere, "code", std::slice::from_ref(&other.repo)),
        Err(flow_errors::NO_DIFF)
    );
    // A stored commit that is not an object id never reaches git.
    let mut forged = record.clone();
    if let Some(outcome) = forged.subtasks[0].outcome.as_mut() {
        outcome.commit = Some("--output=/tmp/x".into());
    }
    assert_eq!(
        node_diff(&forged, "code", &repos),
        Err(flow_errors::DIFF_FAILED)
    );

    // Without a commit, what is still in the worktree is shown, without credential files.
    let worktree = lab.worktree(&flow, "code");
    std::fs::write(worktree.join("shared.txt"), "not committed\n").unwrap();
    std::fs::write(worktree.join("new.txt"), "x\n").unwrap();
    let mut pending = record.clone();
    pending.subtasks[0].outcome = None;
    let open = node_diff(&pending, "code", &repos).unwrap();
    assert_eq!(open.commit, None);
    assert!(open.diff.contains("+not committed"), "{}", open.diff);
    assert!(open.diff.contains("new.txt"), "{}", open.diff);
    std::fs::write(worktree.join(".env"), "TOKEN_VALUE=abc123\n").unwrap();
    lab.git_in(&worktree, &["add", "-f", ".env"]);
    let hidden = node_diff(&pending, "code", &repos).unwrap();
    assert!(!hidden.diff.contains("abc123"), "{}", hidden.diff);
    lab.assert_checkout_untouched();
}

/// Request split automatically, sent to a Claude tab whose default model is `opus`.
fn auto(cfg: RunnerConfig) -> RunnerConfig {
    let default = default_route(AgentKind::Claude, Some("opus"));
    cfg.with_auto(AutoTasksSettings::default(), default, &[])
}

/// Drive a run until it stops being active, whatever the end.
fn settle(flow: &mut FlowRunner) {
    let started = Instant::now();
    while flow.is_active() {
        assert!(started.elapsed() < Duration::from_secs(30), "timed out");
        std::thread::sleep(Duration::from_millis(10));
        flow.poll(Instant::now());
    }
}

#[test]
fn a_split_request_sees_uncommitted_work_and_brings_its_changes_back() {
    let lab = Lab::new();
    lab.write("mine.txt", "one\ntwo\nthree\nfour\nfive\n");
    lab.git(&["add", "mine.txt"]);
    lab.git(&["commit", "-qm", "mine"]);
    // Not committed: a changed file, a new one, and a credential Git does not ignore.
    lab.write("mine.txt", "one\nTWO\nthree\nfour\nfive\n");
    lab.write("new.txt", "draft\n");
    lab.write("id_rsa", "secret");
    let before = lab.git(&["status", "--porcelain"]);

    // Two independent tasks that change files, so Orbit adds the closing one.
    let script = r#"
        case "$ORBIT_SUBTASK_ID" in
          1) cat new.txt > seen.txt; ls > listing.txt; sed -i.bak s/five/FIVE/ mine.txt; rm mine.txt.bak;;
          2) echo two > second.txt;;
          final) cat seen.txt second.txt mine.txt; test ! -e id_rsa
             echo '<node_outcome>{"summary":"Both parts work."}</node_outcome>';;
        esac"#;
    let raw = plan(&[("1", true, &[]), ("2", true, &[])]);
    let mut flow = lab.start_with(&raw, script, auto);
    finish(&mut flow);
    let last = outcome(&flow, "final");
    assert!(last.summary.contains("Both parts work."));
    assert_eq!(last.commit, None, "it only read");
    let output = &run_of(&flow, "final").output_tail;
    assert!(output.contains("draft") && output.contains("TWO") && output.contains("FIVE"));
    assert_eq!(flow.auto_answer(), Some("Both parts work."));
    assert!(flow.summary.as_deref().unwrap().starts_with("Both parts"));

    // Nothing reached the project yet.
    assert_eq!(lab.git(&["status", "--porcelain"]), before);
    let result = flow.auto_result().unwrap();
    assert_eq!(result.files, 4, "seen, listing, mine and second");

    // The person goes on working on another line of the same file.
    lab.write("mine.txt", "ONE\nTWO\nthree\nfour\nfive\n");
    let undo = lab.base.join("undo");
    let session = orbit_core::SessionId::new_v4();
    let brought = result.bring(&undo, session, "Claude", "task").unwrap();
    assert_eq!((brought.files, brought.left.len()), (4, 0));
    let read = |p: &str| std::fs::read_to_string(lab.repo.join(p)).unwrap();
    assert_eq!(read("mine.txt"), "ONE\nTWO\nthree\nfour\nFIVE\n");
    assert_eq!(read("second.txt"), "two\n");
    assert_eq!(read("new.txt"), "draft\n");
    // No commit was made, and the worktrees and branches are gone.
    assert_eq!(lab.git(&["rev-list", "--count", "main"]), "2");
    assert_eq!(lab.git(&["branch", "--format=%(refname:short)"]), "main");
    assert_eq!(lab.git(&["worktree", "list"]).lines().count(), 1);
    let repo = orbit_core::request_undo::UndoRepo::open(&undo, &lab.repo).unwrap();
    assert_eq!(repo.list().unwrap().len(), 1, "it can be undone");
}

#[test]
fn lines_the_person_changed_meanwhile_stay_and_so_do_the_branches() {
    let lab = Lab::new();
    let script = r#"[ "$ORBIT_SUBTASK_ID" = 1 ] && echo agent > shared.txt; true"#;
    let raw = plan(&[("1", true, &[]), ("2", false, &["1"])]);
    let mut flow = lab.start_with(&raw, script, auto);
    finish(&mut flow);
    lab.write("shared.txt", "person\n");
    let session = orbit_core::SessionId::new_v4();
    let result = flow.auto_result().unwrap();
    let brought = result
        .bring(&lab.base.join("undo"), session, "Claude", "task")
        .unwrap();
    assert_eq!(
        (brought.files, brought.left),
        (0, vec!["shared.txt".to_string()])
    );
    let text = std::fs::read_to_string(lab.repo.join("shared.txt")).unwrap();
    assert_eq!(text, "person\n");
    let branch = format!("orbit/{}/1", flow.run_id());
    assert_eq!(lab.git(&["show", &format!("{branch}:shared.txt")]), "agent");
}

#[test]
fn commits_of_a_failed_task_survive_bringing_the_others() {
    let lab = Lab::new();
    // Task 2 commits its work by itself and then fails, which leaves a clean worktree.
    let script = r#"
        case "$ORBIT_SUBTASK_ID" in
          1) echo one > first.txt;;
          2) echo partial > second.txt; git add second.txt
             git -c user.name=a -c user.email=a@example.com commit -qm partial; exit 1;;
        esac"#;
    let raw = plan(&[("1", true, &[]), ("2", true, &[])]);
    let mut flow = lab.start_with(&raw, script, auto);
    settle(&mut flow);
    assert_eq!(run_of(&flow, "2").state, SubtaskState::Failed);
    let session = orbit_core::SessionId::new_v4();
    let result = flow.auto_result().unwrap();
    let brought = result
        .bring(&lab.base.join("undo"), session, "Claude", "task")
        .unwrap();
    assert_eq!((brought.files, brought.left.len()), (1, 0));
    let kept = format!("orbit/{}/2:second.txt", flow.run_id());
    assert_eq!(lab.git(&["show", &kept]), "partial");
    assert!(lab.worktree(&flow, "2").exists());
    assert!(!lab.worktree(&flow, "1").exists());
}

#[test]
fn a_single_step_is_not_run_as_tasks() {
    let lab = Lab::new();
    for raw in [plan(&[("1", true, &[])]), r#"{"subtasks":[]}"#.into()] {
        let mut flow = lab.start_with(&raw, "echo x > x.txt", auto);
        settle(&mut flow);
        assert!(matches!(&flow.phase, Phase::Error(why) if why.contains("single step")));
        assert!(flow.runs.is_empty());
    }
    lab.assert_checkout_untouched();
    // The Orchestrator still runs a plan with a single step.
    let flow = lab.run(&plan(&[("1", true, &[])]), "echo x > x.txt");
    assert_eq!(outcome(&flow, "1").files.len(), 1);
    assert!(flow.auto_result().is_none() && flow.auto_answer().is_none());
}

#[test]
fn a_task_whose_model_is_refused_runs_once_more_on_the_default() {
    let lab = Lab::new();
    // Task 1 is told that its model does not exist, once. Task 2 fails for another reason.
    let script = r#"
        case "$ORBIT_SUBTASK_ID" in
          1) [ -e "$PWD/../tried" ] && { echo ok; exit 0; }
             touch "$PWD/../tried"; echo "model not found"; exit 1;;
          2) echo "tests failed"; exit 1;;
        esac"#;
    let raw = plan(&[("1", false, &[]), ("2", false, &[])]);
    let mut flow = lab.start_with(&raw, script, auto);
    let label = |flow: &FlowRunner, id: &str| flow.model_label(id, TaskTier::Light);
    assert_eq!(label(&flow, "1"), "haiku");
    settle(&mut flow);
    assert_eq!(run_of(&flow, "1").state, SubtaskState::Done);
    assert_eq!(flow.attempt_count("1"), 2);
    assert_eq!(
        (label(&flow, "1"), label(&flow, "2")),
        ("opus".into(), "haiku".into())
    );
    assert_eq!(flow.attempt_count("2"), 1);
    assert_eq!(run_of(&flow, "2").state, SubtaskState::Failed);
    assert_eq!(run_of(&flow, "final").state, SubtaskState::Skipped);
    // The history says which provider and model ran each task.
    let record = flow.to_record().unwrap();
    assert_eq!(record.subtasks[0].model, "opus");
    assert_eq!(record.subtasks[0].provider.as_deref(), Some("claude"));
}

#[test]
fn outside_a_repository_only_read_only_requests_are_split() {
    let lab = Lab::new();
    let folder = lab.base.join("plain");
    std::fs::create_dir_all(&folder).unwrap();
    let there = |cfg: RunnerConfig| RunnerConfig {
        cwd: folder.clone(),
        ..auto(cfg)
    };
    let code = plan(&[("1", true, &[]), ("2", false, &["1"])]);
    let mut flow = lab.start_with(&code, "echo x > x.txt", there);
    settle(&mut flow);
    assert!(matches!(flow.phase, Phase::Error(_)));
    let read = plan(&[("1", false, &[]), ("2", false, &["1"])]);
    let mut flow = lab.start_with(&read, "echo fine", there);
    finish(&mut flow);
    assert_eq!(flow.auto_answer(), Some("fine"));
    assert!(flow.auto_result().is_none());
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 0);
}

/// Answers every hook with a function of whether it runs before an agent, and of the text.
struct Hooks<F>(F);

impl<F: Fn(bool, &str) -> Option<FlowHookReply> + Send + Sync> FlowHooks for Hooks<F> {
    fn before(&self, prompt: &str, _cancel: &AtomicBool) -> Option<FlowHookReply> {
        (self.0)(true, prompt)
    }

    fn after(&self, summary: &str, _cancel: &AtomicBool) -> Option<FlowHookReply> {
        (self.0)(false, summary)
    }
}

fn hooks(
    reply: impl Fn(bool, &str) -> Option<FlowHookReply> + Send + Sync + 'static,
) -> Option<Arc<dyn FlowHooks>> {
    Some(Arc::new(Hooks(reply)))
}

fn new_text(text: impl Into<String>) -> Option<FlowHookReply> {
    Some(FlowHookReply {
        text: Some(text.into()),
        ..FlowHookReply::default()
    })
}

fn because(reason: &str) -> Option<FlowHookReason> {
    Some(FlowHookReason {
        plugin: "dev.p".into(),
        reason: reason.into(),
    })
}

fn blocks(reason: &str) -> Option<FlowHookReply> {
    Some(FlowHookReply {
        block: because(reason),
        ..FlowHookReply::default()
    })
}

fn asks() -> Option<FlowHookReply> {
    Some(FlowHookReply {
        ask: because("late"),
        ..FlowHookReply::default()
    })
}

/// Writes its prompt next to the repository and changes a file.
const KEEP_PROMPT: &str = r#"
    printf '%s' "$ORBIT_SUBTASK_PROMPT" > "$ORBIT_TEST_OUT/prompt-$ORBIT_SUBTASK_ID"
    echo x > "$ORBIT_SUBTASK_ID.txt"
    echo '<node_outcome>{"summary":"original","verdict":"approved"}</node_outcome>'"#;

/// A run of [`KEEP_PROMPT`] with `reply` as its hooks.
fn hooked(
    lab: &Lab,
    nodes: &str,
    reply: impl Fn(bool, &str) -> Option<FlowHookReply> + Send + Sync + 'static,
) -> FlowRunner {
    let mut flow = lab.start_with(nodes, KEEP_PROMPT, |mut cfg| {
        let out = lab.base.display().to_string();
        cfg.session_env.push(("ORBIT_TEST_OUT".into(), out));
        cfg.with_flow_hooks(hooks(reply))
    });
    finish(&mut flow);
    flow
}

#[test]
fn hooks_rewrite_the_prompt_and_only_the_summary_of_a_step() {
    let lab = Lab::new();
    let nodes = plan(&[("1", true, &[]), ("2", false, &["1"])]);
    let flow = hooked(&lab, &nodes, |before, text| {
        if !before {
            return new_text(format!("\u{1b}[31mchecked\u{7} {text}"));
        }
        let mut reply = new_text(text.replace("task-", "job-\u{0}")).unwrap();
        reply.context = vec![
            ("dev.a".into(), "one\u{1b}".into()),
            ("dev.b".into(), " \u{7}".into()),
            ("dev.c".into(), "three".into()),
        ];
        Some(reply)
    });
    let prompt = |id: &str| std::fs::read_to_string(lab.base.join(format!("prompt-{id}"))).unwrap();
    assert!(prompt("1").starts_with("job-1\n\nEnd your answer"));
    let context = "\n\n[Context from plugin dev.a]\none\n\n[Context from plugin dev.c]\nthree";
    assert!(prompt("1").ends_with(context), "{}", prompt("1"));

    let first = outcome(&flow, "1");
    assert_eq!(first.summary, "checked original");
    assert_eq!(first.verdict, Some(Verdict::Approved));
    assert_eq!(first.files[0].path, "1.txt");
    assert_eq!(run_of(&flow, "1").exit_code, Some(0));
    // The dependent step gets the new summary and the untouched commit.
    assert!(prompt("2").contains("checked original"));
    assert!(prompt("2").contains(commit(&flow, "1")));
    lab.assert_checkout_untouched();
}

#[test]
fn a_rewritten_summary_obeys_the_limits_of_a_reported_one() {
    let lab = Lab::new();
    let flow = hooked(&lab, &plan(&[("1", false, &[])]), |before, _| {
        (!before).then(|| new_text("é".repeat(100_000)).unwrap())
    });
    let max = orbit_core::orchestrator_outcome::MAX_SUMMARY_CHARS;
    assert!(outcome(&flow, "1").summary.chars().count() <= max + 1);
}

#[test]
fn hooks_that_stop_a_step_before_or_after_it_keep_its_dependents_from_running() {
    let nodes = plan(&[("1", true, &[]), ("2", false, &["1"])]);
    for stop_before in [true, false] {
        for (ask, state) in [
            (false, SubtaskState::Failed),
            (true, SubtaskState::Attention),
        ] {
            let lab = Lab::new();
            let flow = hooked(&lab, &nodes, move |before, _| {
                let stop = || {
                    if ask {
                        asks()
                    } else {
                        blocks("not\n\u{1b}this")
                    }
                };
                (before == stop_before).then(stop).flatten()
            });
            let run = run_of(&flow, "1");
            assert_eq!(run.state, state, "{}", run.output_tail);
            assert_ne!(run.exit_code, Some(0));
            assert!(run.output_tail.contains("dev.p"), "{}", run.output_tail);
            assert_eq!(run.output_tail.contains(": not this"), !ask);
            assert_eq!(run_of(&flow, "2").state, SubtaskState::Skipped);
            assert_eq!(flow.attempt_count("1"), 1);
            assert_eq!(lab.base.join("prompt-1").exists(), !stop_before);
            assert!(flow.can_rerun_node("1"));
        }
    }
}

#[test]
fn hooks_cannot_make_a_prompt_empty_or_too_long_for_the_command_line() {
    use orbit_host::flow_hooks::MAX_PROMPT;
    let one = plan(&[("1", false, &[])]);
    for (text, why) in [
        ("x".repeat(MAX_PROMPT + 1), "too long"),
        (" \u{7}\n".to_string(), "empty"),
    ] {
        let lab = Lab::new();
        let flow = hooked(&lab, &one, move |before, _| {
            before.then(|| new_text(text.clone()).unwrap())
        });
        let run = run_of(&flow, "1");
        assert_eq!(run.state, SubtaskState::Failed);
        assert!(run.output_tail.contains(why), "{}", run.output_tail);
        assert!(!lab.base.join("prompt-1").exists());
    }
}

/// Waits, as a slow plugin does, until the run is stopped.
struct Stuck {
    waiting: Arc<AtomicU32>,
    stopped: Arc<AtomicU32>,
}

impl FlowHooks for Stuck {
    fn before(&self, _prompt: &str, cancel: &AtomicBool) -> Option<FlowHookReply> {
        self.waiting.fetch_add(1, Ordering::SeqCst);
        while !cancel.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(5));
        }
        self.stopped.fetch_add(1, Ordering::SeqCst);
        None
    }

    fn after(&self, _summary: &str, _cancel: &AtomicBool) -> Option<FlowHookReply> {
        None
    }
}

#[test]
fn stopping_a_run_reaches_a_hook_that_is_still_waiting() {
    let lab = Lab::new();
    let (waiting, stopped) = (Arc::default(), Arc::default());
    let stuck = Stuck {
        waiting: Arc::clone(&waiting),
        stopped: Arc::clone(&stopped),
    };
    let marker = lab.base.join("ran");
    let script = format!("touch '{}'", marker.display());
    let mut flow = lab.start_with(&plan(&[("1", false, &[])]), &script, |cfg| {
        cfg.with_flow_hooks(Some(Arc::new(stuck)))
    });
    let until = |flow: &mut FlowRunner, count: &AtomicU32| {
        let started = Instant::now();
        while count.load(Ordering::SeqCst) == 0 {
            assert!(started.elapsed() < Duration::from_secs(20), "timed out");
            std::thread::sleep(Duration::from_millis(5));
            flow.poll(Instant::now());
        }
    };
    until(&mut flow, &waiting);
    flow.stop();
    until(&mut flow, &stopped);
    assert_eq!(flow.phase, Phase::Stopped);
    std::thread::sleep(Duration::from_millis(100));
    assert!(!marker.exists(), "the agent started after the stop");
}

/// A real command line for the planner, the advisor and the steps: `claude -p <prompt> ...`.
fn with_program(lab: &Lab, reply: Option<Arc<dyn FlowHooks>>) -> FlowRunner {
    with_agent(lab, reply, |_| {})
}

/// [`with_program`], with `agent` changing which program and arguments run.
fn with_agent(
    lab: &Lab,
    reply: Option<Arc<dyn FlowHooks>>,
    agent: impl FnOnce(&mut RunnerConfig),
) -> FlowRunner {
    use orbit_core::orchestrator_advisor::AdvisorSettings;
    use std::os::unix::fs::PermissionsExt;
    let program = lab.base.join("claude");
    let out = lab.base.display();
    let script = format!(
        r#"#!/bin/sh
printf '%s %s\n' "$1" "$2" >> '{out}/leading'
for arg; do [ "$last" = -p ] && prompt=$arg; last=$arg; done
printf '%s\n=====\n' "$prompt" >> '{out}/prompts'
case "$prompt" in
  *PLANNER*) echo '{{"subtasks":[{{"id":"1","title":"One","prompt":"STEP","tier":"light"}}]}}';;
  *) echo fine;;
esac
"#
    );
    std::fs::write(&program, script).unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut settings = AdvisorSettings::default_for(AgentKind::Claude);
    settings.max_calls = 2;
    let mut flow = lab.start_with("{}", "", |mut cfg| {
        (cfg.program, cfg.fake_plan, cfg.fake_cmd) = (program, None, None);
        agent(&mut cfg);
        cfg.with_advisor(settings, &[]).with_flow_hooks(reply)
    });
    settle(&mut flow);
    flow
}

/// Which agent a prompt is for, in a run of [`with_program`].
fn reader(calls: &AtomicU32) -> &'static str {
    ["planner", "plan review", "step", "result"][calls.fetch_add(1, Ordering::SeqCst) as usize]
}

#[test]
fn the_planner_and_the_advisor_go_through_the_hooks_too() {
    let lab = Lab::new();
    let calls = AtomicU32::new(0);
    let after = Arc::new(Mutex::new(Vec::new()));
    let summaries = Arc::clone(&after);
    let reply = hooks(move |before, text| {
        if !before {
            summaries.lock().unwrap().push(text.to_string());
            return None;
        }
        let who = reader(&calls);
        if who == "planner" {
            return new_text("PLANNER");
        }
        new_text(format!("for the {who}"))
    });
    let flow = with_program(&lab, reply);
    assert_eq!(flow.phase, Phase::Finished);
    let prompts = std::fs::read_to_string(lab.base.join("prompts")).unwrap();
    assert_eq!(
        prompts.split("\n=====\n").collect::<Vec<_>>(),
        [
            "PLANNER",
            "for the plan review",
            "for the step",
            "for the result",
            ""
        ]
    );
    // Only steps have a summary to look at.
    assert_eq!(*after.lock().unwrap(), ["fine"]);
}

#[test]
fn the_hooks_also_surround_a_custom_agent() {
    let lab = Lab::new();
    let calls = AtomicU32::new(0);
    let reply = hooks(move |before, _| {
        if !before {
            return None;
        }
        let who = reader(&calls);
        if who == "planner" {
            return new_text("PLANNER");
        }
        new_text(format!("for the {who}"))
    });
    let flow = with_agent(&lab, reply, |cfg| {
        cfg.provider_name = "Work".into();
        cfg.base_args = vec!["--settings".into(), "my.json".into()];
    });
    assert_eq!(flow.phase, Phase::Finished);
    let read = |name: &str| std::fs::read_to_string(lab.base.join(name)).unwrap();
    assert_eq!(read("leading"), "--settings my.json\n".repeat(4));
    assert_eq!(
        read("prompts"),
        "PLANNER\n=====\nfor the plan review\n=====\nfor the step\n=====\nfor the result\n=====\n"
    );
}

#[test]
fn a_blocked_planner_ends_the_run_and_a_blocked_advisor_does_not() {
    for reply in [blocks("no plans"), asks()] {
        let lab = Lab::new();
        let flow = with_program(&lab, hooks(move |_, _| reply.clone()));
        let Phase::Error(why) = &flow.phase else {
            panic!("{:?}", flow.phase);
        };
        assert!(why.contains("dev.p"), "{why}");
        assert!(!lab.base.join("prompts").exists());
    }

    let lab = Lab::new();
    let calls = AtomicU32::new(0);
    let reply = hooks(move |before, _| {
        if !before {
            return None;
        }
        match reader(&calls) {
            "planner" => new_text("PLANNER"),
            "step" => None,
            _ => blocks("no advice"),
        }
    });
    let flow = with_program(&lab, reply);
    assert_eq!(flow.phase, Phase::Finished);
    assert_eq!(outcome(&flow, "1").summary, "fine");
    for call in &flow.advisor_calls {
        assert_eq!(call.state, SubtaskState::Failed);
        assert!(call
            .output_tail
            .contains("dev.p blocked the prompt: no advice"));
    }
    assert_eq!(flow.advisor_calls.len(), 2);
}

fn converging(mut cfg: RunnerConfig) -> RunnerConfig {
    cfg.converge = true;
    cfg
}

/// Each step writes its id to `<id>.txt`.
const OWN_FILE: &str = r#"echo "$ORBIT_SUBTASK_ID" > "$ORBIT_SUBTASK_ID.txt""#;

impl Lab {
    /// Lab on the branch `feat/foo`.
    fn on_feature() -> Self {
        let lab = Self::new();
        lab.git(&["switch", "-qc", "feat/foo"]);
        lab
    }

    fn converge(&self, plan: &str, script: &str) -> FlowRunner {
        let mut flow = self.start_with(plan, script, converging);
        finish(&mut flow);
        flow
    }

    fn read(&self, rel: &str) -> String {
        std::fs::read_to_string(self.repo.join(rel)).unwrap()
    }

    fn tip(&self, branch: &str) -> String {
        self.git(&["rev-parse", &format!("refs/heads/{branch}")])
    }

    fn orbit_branches(&self) -> String {
        self.git(&["branch", "--list", "orbit/*", "--format=%(refname:short)"])
    }

    /// Nothing of the run is left besides its commits.
    fn assert_no_leftovers(&self) {
        assert_eq!(self.orbit_branches(), "");
        assert_eq!(self.git(&["worktree", "list"]).lines().count(), 1);
    }
}

/// `(branch, commit, files)` of a run that reached its branch.
fn converged(flow: &FlowRunner) -> (&str, &str, usize) {
    match &flow.convergence {
        Some(ConvergenceStatus::Converged {
            branch,
            commit,
            files,
        }) => (branch, commit, *files),
        other => panic!("not converged: {other:?}"),
    }
}

/// `(kept_branch, reason, files)` of a run that did not reach its branch.
fn stuck(flow: &FlowRunner) -> (Option<&str>, &str, &[String]) {
    match &flow.convergence {
        Some(ConvergenceStatus::NeedsAttention {
            kept_branch,
            reason,
            files,
            ..
        }) => (kept_branch.as_deref(), reason, files),
        other => panic!("no attention needed: {other:?}"),
    }
}

#[test]
fn a_finished_step_fast_forwards_the_branch_of_the_run() {
    let lab = Lab::on_feature();
    lab.write(".env", "TOKEN=1\n");
    let flow = lab.converge(&plan(&[("1", true, &[])]), OWN_FILE);
    let step = commit(&flow, "1");
    assert_eq!(converged(&flow), ("feat/foo", step, 1));
    assert_eq!(lab.tip("feat/foo"), step);
    assert_eq!(lab.git(&["symbolic-ref", "--short", "HEAD"]), "feat/foo");
    assert_eq!(lab.git(&["rev-list", "--count", "main"]), "1");
    assert_eq!(lab.read("1.txt"), "1\n");
    assert_eq!(lab.git(&["status", "--porcelain"]), "");
    lab.assert_no_leftovers();
    // The summary and the saved run say so, and there is nothing left to retry.
    let summary = flow.summary.as_deref().unwrap();
    assert!(summary.contains("Merged into feat/foo"), "{summary}");
    let record = flow.to_record().unwrap();
    assert_eq!(record.convergence, flow.convergence);
    assert_eq!(flow.history[0].convergence, flow.convergence);
    assert_eq!(flow.can_converge(), None);
    let mut reopened = FlowRunner::new(lab.base.join("other"));
    reopened.open_record(&record, Instant::now());
    assert_eq!(reopened.convergence, flow.convergence);
}

#[test]
fn parallel_steps_are_joined_in_the_branch() {
    let lab = Lab::on_feature();
    let flow = lab.converge(&plan(&[("1", true, &[]), ("2", true, &[])]), OWN_FILE);
    let (branch, tip, files) = converged(&flow);
    assert_eq!((branch, files), ("feat/foo", 2));
    assert_eq!(lab.tip("feat/foo"), tip);
    for id in ["1", "2"] {
        lab.git(&["merge-base", "--is-ancestor", commit(&flow, id), tip]);
        assert_eq!(lab.read(&format!("{id}.txt")), format!("{id}\n"));
    }
    assert_eq!(lab.git(&["status", "--porcelain"]), "");
    lab.assert_no_leftovers();
}

#[test]
fn parallel_steps_are_joined_even_if_the_person_only_allows_fast_forwards() {
    let lab = Lab::on_feature();
    lab.git(&["config", "merge.ff", "only"]);
    let nodes = plan(&[
        ("1", true, &[]),
        ("2", true, &[]),
        ("both", false, &["1", "2"]),
    ]);
    let script = format!("[ \"$ORBIT_SUBTASK_ID\" = both ] || {OWN_FILE}");
    let flow = lab.converge(&nodes, &script);
    assert_eq!(converged(&flow).2, 2);
    lab.assert_no_leftovers();
}

#[test]
fn chained_steps_reach_the_branch_without_repeated_commits() {
    let lab = Lab::on_feature();
    let nodes = plan(&[
        ("1", true, &[]),
        ("2", true, &["1"]),
        ("3", true, &["2"]),
        ("look", false, &["3"]),
    ]);
    let script = format!("[ \"$ORBIT_SUBTASK_ID\" = look ] || {OWN_FILE}");
    let flow = lab.converge(&nodes, &script);
    assert_eq!(converged(&flow), ("feat/foo", commit(&flow, "3"), 3));
    let subjects = lab.git(&["log", "--format=%s", "main..feat/foo"]);
    assert_eq!(subjects, "Step 3\nStep 2\nStep 1");
    lab.assert_no_leftovers();
}

#[test]
fn uncommitted_changes_are_never_touched_and_only_block_the_same_files() {
    let lab = Lab::on_feature();
    // One tracked file the run changes and one new file it creates too.
    let script = "echo agent > shared.txt; echo agent > new.txt; echo agent > other.txt";
    let mut flow = lab.start_with(&plan(&[("1", true, &[])]), script, converging);
    lab.write("shared.txt", "person\n");
    lab.write("new.txt", "draft\n");
    finish(&mut flow);
    let before = lab.tip("main");
    let step = commit(&flow, "1").to_string();
    let kept = format!("orbit/flow-{}", flow.run_id());
    let (branch, reason, files) = stuck(&flow);
    assert_eq!(branch, Some(kept.as_str()));
    assert!(reason.contains("uncommitted changes"), "{reason}");
    assert_eq!(files, ["new.txt", "shared.txt"]);
    assert_eq!(lab.tip(&kept), step);
    assert_eq!(lab.tip("feat/foo"), before);
    assert_eq!(lab.read("shared.txt"), "person\n");
    assert_eq!(lab.read("new.txt"), "draft\n");
    assert!(!lab.repo.join("other.txt").exists());
    assert!(lab.worktree(&flow, "1").exists());
    let summary = flow.summary.as_deref().unwrap();
    assert!(summary.contains(&kept) && summary.contains("shared.txt"));

    // Out of the way, another try works and keeps an unrelated change where it is.
    assert_eq!(flow.can_converge(), Some("feat/foo"));
    lab.git(&["checkout", "-q", "--", "shared.txt"]);
    std::fs::remove_file(lab.repo.join("new.txt")).unwrap();
    lab.write(".gitignore", ".env\nmine\n");
    flow.retry_converge();
    assert!(flow.is_converging());
    finish(&mut flow);
    assert_eq!(converged(&flow), ("feat/foo", step.as_str(), 3));
    assert_eq!(lab.read("shared.txt"), "agent\n");
    assert_eq!(lab.read(".gitignore"), ".env\nmine\n");
    assert_eq!(lab.git(&["status", "--porcelain"]), "M .gitignore");
    assert_eq!(flow.history.len(), 1);
    lab.assert_no_leftovers();
}

#[test]
fn an_ignored_file_in_the_way_is_not_overwritten() {
    let lab = Lab::on_feature();
    let script = "printf 'nothing\\n' > .gitignore; echo agent > .env.sample; mkdir -p d; echo agent > d/x.log";
    lab.write(".gitignore", ".env\n*.log\n");
    lab.git(&["commit", "-qam", "ignore"]);
    std::fs::create_dir(lab.repo.join("d")).unwrap();
    lab.write("d/x.log", "person\n");
    let before = lab.tip("feat/foo");
    let flow = lab.converge(&plan(&[("1", true, &[])]), script);
    assert_eq!(outcome(&flow, "1").files.len(), 3);
    assert!(stuck(&flow).0.is_some());
    assert_eq!(lab.read("d/x.log"), "person\n");
    assert_eq!(lab.tip("feat/foo"), before);
    assert_eq!(lab.git(&["status", "--porcelain"]), "");
}

#[test]
fn steps_that_conflict_leave_the_branch_alone() {
    let lab = Lab::on_feature();
    let script = r#"echo "$ORBIT_SUBTASK_ID" > shared.txt"#;
    let mut flow = lab.converge(&plan(&[("1", true, &[]), ("2", true, &[])]), script);
    let (kept, _, files) = stuck(&flow);
    assert_eq!((kept, files), (None, &["shared.txt".to_string()][..]));
    assert_eq!(lab.tip("feat/foo"), lab.tip("main"));
    assert_eq!(lab.git(&["status", "--porcelain"]), "");
    let own = |id: &str| format!("orbit/{}/{id}", flow.run_id());
    assert_eq!(lab.orbit_branches(), format!("{}\n{}", own("1"), own("2")));
    assert!(flow.summary.as_deref().unwrap().contains(&own("2")));

    // Opened from the history, the run still names the branches that exist.
    let mut reopened = FlowRunner::new(lab.base.join("other"));
    // Twice, because the first id of two runners is the same within a second.
    for _ in 0..2 {
        reopened.open_record(&flow.to_record().unwrap(), Instant::now());
    }
    assert_ne!(reopened.run_id(), flow.run_id());
    let text = reopened.convergence_text().unwrap();
    assert!(
        text.contains(&own("1")) && text.contains(&own("2")),
        "{text}"
    );

    // Merged by hand, the next try only cleans up.
    lab.git(&["merge", "-q", "--no-edit", &own("1")]);
    lab.git(&["merge", "-q", "--no-edit", "-X", "ours", &own("2")]);
    let tip = lab.tip("feat/foo");
    flow.retry_converge();
    finish(&mut flow);
    assert_eq!(converged(&flow), ("feat/foo", tip.as_str(), 0));
    lab.assert_no_leftovers();
}

#[test]
fn commits_made_during_the_run_are_merged_or_reported() {
    let nodes = plan(&[("1", true, &[])]);
    let script =
        "echo agent > shared.txt; touch ../ready; while [ ! -e ../go ]; do sleep 0.02; done";
    for conflict in [false, true] {
        let lab = Lab::on_feature();
        let script = script.replace("../", &format!("{}/", lab.base.display()));
        let mut flow = lab.start_with(&nodes, &script, converging);
        wait_for(&mut flow, &lab.base.join("ready"));
        let file = if conflict { "shared.txt" } else { "person.txt" };
        lab.write(file, "person\n");
        lab.git(&["add", "."]);
        lab.git(&["commit", "-qm", "person"]);
        let mine = lab.tip("feat/foo");
        lab.write("../go", "");
        finish(&mut flow);
        assert_eq!(lab.git(&["status", "--porcelain"]), "");
        assert!(!lab.repo.join(".git/MERGE_HEAD").exists());
        if !conflict {
            let (_, tip, files) = converged(&flow);
            assert_eq!((lab.tip("feat/foo").as_str(), files), (tip, 1));
            assert_eq!(lab.git(&["rev-parse", "feat/foo^1"]), mine);
            let subject = lab.git(&["log", "-1", "--format=%s"]);
            assert_eq!(
                subject,
                format!("Merge Orbit Flow {} into feat/foo", flow.run_id())
            );
            lab.assert_no_leftovers();
            continue;
        }
        let (kept, _, files) = stuck(&flow);
        assert_eq!(files, ["shared.txt"]);
        assert_eq!(lab.tip("feat/foo"), mine);
        assert_eq!(lab.read("shared.txt"), "person\n");
        // Solved in the kept branch, the retry takes it from there.
        let kept = kept.unwrap().to_string();
        lab.git(&["switch", "-q", &kept]);
        lab.git(&["merge", "-q", "--no-edit", "-X", "ours", "feat/foo"]);
        lab.git(&["switch", "-q", "feat/foo"]);
        flow.retry_converge();
        finish(&mut flow);
        converged(&flow);
        assert_eq!(lab.read("shared.txt"), "agent\n");
        lab.assert_no_leftovers();
    }
}

/// Drive `flow` until `file` exists.
fn wait_for(flow: &mut FlowRunner, file: &Path) {
    let started = Instant::now();
    while !file.exists() {
        assert!(started.elapsed() < Duration::from_secs(30), "timed out");
        std::thread::sleep(Duration::from_millis(5));
        flow.poll(Instant::now());
    }
}

#[test]
fn a_branch_checked_out_during_the_run_is_not_touched() {
    let lab = Lab::on_feature();
    // Step 2 only starts after the switch, and still belongs to the branch of the run.
    let nodes = plan(&[("1", true, &[]), ("wait", false, &["1"]), ("2", true, &[])]);
    let script = format!(
        r#"if [ "$ORBIT_SUBTASK_ID" = 1 ]; then touch {0}/ready
           while [ ! -e {0}/go ]; do sleep 0.02; done; fi
           [ "$ORBIT_SUBTASK_ID" = wait ] || {OWN_FILE}"#,
        lab.base.display()
    );
    let mut flow = lab.start_with(&nodes, &script, |cfg| {
        let mut cfg = converging(cfg);
        cfg.limits.max_parallel = Some(1);
        cfg
    });
    wait_for(&mut flow, &lab.base.join("ready"));
    lab.git(&["switch", "-qc", "other", "main"]);
    lab.git(&["commit", "-q", "--allow-empty", "-m", "other work"]);
    lab.write("shared.txt", "person\n");
    let other = lab.tip("other");
    lab.write("../go", "");
    finish(&mut flow);
    let (branch, tip, files) = converged(&flow);
    assert_eq!((branch, files), ("feat/foo", 2));
    assert_eq!(lab.tip("feat/foo"), tip);
    assert_eq!(lab.tip("other"), other);
    assert_eq!(lab.git(&["symbolic-ref", "--short", "HEAD"]), "other");
    assert_eq!(lab.git(&["status", "--porcelain"]), "M shared.txt");
    assert!(!lab.repo.join("1.txt").exists());
    let log = lab.git(&["log", "--format=%s", "feat/foo"]);
    assert!(!log.contains("other work"), "{log}");
    lab.assert_no_leftovers();
}

/// Git asks the file monitor for changes while it lists them, so a script in its place acts at
/// the moment between the first look at the branch and the merge.
#[cfg(unix)]
#[test]
fn leaving_the_branch_while_its_changes_are_listed_never_moves_another_one() {
    use std::os::unix::fs::PermissionsExt;
    for detach in [false, true] {
        let lab = Lab::on_feature();
        let base = lab.base.display();
        let script = format!(
            "{OWN_FILE}; touch {base}/ready; while [ ! -e {base}/go ]; do sleep 0.02; done"
        );
        let mut flow = lab.start_with(&plan(&[("1", true, &[])]), &script, converging);
        wait_for(&mut flow, &lab.base.join("ready"));
        let leave = if detach {
            "git update-ref --no-deref HEAD main && git checkout -q --detach"
        } else {
            "git symbolic-ref HEAD refs/heads/main"
        };
        // Only once, and only in the person's checkout. Failing makes git look by itself.
        let monitor = lab.base.join("monitor");
        let text = format!(
            "#!/bin/sh\nif [ -d .git ] && [ ! -e {base}/left ]; then\ntouch {base}/left\n{leave}\nfi\nexit 1\n"
        );
        std::fs::write(&monitor, text).unwrap();
        std::fs::set_permissions(&monitor, std::fs::Permissions::from_mode(0o755)).unwrap();
        let start = lab.tip("main");
        lab.git(&["config", "core.fsmonitor", monitor.to_str().unwrap()]);
        lab.write("../go", "");
        finish(&mut flow);
        assert!(lab.base.join("left").exists(), "the branch was left");
        lab.git(&["config", "--unset", "core.fsmonitor"]);

        assert_eq!(lab.tip("main"), start);
        assert_eq!(lab.git(&["rev-parse", "HEAD"]), start);
        assert_eq!(lab.git(&["status", "--porcelain"]), "");
        let step = commit(&flow, "1");
        if detach {
            assert_eq!(lab.tip("feat/foo"), start);
            assert_eq!(lab.tip(stuck(&flow).0.unwrap()), step);
        } else {
            assert_eq!(converged(&flow), ("feat/foo", step, 1));
            assert_eq!(lab.tip("feat/foo"), step);
        }
    }
}

#[test]
fn a_branch_open_in_another_worktree_and_a_detached_start_keep_the_work_aside() {
    let nodes = plan(&[("1", true, &[])]);
    let lab = Lab::on_feature();
    let script = format!(
        "{OWN_FILE}; touch {0}/ready; while [ ! -e {0}/go ]; do sleep 0.02; done",
        lab.base.display()
    );
    let mut flow = lab.start_with(&nodes, &script, converging);
    wait_for(&mut flow, &lab.base.join("ready"));
    lab.git(&["switch", "-q", "main"]);
    let elsewhere = lab.base.join("elsewhere");
    let folder = elsewhere.to_str().unwrap();
    lab.git(&["worktree", "add", "-q", folder, "feat/foo"]);
    lab.write("../go", "");
    finish(&mut flow);
    assert!(stuck(&flow).1.contains("another worktree"));
    assert_eq!(lab.tip("feat/foo"), lab.tip("main"));
    assert_eq!(lab.git_in(&elsewhere, &["status", "--porcelain"]), "");

    let lab = Lab::new();
    lab.git(&["switch", "-q", "--detach"]);
    let head = lab.git(&["rev-parse", "HEAD"]);
    let flow = lab.converge(&nodes, OWN_FILE);
    let kept = stuck(&flow).0.unwrap();
    assert_eq!(lab.tip(kept), commit(&flow, "1"));
    assert_eq!(lab.git(&["rev-parse", "HEAD"]), head);
    assert_eq!(flow.can_converge(), None, "there is no branch to go to");
}

#[test]
fn a_run_that_failed_or_was_stopped_is_not_merged() {
    let nodes = plan(&[("1", true, &[]), ("2", true, &["1"])]);
    for stop in [false, true] {
        let lab = Lab::on_feature();
        let end = if stop {
            format!("touch {}/ready; sleep 20", lab.base.display())
        } else {
            "exit 1".into()
        };
        let script = format!("[ \"$ORBIT_SUBTASK_ID\" = 1 ] || {{ {end}; }}; {OWN_FILE}");
        let mut flow = lab.start_with(&nodes, &script, converging);
        if stop {
            wait_for(&mut flow, &lab.base.join("ready"));
            flow.stop();
            assert_eq!(flow.phase, Phase::Stopped);
        } else {
            finish(&mut flow);
        }
        assert_eq!(flow.convergence, None);
        assert_eq!(flow.can_converge(), None);
        assert_eq!(lab.tip("feat/foo"), lab.tip("main"));
        assert_eq!(lab.git(&["status", "--porcelain"]), "");
        let own = format!("orbit/{}/1", flow.run_id());
        assert_eq!(lab.tip(&own), commit(&flow, "1"));
        let summary = flow.summary.as_deref().unwrap();
        assert!(summary.contains("Not merged into feat/foo"), "{summary}");
        assert!(summary.contains(&own));
    }
}

#[test]
fn a_review_that_still_asks_for_changes_waits_for_the_person() {
    let lab = Lab::on_feature();
    let script = format!(
        r#"if [ "$ORBIT_SUBTASK_ID" = review ]; then
             echo '<node_outcome>{{"summary":"no","verdict":"changes_requested"}}</node_outcome>'
           else {OWN_FILE}; fi"#
    );
    let mut flow = lab.converge(
        &plan(&[("1", true, &[]), ("review", false, &["1"])]),
        &script,
    );
    assert_eq!(flow.convergence, None);
    assert_eq!(lab.tip("feat/foo"), lab.tip("main"));
    assert!(flow.summary.as_deref().unwrap().contains("a review still"));
    assert_eq!(flow.can_converge(), Some("feat/foo"));
    flow.retry_converge();
    finish(&mut flow);
    assert_eq!(lab.tip("feat/foo"), commit(&flow, "1"));
}

#[test]
fn a_rerun_after_the_merge_builds_on_the_branch() {
    let lab = Lab::on_feature();
    let script = r#"echo again >> "$ORBIT_SUBTASK_ID.txt""#;
    let nodes = plan(&[("1", true, &[]), ("2", true, &[])]);
    let mut flow = lab.converge(&nodes, script);
    converged(&flow);
    flow.rerun_node("1");
    assert_eq!(flow.convergence, None);
    finish(&mut flow);
    assert_eq!(converged(&flow).2, 1);
    assert_eq!(lab.read("1.txt"), "again\nagain\n");
    assert_eq!(lab.read("2.txt"), "again\n");
    lab.assert_no_leftovers();
    // The whole plan again, in the branch that is checked out now.
    lab.git(&["switch", "-qc", "next"]);
    let before = lab.tip("feat/foo");
    flow.rerun();
    finish(&mut flow);
    assert_eq!(converged(&flow).0, "next");
    assert_eq!(lab.tip("feat/foo"), before);
    assert_eq!(lab.read("2.txt"), "again\nagain\n");
}

#[test]
fn a_split_request_reaches_a_clean_branch_and_waits_on_a_dirty_one() {
    let nodes = plan(&[("1", true, &[]), ("2", true, &[])]);
    for dirty in [false, true] {
        let lab = Lab::on_feature();
        if dirty {
            lab.write("shared.txt", "person\n");
        }
        let script = format!("[ \"$ORBIT_SUBTASK_ID\" = final ] || {OWN_FILE}");
        let mut flow = lab.start_with(&nodes, &script, |cfg| converging(auto(cfg)));
        finish(&mut flow);
        if dirty {
            // Orbit does not commit the person's own work; the changes wait to be brought.
            assert_eq!(flow.convergence, None);
            assert_eq!(flow.can_converge(), None);
            assert_eq!(lab.tip("feat/foo"), lab.tip("main"));
            assert_eq!(lab.read("shared.txt"), "person\n");
            assert_eq!(flow.auto_result().unwrap().files, 2);
        } else {
            assert_eq!(converged(&flow).2, 2);
            assert_eq!(lab.read("2.txt"), "2\n");
            assert!(flow.auto_result().is_none(), "nothing left to bring");
            lab.assert_no_leftovers();
        }
    }
}

#[test]
fn bringing_the_changes_keeps_the_commits_a_person_added_to_the_branches_of_the_run() {
    let nodes = plan(&[("1", true, &[]), ("2", false, &["1"])]);
    for added in [false, true] {
        let lab = Lab::on_feature();
        let script = format!(
            r#"[ "$ORBIT_SUBTASK_ID" = 1 ] || exit 0
               echo agent > shared.txt; touch {0}/ready
               while [ ! -e {0}/go ]; do sleep 0.02; done"#,
            lab.base.display()
        );
        let mut flow = lab.start_with(&nodes, &script, |cfg| converging(auto(cfg)));
        wait_for(&mut flow, &lab.base.join("ready"));
        lab.write("shared.txt", "person\n");
        lab.write("../go", "");
        finish(&mut flow);
        let kept = stuck(&flow).0.unwrap().to_string();
        let own = format!("orbit/{}/1", flow.run_id());
        lab.git(&["restore", "shared.txt"]);
        if added {
            lab.git(&["switch", "-q", &kept]);
            lab.git(&["commit", "-q", "--allow-empty", "-m", "solved"]);
            lab.git(&["switch", "-q", "feat/foo"]);
            let step = lab.worktree(&flow, "1");
            lab.git_in(&step, &["commit", "-q", "--allow-empty", "-m", "more"]);
        }

        let session = orbit_core::SessionId::new_v4();
        let result = flow.auto_result().unwrap();
        let brought = result
            .bring(&lab.base.join("undo"), session, "Claude", "task")
            .unwrap();
        assert_eq!((brought.files, brought.left.len()), (1, 0));
        assert_eq!(lab.read("shared.txt"), "agent\n");
        if added {
            let subject = |branch: &str| lab.git(&["log", "-1", "--format=%s", branch]);
            assert_eq!(subject(&kept), "solved");
            assert_eq!(subject(&own), "more");
        } else {
            lab.assert_no_leftovers();
        }
    }
}
