use chrono::Days;
use orbit_core::activity_metrics::DayStats;
use orbit_core::agent_race::Races;
use orbit_core::AgentKind;

use super::capture::parse_numstat;
use super::*;

struct Lab {
    dir: PathBuf,
    repo: PathBuf,
}

impl Drop for Lab {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Lab {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("orbit-recorder-{}", SessionId::new_v4()));
        let repo = dir.join("project");
        std::fs::create_dir_all(&repo).unwrap();
        let lab = Self { dir, repo };
        lab.git(&["init", "-q"]);
        lab.git(&["config", "user.name", "Test"]);
        lab.git(&["config", "user.email", "test@example.com"]);
        lab.git(&["config", "commit.gpgsign", "false"]);
        lab.git(&["config", "core.autocrlf", "false"]);
        lab
    }

    fn git(&self, args: &[&str]) -> String {
        let out = git_command(&self.repo).args(args).output().unwrap();
        assert!(out.status.success(), "git {args:?}: {out:?}");
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    fn write(&self, name: &str, content: impl AsRef<[u8]>) {
        std::fs::write(self.repo.join(name), content).unwrap();
    }

    fn commit(&self) -> String {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "-m", "change"]);
        self.git(&["rev-parse", "--short", "HEAD"])
    }

    fn fact(&self, oid: String, amended_from: Option<String>) -> ActivityFact {
        ActivityFact::Commit {
            root: self.repo.clone(),
            oid,
            amended_from,
        }
    }

    /// Writes the file and reports it as an editor save.
    fn save(&self, recorder: &Recorder, name: &str, before: &str, after: &str, day: NaiveDate) {
        self.write(name, after);
        recorder.record_on(
            ActivityFact::EditorSave {
                path: self.repo.join(name),
                folder: None,
                before: before.to_string(),
                after: after.to_string(),
            },
            day,
        );
    }

    fn recorder(&self) -> Recorder {
        Recorder::with_debounce(&self.dir.join("config"), true, Duration::from_secs(60))
    }

    fn file(&self) -> PathBuf {
        self.dir.join("config").join(metrics::FILE_NAME)
    }
}

fn today() -> NaiveDate {
    Local::now().date_naive()
}

fn lines(n: usize) -> String {
    (0..n).map(|i| format!("line {i}\n")).collect()
}

fn on(store: &ActivityStore, day: NaiveDate) -> DayStats {
    let mut total = DayStats::default();
    for ((when, _), stats) in store.days() {
        if when == day {
            total.commits += stats.commits;
            total.turns += stats.turns;
            total.files += stats.files;
            total.added += stats.added;
            total.removed += stats.removed;
            total.generated_lines += stats.generated_lines;
        }
    }
    total
}

#[test]
fn editor_save_then_commit_counts_the_lines_once_across_days() {
    let lab = Lab::new();
    let recorder = lab.recorder();
    let yesterday = today() - Days::new(1);
    lab.save(&recorder, "a.txt", "", &lines(10), yesterday);
    recorder.record(lab.fact(lab.commit(), None));
    let store = recorder.snapshot().unwrap();
    assert_eq!(
        (on(&store, yesterday).added, on(&store, yesterday).commits),
        (10, 0)
    );
    assert_eq!(
        (on(&store, today()).added, on(&store, today()).commits),
        (0, 1)
    );
    assert_eq!(store.projects.values().collect::<Vec<_>>(), ["project"]);
}

#[test]
fn root_commit_and_lines_typed_elsewhere() {
    let lab = Lab::new();
    let recorder = lab.recorder();
    lab.save(&recorder, "a.txt", "", &lines(10), today());
    // Five more lines typed in another editor before the first commit.
    lab.write("a.txt", lines(15));
    recorder.record(lab.fact(lab.commit(), None));
    let day = on(&recorder.snapshot().unwrap(), today());
    assert_eq!((day.added, day.commits, day.files), (15, 1, 1));
}

