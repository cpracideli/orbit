use super::*;
use serde_json::json;

fn app() -> OrbitApp {
    let dir = std::env::temp_dir().join(format!("orbit-flow-stream-{}", uuid::Uuid::new_v4()));
    let mut app = OrbitApp::with_storage(OrbitStorage::new(dir)).0;
    app.orchestrator.history.clear();
    app
}

/// A run as an older version saved it: no mode, no usage.
fn run(id: &str, task: &str, state: &str) -> OrchestratorRunRecord {
    serde_json::from_value(json!({
        "id": id,
        "task": task,
        "provider": "claude",
        "started_at": "2026-12-30T10:00:00Z",
        "finished_at": "2026-12-30T10:02:05Z",
        "summary": format!("Summary of {id}"),
        "subtasks": [
            step("a", "Write the parser", state, "src/parser.rs", 10, 2),
            step("b", "Test the parser", "done", "tests/parser.rs", 5, 0),
        ],
    }))
    .unwrap()
}

fn step(id: &str, title: &str, state: &str, file: &str, add: u32, del: u32) -> serde_json::Value {
    json!({
        "id": id,
        "title": title,
        "tier": "medium",
        "model": "claude-sonnet-5",
        "state": state,
        "outcome": {
            "summary": "",
            "files": [{ "path": file, "additions": add, "deletions": del }],
        },
    })
}

fn with_runs(count: usize) -> OrbitApp {
    let mut app = app();
    // Newest first, as in the storage.
    app.orchestrator.history = (0..count)
        .map(|n| {
            let state = if n % 2 == 1 { "failed" } else { "done" };
            run(&format!("r{n}"), &format!("Task {n}"), state)
        })
        .collect();
    app.sync_flow_stream();
    app
}

fn shown(app: &OrbitApp) -> Vec<&str> {
    app.flow_matches().map(|r| r.id.as_str()).collect()
}

#[test]
fn search_reads_the_request_steps_files_and_summary() {
    let rec = run("r1", "Fix the Login page", "done");
    for query in ["login", "write the", "src/parser", "summary of r1"] {
        assert!(mentions(&rec, query), "{query}");
    }
    assert!(!mentions(&rec, "billing"));
}

#[test]
fn the_filter_keeps_only_failed_runs() {
    let mut app = with_runs(4);
    let _ = app.handle_flow_stream(Msg::FailedOnly(true));
    assert_eq!(shown(&app), ["r1", "r3"]);
    let _ = app.handle_flow_stream(Msg::Search(" TASK 3 ".into()));
    assert_eq!(shown(&app), ["r3"]);
    let _ = app.handle_flow_stream(Msg::FailedOnly(false));
    let _ = app.handle_flow_stream(Msg::Search(String::new()));
    assert_eq!(shown(&app).len(), 4);
}

#[test]
fn what_a_run_did_not_record_is_left_out() {
    let mut rec = run("r1", "Task", "done");
    assert_eq!(rec.known_mode(), None);
    let text = facts(&rec, stored_duration(&rec));
    assert!(text.starts_with("2/2 "), "{text}");
    assert!(!text.contains('$'), "{text}");
    assert!(stored_duration(&rec).is_some());

    rec.finished_at = None;
    assert_eq!(stored_duration(&rec), None);
    rec.usage =
        serde_json::from_value(json!({ "input_tokens": 1, "output_tokens": 1, "cost_usd": 0.42 }))
            .unwrap();
    assert!(facts(&rec, None).contains("0.42"));
}

#[test]
fn files_add_up_over_the_steps_that_finished() {
    let mut rec = run("r1", "Task", "done");
    let shared = rec.subtasks[0].outcome.clone();
    rec.subtasks[1].outcome = shared;
    let files = changed_files(&rec);
    assert_eq!(files.len(), 1);
    assert_eq!((files[0].additions, files[0].deletions), (20, 4));
    assert_eq!(files[0].step, "b");

    let failed = run("r2", "Task", "failed");
    let paths: Vec<_> = changed_files(&failed).into_iter().map(|f| f.path).collect();
    assert_eq!(paths, ["tests/parser.rs"]);
}

#[test]
fn the_ending_tells_where_the_work_went() {
    let t = app().active_tokens;
    let mut rec = run("r1", "Task", "done");
    assert_eq!(ending(&rec, &t).0, SubtaskState::Done);
    let done = ending(&rec, &t).2;

    rec.convergence = Some(ConvergenceStatus::Converged {
        branch: "main".into(),
        commit: "abc".into(),
        files: 2,
    });
    assert!(ending(&rec, &t).2.contains("main"));
    assert_ne!(ending(&rec, &t).2, done);

    rec.convergence = Some(ConvergenceStatus::NeedsAttention {
        branch: Some("main".into()),
        kept_branch: Some("orbit/kept".into()),
        reason: "conflict".into(),
        files: Vec::new(),
    });
    assert_eq!(ending(&rec, &t).0, SubtaskState::Attention);
    let note = kept_note(rec.convergence.as_ref().unwrap()).unwrap();
    assert!(note.contains("orbit/kept") && note.contains("conflict"));

    rec.stopped = true;
    assert_eq!(ending(&rec, &t).0, SubtaskState::Skipped);
    assert_eq!(
        ending(&run("r2", "T", "failed"), &t).0,
        SubtaskState::Failed
    );
}

