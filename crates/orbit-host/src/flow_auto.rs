//! A Flow that Orbit started by itself for a request sent to an agent: which model runs each
//! task, and what the run leaves for the project. The rules are in [`orbit_core::auto_tasks`].

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::Utc;
use orbit_core::auto_tasks::{route, AutoTasksSettings, NoSplit, Route};
use orbit_core::request_undo::{Snapshot, UndoError, UndoRepo};
use orbit_core::{AgentKind, Plan, SessionId, SubtaskRun, SubtaskState, TaskTier};

use crate::flow_text::{tr, trf};
use crate::flow_worktree;

/// The person is waiting for an answer: past this, the request goes to the agent whole.
pub const PLANNER_TIMEOUT: Duration = Duration::from_secs(4 * 60);

/// Model selection of an automatic run.
#[derive(Debug, Clone)]
pub struct AutoSetup {
    pub settings: AutoTasksSettings,
    /// Provider of the agent the request was sent to, with the person's default model.
    pub default: Route,
    /// Usable providers and the program that runs each.
    pub programs: HashMap<AgentKind, PathBuf>,
    /// Tasks moved to the default model because theirs could not be used.
    on_default: HashSet<String>,
}

impl AutoSetup {
    pub fn new(
        settings: AutoTasksSettings,
        default: Route,
        programs: HashMap<AgentKind, PathBuf>,
    ) -> Self {
        Self {
            settings,
            default,
            programs,
            on_default: HashSet::new(),
        }
    }

    /// Provider and model of the task `id`.
    pub fn route(&self, id: &str, tier: TaskTier) -> Route {
        if self.on_default.contains(id) {
            return self.default.clone();
        }
        let available: Vec<AgentKind> = self.programs.keys().copied().collect();
        route(&self.settings, tier, &self.default, &available)
    }

    /// Move `id` to the default model. False when it already runs there.
    pub(crate) fn fall_back(&mut self, id: &str, tier: TaskTier) -> bool {
        self.route(id, tier) != self.default && self.on_default.insert(id.to_string())
    }
}

/// Why the request was not split, for the log of the run.
pub(crate) fn why_whole(why: &NoSplit) -> String {
    match why {
        NoSplit::OneStep => tr("one agent does this in a single step").to_string(),
        NoSplit::Invalid(err) => err.to_string(),
        NoSplit::TooMany(n) => trf("the plan has too many tasks ({n})", &[("n", n)]),
    }
}

/// Tasks change files in worktrees, which need a repository with a commit.
pub(crate) fn check_plan(plan: Plan, in_repo: bool) -> Result<Plan, String> {
    if !in_repo && plan.subtasks.iter().any(|t| t.changes_code) {
        return Err(tr("not in a git repository").to_string());
    }
    Ok(plan)
}

/// Changes that reached the project.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Brought {
    pub files: usize,
    /// Files left as they are, because the person changed the same lines or they are too large.
    /// The version of the tasks stays in their branches.
    pub left: Vec<String>,
}

/// What the finished tasks changed, still outside the project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutoResult {
    pub cwd: PathBuf,
    pub run_id: String,
    /// Commit the tasks started from.
    pub base: String,
    /// Commits of the finished tasks, in plan order.
    pub commits: Vec<String>,
    /// Files they changed.
    pub files: usize,
    /// Finished tasks, whose worktrees may go once everything is in the project. Work left by a
    /// failed one stays in its branch.
    pub steps: Vec<String>,
}

impl AutoResult {
    pub(crate) fn of(cwd: &Path, run_id: &str, base: &str, runs: &[SubtaskRun]) -> Option<Self> {
        let finished = || runs.iter().filter(|r| r.state == SubtaskState::Done);
        let mut files = HashSet::new();
        let mut commits = Vec::new();
        for run in finished() {
            let Some(outcome) = &run.outcome else {
                continue;
            };
            if let Some(commit) = &outcome.commit {
                commits.push(commit.clone());
                files.extend(outcome.files.iter().map(|f| f.path.as_str()));
            }
        }
        (!commits.is_empty()).then(|| Self {
            cwd: cwd.to_path_buf(),
            run_id: run_id.to_string(),
            base: base.to_string(),
            files: files.len(),
            commits,
            steps: finished().map(|r| r.id.clone()).collect(),
        })
    }

    /// Put the changes in the files of the project, without a commit, joined with what the person
    /// changed meanwhile. It enters the list of requests that can be undone, which `undo_dir`
    /// keeps, as one of `session`. Runs git and blocks.
    ///
    /// Once everything is in the project, the worktrees and branches of the finished
    /// tasks are removed.
    pub fn bring(
        &self,
        undo_dir: &Path,
        session: SessionId,
        agent: &str,
        title: &str,
    ) -> Result<Brought, String> {
        let commit = flow_worktree::join_commits(&self.cwd, &self.run_id, &self.commits)?;
        let files = |commit: &str| -> Result<Snapshot, String> {
            Ok(Snapshot {
                tree: flow_worktree::tree_of(&self.cwd, commit)?,
                at: Utc::now(),
                head: None,
                branch: None,
                large: Default::default(),
            })
        };
        let (from, to) = (files(&self.base)?, files(&commit)?);
        let text = |e: UndoError| e.to_string();
        let repo = UndoRepo::open(undo_dir, &self.cwd).map_err(text)?;
        let plan = repo
            .plan_carry(session, agent, title, &from, &to)
            .map_err(text)?;
        let (fits, stays): (Vec<_>, Vec<_>) = plan.files.iter().partition(|f| f.can_undo());
        let fits = fits.into_iter().map(|f| f.path.clone()).collect();
        let report = repo.undo(&plan, &fits).map_err(text)?;
        let mut left: Vec<String> = stays.into_iter().map(|f| f.path.clone()).collect();
        left.extend(report.skipped.into_iter().map(|(path, _)| path));
        if left.is_empty() {
            flow_worktree::remove_run(&self.cwd, &self.run_id, &self.steps);
            flow_worktree::drop_joined(&self.cwd, &self.run_id);
        }
        Ok(Brought {
            files: report.done + plan.already,
            left,
        })
    }
}