#[test]
fn partial_staging_keeps_the_rest_for_the_next_commit() {
    let lab = Lab::new();
    let recorder = lab.recorder();
    lab.write("seed", "seed\n");
    lab.commit();
    lab.save(&recorder, "a.txt", "", &lines(10), today());
    lab.write("a.txt", lines(4));
    lab.git(&["add", "a.txt"]);
    lab.write("a.txt", lines(10));
    lab.git(&["commit", "-q", "-m", "part"]);
    recorder.record(lab.fact(lab.git(&["rev-parse", "HEAD"]), None));
    // Waits for the status check before the rest is committed.
    recorder.snapshot().unwrap();
    recorder.record(lab.fact(lab.commit(), None));
    let day = on(&recorder.snapshot().unwrap(), today());
    assert_eq!((day.added, day.commits), (10, 2));
}

#[test]
fn amend_of_a_known_and_an_unknown_commit() {
    let lab = Lab::new();
    let recorder = lab.recorder();
    lab.write("a.txt", lines(3));
    let first = lab.commit();
    recorder.record(lab.fact(first.clone(), None));
    lab.write("a.txt", lines(5));
    lab.git(&["commit", "-q", "-a", "--amend", "--no-edit"]);
    let second = lab.git(&["rev-parse", "HEAD"]);
    recorder.record(lab.fact(second, Some(first)));
    let day = on(&recorder.snapshot().unwrap(), today());
    assert_eq!((day.added, day.commits), (5, 1));

    // A commit made before recording started, then amended.
    let other = Lab::new();
    let recorder = other.recorder();
    other.write("a.txt", lines(100));
    let old = other.commit();
    other.write("a.txt", lines(102));
    other.git(&["commit", "-q", "-a", "--amend", "--no-edit"]);
    recorder.record(other.fact(other.git(&["rev-parse", "HEAD"]), Some(old)));
    let day = on(&recorder.snapshot().unwrap(), today());
    assert_eq!((day.added, day.commits), (2, 0));
}

#[test]
fn binary_huge_generated_and_attribute_marked_files() {
    let lab = Lab::new();
    let recorder = lab.recorder();
    lab.write(".gitattributes", "api.rs linguist-generated\n");
    lab.write("api.rs", lines(7));
    lab.write("Cargo.lock", lines(3));
    lab.write("big.txt", lines(5_001));
    lab.write("logo.bin", [0u8, 1, 2, 0, 255]);
    recorder.record(lab.fact(lab.commit(), None));
    let day = on(&recorder.snapshot().unwrap(), today());
    assert_eq!((day.files, day.added), (5, 1));
    assert_eq!(day.generated_lines, 7 + 3 + 5_001);
}

#[test]
fn merge_commits_are_not_counted() {
    let lab = Lab::new();
    let recorder = lab.recorder();
    lab.write("a.txt", "a\n");
    lab.commit();
    let main = lab.git(&["branch", "--show-current"]);
    lab.git(&["switch", "-q", "-c", "side"]);
    lab.write("b.txt", "b\n");
    lab.commit();
    lab.git(&["switch", "-q", &main]);
    lab.git(&["merge", "-q", "--no-ff", "side", "-m", "merge"]);
    recorder.record(lab.fact(lab.git(&["rev-parse", "HEAD"]), None));
    assert!(recorder.snapshot().unwrap().days().is_empty());
}

#[test]
fn turns_add_up_and_worktrees_share_the_project() {
    let lab = Lab::new();
    lab.write("a.txt", "a\n");
    lab.commit();
    let tree = lab.dir.join("tree");
    lab.git(&[
        "worktree",
        "add",
        "-q",
        "-b",
        "side",
        tree.to_str().unwrap(),
    ]);
    let recorder = lab.recorder();
    let session = SessionId::new_v4();
    for cwd in [lab.repo.clone(), tree] {
        recorder.record(ActivityFact::TurnFinished { session, cwd });
    }
    let store = recorder.snapshot().unwrap();
    assert_eq!(store.projects.len(), 1);
    assert_eq!(on(&store, today()).turns, 2);
}