#[test]
fn days_are_named_from_today() {
    let day = |d| NaiveDate::from_ymd_opt(2026, 12, d).unwrap();
    assert_eq!(day_label(day(31), day(31)), from_english("Today"));
    assert_eq!(day_label(day(30), day(31)), from_english("Yesterday"));
    assert_eq!(day_label(day(29), day(31)), "2026-12-29");
}

#[test]
fn the_offset_counts_from_the_end() {
    assert_eq!(offset_from_end(1000.0, 400.0, 0.0), 600.0);
    assert_eq!(offset_from_end(1000.0, 400.0, 600.0), 0.0);
    // The content got shorter than the place to keep, or fits whole.
    assert_eq!(offset_from_end(1000.0, 400.0, 900.0), 0.0);
    assert_eq!(offset_from_end(300.0, 400.0, 50.0), 0.0);
}

#[test]
fn the_way_back_shows_only_while_the_latest_run_is_out_of_sight() {
    assert!(below_view(900.0, 600.0));
    assert!(below_view(590.0, 600.0));
    // A tall card that starts in view is seen, however far its end is.
    assert!(!below_view(300.0, 600.0));

    let mut app = with_runs(3);
    assert!(app.view_flow_jump().is_none());
    let _ = app.handle_flow_stream(Msg::LatestHidden(true));
    assert!(app.view_flow_jump().is_some());

    // Going to the end counts before the list reports it.
    app.flow_stream.scroll = (0.0, 900.0);
    let _ = app.handle_flow_stream(Msg::FailedOnly(true));
    assert!(app.view_flow_jump().is_none());
    assert_eq!(app.flow_stream.scroll.1, 0.0);
}

#[test]
fn graphs_are_built_only_for_open_runs() {
    let mut app = with_runs(30);
    assert!(app.flow_stream.past.is_empty());
    assert_eq!(app.flow_stream.summaries.len(), PAGE);

    let _ = app.handle_flow_stream(Msg::ToggleAt("r2".into(), 0.0));
    assert_eq!(app.flow_stream.past.len(), 1);
    let _ = app.handle_flow_stream(Msg::ToggleAt("r2".into(), 0.0));
    assert!(app.flow_stream.past.is_empty());

    // Every run on the page, not every run on record.
    let _ = app.handle_flow_stream(Msg::ExpandAll(true));
    assert_eq!(app.flow_stream.past.len(), PAGE);
    let _ = app.handle_flow_stream(Msg::ExpandAll(false));
    assert!(app.flow_stream.past.is_empty());

    let _ = app.handle_flow_stream(Msg::Earlier);
    assert_eq!(app.flow_stream.summaries.len(), 30);
}

#[test]
fn a_past_step_opens_in_the_inspector_without_touching_the_live_run() {
    let mut app = with_runs(3);
    let _ = app.handle_flow_stream(Msg::Select("r1".into(), "a".into()));
    let (id, state) = app.flow_stream.past_step().expect("a past step");
    assert_eq!((id, state.selected.as_deref()), ("r1", Some("a")));
    assert!(state.is_viewing());
    assert_eq!(app.orchestrator.selected, None);
    assert_eq!(app.orchestrator.phase, Phase::Idle);
    assert!(!app.orchestrator.is_viewing());
    assert!(app.flow_stream.drawer_open);

    // Another run takes its place and the first one is dropped.
    let _ = app.handle_flow_stream(Msg::Select("r2".into(), "b".into()));
    assert_eq!(app.flow_stream.past.len(), 1);
}

#[test]
fn opening_an_old_run_loads_its_page_and_clears_the_search() {
    let mut app = with_runs(50);
    let _ = app.handle_flow_stream(Msg::Search("nothing like it".into()));
    let _ = app.open_flow_run("r45");
    assert!(app.flow_stream.query.is_empty());
    assert_eq!(app.flow_page(), 3 * PAGE);
    assert!(app.flow_stream.open.contains("r45"));
    let _ = app.open_flow_run("gone");
    assert!(!app.flow_stream.open.contains("gone"));
}

#[test]
fn the_inspector_does_not_move_the_conversation_in_the_tree() {
    use iced::advanced::widget::{tree::Tag, Tree};
    fn shape(tree: &Tree, tags: &mut Vec<Tag>) {
        tags.push(tree.tag);
        tree.children.iter().for_each(|child| shape(child, tags));
    }
    let conversation = |app: &OrbitApp| {
        let tree = Tree::new(app.view_flow_tab());
        let mut tags = Vec::new();
        // Tab, row beside the inspector, column of the conversation, list above the composer.
        shape(&tree.children[0].children[0].children[2], &mut tags);
        tags.truncate(4);
        tags
    };
    let mut app = with_runs(3);
    app.window_size = iced::Size::new(840.0, 520.0);
    let closed = conversation(&app);
    assert!(closed.iter().any(|tag| *tag != Tag::stateless()));
    let _ = app.handle_flow_stream(Msg::ToggleInspector);
    assert!(app.flow_stream.drawer_open);
    assert!(conversation(&app) == closed);
    app.window_size = iced::Size::new(1600.0, 960.0);
    assert!(app.flow_inspector_fits());
    assert!(conversation(&app) == closed);
}