#[test]
fn saves_outside_a_repository_belong_to_the_folder() {
    let lab = Lab::new();
    let recorder = lab.recorder();
    let folder = lab.dir.join("notes");
    std::fs::create_dir_all(folder.join("sub")).unwrap();
    let path = folder.join("sub/a.md");
    std::fs::write(&path, "one\n").unwrap();
    recorder.record(ActivityFact::EditorSave {
        path,
        folder: Some(folder),
        before: String::new(),
        after: "one\n".to_string(),
    });
    let store = recorder.snapshot().unwrap();
    assert_eq!(store.projects.values().collect::<Vec<_>>(), ["notes"]);
    assert_eq!(on(&store, today()).added, 1);
    assert!(store.credits.is_empty());
}

#[test]
fn flush_writes_and_drop_keeps_the_data() {
    let lab = Lab::new();
    let recorder = lab.recorder();
    lab.save(&recorder, "a.txt", "", "a\n", today());
    assert!(recorder.flush());
    assert!(lab.file().exists());
    lab.save(&recorder, "a.txt", "a\n", "a\nb\n", today());
    drop(recorder);
    let store = lab.recorder().snapshot().unwrap();
    assert_eq!(on(&store, today()).added, 2);
}

#[test]
fn debounced_write_happens_on_its_own() {
    let lab = Lab::new();
    let recorder =
        Recorder::with_debounce(&lab.dir.join("config"), true, Duration::from_millis(20));
    lab.save(&recorder, "a.txt", "", "a\n", today());
    let until = Instant::now() + Duration::from_secs(10);
    while !lab.file().exists() && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(lab.file().exists());
}

#[test]
fn reloads_and_merges_when_the_file_changed_on_disk() {
    let lab = Lab::new();
    let first = lab.recorder();
    let second = lab.recorder();
    let session = SessionId::new_v4();
    let turn = || ActivityFact::TurnFinished {
        session,
        cwd: lab.repo.clone(),
    };
    first.record(turn());
    assert!(first.flush());
    second.record(turn());
    assert!(second.flush());
    first.record(turn());
    assert!(first.flush());
    assert_eq!(on(&first.snapshot().unwrap(), today()).turns, 3);
    assert_eq!(on(&lab.recorder().snapshot().unwrap(), today()).turns, 3);

    // Another process already counted the commit and consumed the credit.
    lab.save(&first, "a.txt", "", &lines(4), today());
    assert!(first.flush());
    let oid = lab.commit();
    second.record(lab.fact(oid.clone(), None));
    assert!(second.flush());
    first.record(lab.fact(oid, None));
    assert!(first.flush());
    let day = on(&lab.recorder().snapshot().unwrap(), today());
    assert_eq!((day.added, day.commits), (4, 1));
}

#[test]
fn unreadable_file_is_preserved() {
    let lab = Lab::new();
    std::fs::create_dir_all(lab.dir.join("config")).unwrap();
    std::fs::write(lab.file(), "{broken").unwrap();
    let recorder = lab.recorder();
    // Starting reads nothing: the file is opened by the first fact.
    assert!(recorder.flush());
    assert_eq!(std::fs::read_to_string(lab.file()).unwrap(), "{broken");
    lab.save(&recorder, "a.txt", "", "a\n", today());
    assert!(recorder.flush());
    let bad = lab.dir.join("config").join("activity.json.bad");
    assert_eq!(std::fs::read_to_string(bad).unwrap(), "{broken");
    assert_eq!(on(&recorder.snapshot().unwrap(), today()).added, 1);
}

#[test]
fn frozen_day_facts_are_ignored() {
    let lab = Lab::new();
    let recorder = lab.recorder();
    lab.save(&recorder, "a.txt", "", "a\n", today() - Days::new(15));
    assert!(recorder.snapshot().unwrap().days().is_empty());
}

#[test]
fn clear_erases_the_file_contents() {
    let lab = Lab::new();
    let recorder = lab.recorder();
    lab.save(&recorder, "a.txt", "", "a\n", today());
    assert!(recorder.flush());
    recorder.clear();
    assert!(recorder.snapshot().unwrap().days().is_empty());
    assert!(lab.recorder().snapshot().unwrap().days().is_empty());
}

#[test]
fn disabled_config_records_nothing() {
    let lab = Lab::new();
    let recorder = Recorder::with_debounce(&lab.dir.join("config"), false, Duration::ZERO);
    assert!(!recorder.enabled());
    lab.save(&recorder, "a.txt", "", "a\n", today());
    recorder.record(ActivityFact::TurnFinished {
        session: SessionId::new_v4(),
        cwd: lab.repo.clone(),
    });
    assert!(recorder.flush());
    assert!(!lab.file().exists());

    recorder.set_enabled(true);
    lab.save(&recorder, "b.txt", "", "b\n", today());
    recorder.set_enabled(false);
    lab.save(&recorder, "c.txt", "", "c\n", today());
    assert!(recorder.flush());
    assert_eq!(on(&recorder.snapshot().unwrap(), today()).added, 1);
}

#[test]
fn turns_are_counted_once_per_request() {
    let mut turns = TurnTracker::default();
    let (hooked, plain, shell) = (
        SessionId::new_v4(),
        SessionId::new_v4(),
        SessionId::new_v4(),
    );
    turns.watch(hooked, true);
    turns.watch(plain, false);
    // In a hooked tab, Enter answers questions and opens nothing.
    turns.entered(hooked);
    assert!(!turns.finished(hooked));
    turns.prompt(hooked);
    assert!(turns.finished(hooked));
    assert!(!turns.finished(hooked));
    turns.entered(plain);
    turns.entered(plain);
    assert!(turns.finished(plain));
    assert!(!turns.finished(plain));
    turns.entered(shell);
    assert!(!turns.finished(shell));
    turns.entered(plain);
    turns.forget(plain);
    assert!(!turns.finished(plain));
}

#[test]
fn numstat_with_renames_and_binaries() {
    let files = parse_numstat(b"1\t2\ta.rs\x003\t0\t\x00old.rs\x00new.rs\x00-\t-\tx.png\x00");
    assert_eq!(files.len(), 3);
    assert_eq!((files[0].added, files[0].removed), (1, 2));
    assert_eq!(files[1].old_path.as_deref(), Some("old.rs"));
    assert_eq!(files[1].path, "new.rs");
    assert!(files[2].binary);
}

#[test]
fn an_agent_delta_counts_its_terminal_commit_and_lines_once() {
    let lab = Lab::new();
    lab.write("a.txt", "a\n");
    lab.commit();
    lab.write("b.txt", lines(3));
    let oid = lab.commit();
    let recorder = lab.recorder();
    let delta = ActivityFact::AgentDelta {
        session: SessionId::new_v4(),
        root: lab.repo.clone(),
        files: vec![orbit_core::request_undo::FileChange {
            path: "b.txt".to_string(),
            added: 3,
            removed: 0,
            binary: false,
            too_large: false,
        }],
        commits: vec![oid],
    };
    recorder.record(delta);
    let stats = on(&recorder.snapshot().unwrap(), today());
    assert_eq!((stats.commits, stats.added, stats.files), (1, 3, 1));
}

#[test]
fn transcripts_are_absolute_and_running_totals_count_only_increases() {
    let lab = Lab::new();
    let recorder = lab.recorder();
    let talk = |tokens| ActivityFact::Conversation {
        id: "one".to_string(),
        cwd: lab.repo.clone(),
        days: [(
            today(),
            DayUsage {
                tokens,
                cost_micros: 1,
            },
        )]
        .into(),
    };
    let total = |tokens| ActivityFact::Cumulative {
        id: "two".to_string(),
        cwd: lab.repo.clone(),
        tokens,
        cost_micros: 0,
    };
    for fact in [
        talk(100),
        talk(150),
        talk(40),
        total(500),
        total(530),
        total(530),
    ] {
        recorder.record(fact);
    }
    let store = recorder.snapshot().unwrap();
    let tokens: u64 = store.days().values().map(|stats| stats.tokens).sum();
    assert_eq!(tokens, 180);
}