#[test]
fn the_screen_is_drawn_wide_and_narrow() {
    let mut app = with_runs(3);
    app.window_size = iced::Size::new(1280.0, 800.0);
    let _ = app.handle_flow_stream(Msg::ExpandAll(true));
    let _ = app.view_flow_tab();
    app.window_size = iced::Size::new(840.0, 520.0);
    let _ = app.handle_flow_stream(Msg::Select("r0".into(), "a".into()));
    let _ = app.view_flow_tab();
}

#[test]
fn a_step_that_runs_again_does_not_keep_the_old_patch() {
    let mut app = with_runs(2);
    let commit = |app: &mut OrbitApp, commit: &str| {
        let outcome = app.orchestrator.history[0].subtasks[0].outcome.as_mut();
        outcome.unwrap().commit = Some(commit.into());
        app.flow_stream.past.clear();
        app.sync_flow_stream();
    };
    let patch = |text: &str| {
        Ok(NodeDiff {
            commit: None,
            diff: text.into(),
            truncated: false,
        })
    };
    let key: StepKey = ("r0".into(), "a".into());
    let old: DiffKey = (key.clone(), "one".into());
    let new: DiffKey = (key.clone(), "two".into());

    commit(&mut app, "one");
    let _ = app.handle_flow_stream(Msg::Select("r0".into(), "a".into()));
    assert_eq!(app.flow_stream.diff.as_ref().map(|d| &d.0), Some(&old));
    let _ = app.handle_flow_stream(Msg::Diff(old.clone(), patch("first")));
    assert!(app.flow_stream.diff_of("r0", "a", Some("one")).is_some());

    commit(&mut app, "two");
    // The old patch is not shown for the new commit, even before the new one is asked for.
    assert!(app.flow_stream.diff_of("r0", "a", Some("two")).is_none());
    let _ = app.load_step_diff();
    assert_eq!(app.flow_stream.diff.as_ref().map(|d| &d.0), Some(&new));

    // A late answer for the old commit is dropped.
    let _ = app.handle_flow_stream(Msg::Diff(old, patch("first")));
    assert_eq!(app.flow_stream.diff_of("r0", "a", Some("two")), Some(None));
}

#[test]
fn running_again_waits_for_the_plan_in_review() {
    let mut app = with_runs(1);
    app.orchestrator.phase = Phase::Review;
    app.orchestrator.task_input = "a draft".into();
    let _ = app.handle_flow_stream(Msg::RunAgain("r0".into()));
    assert_eq!(app.orchestrator.task_input, "a draft");
}

#[test]
fn the_jump_names_where_it_goes() {
    let mut app = with_runs(3);
    assert_eq!(app.flow_jump_name(), from_english("Jump to latest run"));
    let _ = app.handle_flow_stream(Msg::Search("task 1".into()));
    assert_eq!(app.flow_jump_name(), from_english("Jump to last match"));
}

#[test]
fn the_jump_does_not_promise_an_active_run_the_filter_hides() {
    let mut app = with_runs(3);
    app.orchestrator.phase = Phase::Running;
    app.orchestrator.task = "Rename the module".into();
    assert_eq!(app.flow_jump_name(), from_english("Jump to active run"));

    let _ = app.handle_flow_stream(Msg::Search("task 1".into()));
    assert!(!app.live_shown());
    assert_eq!(app.flow_jump_name(), from_english("Jump to last match"));

    // The search finds the active run too.
    let _ = app.handle_flow_stream(Msg::Search("rename".into()));
    assert_eq!(app.flow_jump_name(), from_english("Jump to active run"));

    // A run that is still going did not fail.
    let _ = app.handle_flow_stream(Msg::Search(String::new()));
    let _ = app.handle_flow_stream(Msg::FailedOnly(true));
    assert_eq!(app.flow_jump_name(), from_english("Jump to last match"));
}

#[test]
fn the_queue_and_the_merge_row_count_as_a_change_of_height() {
    let mut app = with_runs(3);
    let _ = app.note_live_shape();
    assert!(!app.note_live_shape());

    let target = app.active_run_target();
    app.orchestrator.enqueue("next request", target);
    assert!(app.note_live_shape());
    assert!(!app.note_live_shape());

    app.orchestrator.convergence = Some(ConvergenceStatus::Converged {
        branch: "main".into(),
        commit: "abc".into(),
        files: 2,
    });
    assert!(app.note_live_shape());
    assert!(!app.note_live_shape());
}