#[test]
fn a_flow_rerun_replaces_its_node_and_usage_adds_up() {
    let lab = Lab::new();
    let recorder = lab.recorder();
    for additions in [3, 5] {
        recorder.record(ActivityFact::FlowNode {
            run: "run".to_string(),
            node: "n1".to_string(),
            root: lab.repo.clone(),
            files: vec![orbit_core::orchestrator_outcome::FileStat {
                path: "a.txt".to_string(),
                additions,
                deletions: 0,
            }],
        });
        recorder.record(ActivityFact::FlowUsage {
            run: "run".to_string(),
            cwd: lab.repo.clone(),
            tokens: 10,
            cost_micros: 1,
        });
    }
    let store = recorder.snapshot().unwrap();
    let stats = on(&store, today());
    assert_eq!((stats.commits, stats.added, stats.files), (1, 5, 1));
    assert_eq!(store.days().values().map(|s| s.tokens).sum::<u64>(), 20);
}

const TRANSCRIPT: &str = "0b6f3f2e-0000-4000-8000-000000000001";
const DELETED: &str = "0b6f3f2e-0000-4000-8000-000000000002";
const CORRUPT: &str = "0b6f3f2e-0000-4000-8000-000000000003";

fn noon(day: NaiveDate) -> String {
    let at = day.and_hms_opt(12, 0, 0).unwrap();
    at.and_local_timezone(Local)
        .unwrap()
        .with_timezone(&chrono::Utc)
        .to_rfc3339()
}

/// History with three conversations (transcript kept, deleted and corrupt) and one Flow run.
fn history(lab: &Lab, old: NaiveDate, recent: NaiveDate) -> BackfillSources {
    let record = |id: &str, tokens: u64| {
        serde_json::json!({
            "id": id, "tab": SessionId::new_v4(), "project": "work",
            "estimated_usd": 0.5, "tokens": {"input": tokens, "output": 0, "cache_read": 0,
                "cache_creation": 0, "cache_creation_1h": 0},
            "started_at": noon(old), "updated_at": noon(recent),
        })
    };
    let mut records = vec![record(TRANSCRIPT, 999), record(DELETED, 30)];
    records[1]["updated_at"] = noon(old).into();
    records.push(record(CORRUPT, 4));
    records[2]["updated_at"] = noon(old).into();
    let usage_history = lab.dir.join("usage-history.json");
    let text = serde_json::json!({ "records": records }).to_string();
    std::fs::write(&usage_history, text).unwrap();

    let claude = lab.dir.join("claude");
    let folder = claude.join("projects").join("p");
    std::fs::create_dir_all(&folder).unwrap();
    let answer = |id: &str, day: NaiveDate, tokens: u64| {
        serde_json::json!({
            "type": "assistant", "timestamp": noon(day), "cwd": lab.repo,
            "message": {"id": id, "model": "claude-opus-4-5",
                "usage": {"input_tokens": tokens, "output_tokens": 0}},
        })
        .to_string()
    };
    let transcript = [
        answer("before", old - Days::new(1), 1000),
        answer("a", old, 10),
        "{broken".to_string(),
        answer("b", recent, 20),
        String::new(),
    ];
    let path = |id: &str| folder.join(format!("{id}.jsonl"));
    std::fs::write(path(TRANSCRIPT), transcript.join("\n")).unwrap();
    std::fs::write(path(CORRUPT), b"\xff\xfe not json\n{\"usage\"\n").unwrap();

    lab.write("a.txt", lines(3));
    let commit = lab.commit();
    let runs = lab.dir.join("runs");
    std::fs::create_dir_all(&runs).unwrap();
    let node = |id: &str, commit: Option<&str>| {
        serde_json::json!({
            "id": id, "title": "t", "tier": "light", "model": "m", "state": "done",
            "start_ms": 0, "duration_ms": 1000,
            "outcome": {"commit": commit,
                "files": [{"path": "a.txt", "additions": 3, "deletions": 0}]},
        })
    };
    let run = serde_json::json!({
        "id": "run-1", "task": "t", "provider": "claude", "started_at": noon(old),
        "subtasks": [node("1", Some(&commit)), node("2", None),
            node("3", Some("0123456789012345678901234567890123456789"))],
    });
    std::fs::write(runs.join("run-1.json"), run.to_string()).unwrap();
    std::fs::write(runs.join("bad.json"), "{").unwrap();

    BackfillSources {
        usage_history,
        runs,
        claude_dirs: vec![lab.dir.join("missing"), claude],
        tabs: HashMap::new(),
        folders: vec![("work".to_string(), lab.repo.clone())],
    }
}

fn tokens(store: &ActivityStore, day: NaiveDate) -> u64 {
    let days = store.days();
    let of_day = days.iter().filter(|((when, _), _)| *when == day);
    of_day.map(|(_, stats)| stats.tokens).sum()
}

fn run_backfill(recorder: &Recorder, sources: &BackfillSources) -> bool {
    let thread = recorder.backfill(sources.clone()).unwrap();
    thread.join().unwrap()
}

#[test]
fn backfill_imports_transcripts_totals_and_flow_commits_once() {
    let lab = Lab::new();
    let (old, recent) = (today() - Days::new(40), today() - Days::new(3));
    let sources = history(&lab, old, recent);
    let recorder = lab.recorder();
    assert!(run_backfill(&recorder, &sources));
    // Saved at once, without a flush.
    let Loaded::Store(store) = metrics::load(&lab.file()).unwrap() else {
        panic!("not saved");
    };
    // The days of the transcript, plus the totals of the deleted and the corrupt ones.
    assert_eq!(tokens(&store, old), 10 + 30 + 4);
    assert_eq!(tokens(&store, recent), 20);
    assert_eq!(tokens(&store, old - Days::new(1)), 0);
    let flow = on(&store, old);
    assert_eq!((flow.commits, flow.added, flow.files), (1, 3, 1));
    assert_eq!(store.tracked_since, None);
    assert_eq!(store.projects.values().collect::<Vec<_>>(), ["project"]);

    assert!(!run_backfill(&recorder, &sources));
    drop(recorder);
    let restarted = lab.recorder();
    assert!(!run_backfill(&restarted, &sources));
    assert_eq!(restarted.snapshot().unwrap().days(), store.days());
}

#[test]
fn backfill_and_live_recording_share_the_same_sources() {
    let lab = Lab::new();
    let (old, recent) = (today() - Days::new(5), today() - Days::new(3));
    let sources = history(&lab, old, recent);
    let recorder = lab.recorder();
    let live = |tokens| ActivityFact::Conversation {
        id: TRANSCRIPT.to_string(),
        cwd: lab.repo.clone(),
        days: BTreeMap::from([(
            recent,
            DayUsage {
                tokens,
                cost_micros: 1_000_000,
            },
        )]),
    };
    let node = ActivityFact::FlowNode {
        run: "run-1".to_string(),
        node: "1".to_string(),
        root: lab.repo.clone(),
        files: Vec::new(),
    };
    recorder.record(live(25));
    recorder.record_on(node.clone(), old);
    assert!(run_backfill(&recorder, &sources));
    recorder.record(live(26));
    recorder.record_on(node, old);
    let store = recorder.snapshot().unwrap();
    assert_eq!(tokens(&store, recent), 26);
    assert_eq!(on(&store, old).commits, 1);
    // Live recording had already started that day, so undated totals are not trusted.
    assert_eq!(tokens(&store, old), 10);
    assert_eq!(store.tracked_since, Some(old));
}

#[test]
fn clearing_during_or_after_the_backfill_is_final() {
    let lab = Lab::new();
    let (old, recent) = (today() - Days::new(40), today() - Days::new(3));
    let sources = history(&lab, old, recent);
    let recorder = lab.recorder();
    let epoch = recorder.backfill_epoch().unwrap();
    let found = BackfillItem {
        id: "conv:a".to_string(),
        entry: SourceEntry::new(recent, ProjectKey::default()),
        total_of: None,
        name: "project".to_string(),
        parent: None,
    };
    recorder.clear();
    assert_eq!(recorder.apply_backfill(epoch, vec![found]), Some(false));
    assert!(!run_backfill(&recorder, &sources));
    drop(recorder);
    let restarted = lab.recorder();
    assert!(!run_backfill(&restarted, &sources));
    assert!(restarted.snapshot().unwrap().days().is_empty());

    let lab = Lab::new();
    let sources = history(&lab, old, recent);
    let recorder = lab.recorder();
    assert!(run_backfill(&recorder, &sources));
    recorder.clear();
    assert!(!run_backfill(&recorder, &sources));
    assert!(recorder.snapshot().unwrap().days().is_empty());
}

#[test]
fn deleting_the_file_while_running_is_not_undone_by_the_backfill() {
    let lab = Lab::new();
    let (old, recent) = (today() - Days::new(40), today() - Days::new(3));
    let sources = history(&lab, old, recent);
    let recorder = lab.recorder();
    lab.save(&recorder, "b.txt", "", "b\n", today());
    assert!(recorder.flush());
    std::fs::remove_file(lab.file()).unwrap();
    assert!(!run_backfill(&recorder, &sources));
    assert!(recorder.snapshot().unwrap().days().is_empty());
}

#[test]
fn a_disabled_record_is_not_backfilled_and_can_be_later() {
    let lab = Lab::new();
    let (old, recent) = (today() - Days::new(40), today() - Days::new(3));
    let sources = history(&lab, old, recent);
    let recorder = lab.recorder();
    let epoch = recorder.backfill_epoch().unwrap();
    recorder.set_enabled(false);
    assert!(recorder.backfill(sources.clone()).is_none());
    // Turned off while the history was being read.
    assert_eq!(recorder.apply_backfill(epoch, Vec::new()), None);
    assert!(!lab.file().exists());
    recorder.set_enabled(true);
    assert!(run_backfill(&recorder, &sources));
}

fn carry(lab: &Lab, path: &str, added: usize) -> ActivityFact {
    ActivityFact::Carry {
        root: lab.repo.clone(),
        files: vec![orbit_core::request_undo::FileChange {
            path: path.to_string(),
            added,
            removed: 0,
            binary: false,
            too_large: false,
        }],
    }
}

#[test]
fn carried_files_count_nothing_and_their_commit_adds_no_lines() {
    let lab = Lab::new();
    lab.write("a.txt", "a\n");
    lab.commit();
    let recorder = lab.recorder();
    lab.write("brought.txt", lines(4));
    recorder.record(carry(&lab, "brought.txt", 4));
    let store = recorder.snapshot().unwrap();
    assert!(store.days().is_empty(), "a carry adds nothing by itself");

    // Only `brought.txt` was carried: the other file of the commit still counts.
    lab.write("own.txt", lines(2));
    let oid = lab.commit();
    recorder.record(lab.fact(oid, None));
    let stats = on(&recorder.snapshot().unwrap(), today());
    assert_eq!((stats.commits, stats.added, stats.files), (1, 2, 2));
}

#[test]
fn a_partial_bring_then_commit_counts_each_line_once() {
    let lab = Lab::new();
    lab.write("a.txt", "a\n");
    lab.write("clash.txt", "one\n");
    lab.commit();
    let races = Races::new(&lab.dir.join("races"));
    let agents = [AgentKind::Claude, AgentKind::Claude];
    let (race, _) = races.create(&lab.repo, &agents, "task", "").unwrap();
    let runner = &race.runners[0];
    std::fs::write(runner.start_dir.join("new.txt"), lines(3)).unwrap();
    std::fs::write(runner.start_dir.join("clash.txt"), "theirs\n").unwrap();
    // The person changed the same line: that file is not brought.
    lab.write("clash.txt", "mine\n");

    let plan = races.plan(race.id, runner.id).unwrap();
    let report = races.bring(race.id, runner.id, &plan).unwrap();
    let files = races.carried(&race, &report).unwrap();
    let paths: Vec<&str> = files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(paths, ["new.txt"]);

    let recorder = lab.recorder();
    recorder.record(ActivityFact::Carry {
        root: race.root.clone(),
        files,
    });
    let oid = lab.commit();
    recorder.record(lab.fact(oid, None));
    let stats = on(&recorder.snapshot().unwrap(), today());
    // `new.txt` was counted in the runner; only the person's `clash.txt` line is new here.
    assert_eq!((stats.commits, stats.added, stats.removed), (1, 1, 1));
}
