//! Isolated folder of a Flow node: where it starts, how the commits of its dependencies get
//! there and how the host commits what it changed.
//!
//! - A node that changes code gets a branch and a worktree starting at the commit of its first
//!   code dependency (or `HEAD`); the commits of the others are merged in.
//! - A read-only node that depends on code gets a detached worktree at that same point.
//! - When isolation is needed and cannot be created, the node fails. It never falls back to
//!   the person's own checkout.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use orbit_core::git::git_command;
use orbit_core::orchestrator_history::ConvergenceStatus;
use orbit_core::orchestrator_outcome::{short_error, short_file_list, FileStat};
use orbit_core::secrets::{is_sensitive_path, scan_unattended_commit};
use orbit_core::worktree_setup::{self, WorktreeSetup};
use orbit_core::{worktree_plan, PlanSubtask};

use crate::flow_process::{run_process, shell_command, OnLine};
use crate::flow_text::{tr, trf};

/// Limit of the command that prepares a worktree.
const SETUP_TIMEOUT: Duration = Duration::from_secs(10 * 60);
/// Limit of the host commit, which runs the repository's hooks.
const COMMIT_TIMEOUT: Duration = Duration::from_secs(10 * 60);

/// Kept in the git folder of the worktree, outside the project files.
const SETUP_MARKER: &str = "orbit-setup-pending";
const BASE_FILE: &str = "orbit-base";
const COPIED_FILE: &str = "orbit-copied";

/// Nodes start in parallel, and git locks the repository while it adds a worktree.
static WORKTREE_LOCK: Mutex<()> = Mutex::new(());

/// What a node needs from its worktree.
pub struct NodeRequest<'a> {
    pub run_id: &'a str,
    pub node: &'a PlanSubtask,
    /// Commits of the code dependencies, in plan order.
    pub commits: &'a [String],
    /// Where a node without code dependencies starts; `None` = `HEAD`.
    pub start: Option<&'a str>,
    /// The plan has other nodes, so editing the shared folder is not acceptable.
    pub multi_node: bool,
}

/// Folder a node runs in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeWorkspace {
    pub cwd: PathBuf,
    /// `None` when the node runs in the project folder itself.
    pub worktree: Option<NodeWorktree>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeWorktree {
    pub repo_root: PathBuf,
    pub path: PathBuf,
    /// Commit the node's own changes are measured from.
    pub base: String,
    /// Local files brought by the worktree setup; they never go into a commit.
    pub copied: Vec<String>,
    /// Read-only checkout without a branch.
    pub detached: bool,
}

/// Why a node could not start, or could not hand over its work.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NodeError {
    Failed(String),
    /// Commits of the dependencies conflict in `files`; a person has to decide.
    Conflict {
        files: Vec<String>,
        message: String,
    },
}

/// Changes a node hands over.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NodeCommit {
    /// `None` when the node changed nothing.
    pub commit: Option<String>,
    pub files: Vec<FileStat>,
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// Run git; on failure, the end of what it printed.
fn git(dir: &Path, args: &[&str]) -> Result<Output, String> {
    let mut cmd = git_command(dir);
    cmd.args(args);
    run_git(cmd)
}

fn run_git(mut cmd: Command) -> Result<Output, String> {
    let out = cmd.output().map_err(|e| e.to_string())?;
    if out.status.success() {
        return Ok(out);
    }
    let err = String::from_utf8_lossy(&out.stderr).to_string();
    let err = if err.trim().is_empty() {
        stdout(&out)
    } else {
        err
    };
    Err(short_error(&err))
}

fn succeeds(dir: &Path, args: &[&str]) -> bool {
    git(dir, args).is_ok()
}

/// Paths of a `-z` listing. `git log` also puts line breaks between commits.
fn paths(out: &Output) -> Vec<String> {
    String::from_utf8_lossy(&out.stdout)
        .split('\0')
        .map(|p| p.trim_matches('\n'))
        .filter(|p| !p.is_empty())
        .map(str::to_string)
        .collect()
}

fn toplevel(cwd: &Path) -> Option<PathBuf> {
    let top = stdout(&git(cwd, &["rev-parse", "--show-toplevel"]).ok()?);
    (!top.is_empty()).then(|| PathBuf::from(top))
}

fn head(dir: &Path) -> Result<String, String> {
    git(dir, &["rev-parse", "--verify", "HEAD^{commit}"]).map(|o| stdout(&o))
}

fn contains_commit(dir: &Path, commit: &str) -> bool {
    succeeds(dir, &["merge-base", "--is-ancestor", commit, "HEAD"])
}

/// Identity for host commits when the person has not configured one.
fn identity_args(dir: &Path) -> Vec<&'static str> {
    let mut args = Vec::new();
    if !succeeds(dir, &["config", "user.name"]) {
        args.extend(["-c", "user.name=Orbit"]);
    }
    if !succeeds(dir, &["config", "user.email"]) {
        args.extend(["-c", "user.email=orbit@localhost"]);
    }
    args
}

/// Small notes about a worktree, in its own git folder.
struct Notes(PathBuf);

impl Notes {
    fn of(worktree: &Path) -> Result<Self, String> {
        git(worktree, &["rev-parse", "--absolute-git-dir"]).map(|o| Self(PathBuf::from(stdout(&o))))
    }

    fn read(&self, name: &str) -> Option<String> {
        std::fs::read_to_string(self.0.join(name)).ok()
    }

    fn write(&self, name: &str, text: &str) -> Result<(), String> {
        std::fs::write(self.0.join(name), text).map_err(|e| e.to_string())
    }

    fn copied(&self) -> Vec<String> {
        let text = self.read(COPIED_FILE).unwrap_or_default();
        text.split('\0')
            .filter(|p| !p.is_empty())
            .map(str::to_string)
            .collect()
    }
}

/// Commit the changes of the node in `worktree` are measured from, when it was written down.
pub(crate) fn recorded_base(worktree: &Path) -> Option<String> {
    let base = Notes::of(worktree).ok()?.read(BASE_FILE)?;
    Some(base.trim().to_string())
}

/// Pick the folder of a node, creating its worktree when it needs one.
pub fn prepare(
    cwd: &Path,
    setup: &WorktreeSetup,
    request: &NodeRequest<'_>,
    cancel: &AtomicBool,
    on_line: &OnLine,
) -> Result<NodeWorkspace, NodeError> {
    let node = request.node;
    let shared = || NodeWorkspace {
        cwd: cwd.to_path_buf(),
        worktree: None,
    };
    if !node.changes_code && request.commits.is_empty() {
        return Ok(shared());
    }
    let Some(root) = toplevel(cwd) else {
        if request.multi_node {
            return Err(NodeError::Failed(
                tr("This step needs its own git worktree, but the project folder is not a git repository. Run `git init` and make a first commit, then run it again.").into(),
            ));
        }
        // A single step outside git: there is nothing to isolate it from.
        on_line(
            true,
            tr("warning: not in a git repository; running in the current directory").into(),
        );
        return Ok(shared());
    };
    let detached = !node.changes_code;
    let plan = worktree_plan(request.run_id, &node.id, true, &root, true);
    let reused = plan.path.join(".git").exists();
    let failed = |err: String| {
        NodeError::Failed(trf(
            "Could not prepare the git worktree of this step: {err}. The step did not run, and the project folder was not touched.",
            &[("err", &err)],
        ))
    };
    if reused {
        // Rerun of the same step: keep working in the worktree it already has.
        on_line(
            true,
            trf(
                "reusing worktree {branch} at {path}",
                &[("branch", &plan.branch), ("path", &plan.path.display())],
            ),
        );
    } else {
        let first = request.commits.first().map(String::as_str);
        let start = first.or(request.start).unwrap_or("HEAD");
        let branch = (!detached).then_some(plan.branch.as_str());
        add_worktree(&root, &plan.path, branch, start).map_err(failed)?;
        let label = if detached { start } else { &plan.branch };
        on_line(
            true,
            trf(
                "worktree {branch} at {path}",
                &[("branch", &label), ("path", &plan.path.display())],
            ),
        );
    }
    let notes = Notes::of(&plan.path).map_err(failed)?;
    if !reused {
        notes.write(SETUP_MARKER, "").map_err(failed)?;
    }
    let base = bring_commits(&plan.path, &notes, request.commits, detached, failed)?;
    if notes.read(SETUP_MARKER).is_some() {
        set_up(setup, &root, &plan.path, &notes, cancel, on_line).map_err(failed)?;
    }
    Ok(NodeWorkspace {
        cwd: plan.path.clone(),
        worktree: Some(NodeWorktree {
            repo_root: root,
            path: plan.path,
            base,
            copied: notes.copied(),
            detached,
        }),
    })
}

fn add_worktree(root: &Path, path: &Path, branch: Option<&str>, start: &str) -> Result<(), String> {
    let _guard = WORKTREE_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let path = path.to_string_lossy();
    let Some(branch) = branch else {
        return git(root, &["worktree", "add", "--detach", &path, start]).map(|_| ());
    };
    let reference = format!("refs/heads/{branch}");
    let existed = succeeds(root, &["rev-parse", "--verify", "--quiet", &reference]);
    git(root, &["worktree", "add", "-b", branch, &path, start])
        .map(|_| ())
        .inspect_err(|_| {
            // Git may have created the branch before failing; left behind, it would block a rerun.
            if !existed {
                let _ = git(root, &["branch", "-D", branch]);
            }
        })
}

/// Make sure the worktree contains every commit in `commits` and return its base.
fn bring_commits(
    dir: &Path,
    notes: &Notes,
    commits: &[String],
    detached: bool,
    failed: impl Fn(String) -> NodeError + Copy,
) -> Result<String, NodeError> {
    // A kept review checkout whose dependency ran again moves to the new commit.
    if detached && !commits.iter().all(|c| contains_commit(dir, c)) {
        if let Some(first) = commits.first() {
            git(dir, &["checkout", "--quiet", "--detach", first]).map_err(failed)?;
        }
    }
    let start = head(dir).map_err(failed)?;
    let own_work = notes.read(BASE_FILE).filter(|base| *base != start);
    for commit in commits {
        if contains_commit(dir, commit) {
            continue;
        }
        let mut args = identity_args(dir);
        // A person who set `merge.ff=only` would otherwise never get two steps joined.
        args.extend(["-c", "merge.ff=true", "merge", "--no-edit"]);
        args.extend(["--no-gpg-sign", commit.as_str()]);
        let Err(err) = git(dir, &args) else {
            continue;
        };
        let files = git(dir, &["diff", "--name-only", "--diff-filter=U", "-z"])
            .map(|o| paths(&o))
            .unwrap_or_default();
        let _ = git(dir, &["merge", "--abort"]);
        if files.is_empty() {
            return Err(failed(err));
        }
        if own_work.is_none() {
            let base = head(dir).map_err(failed)?;
            notes.write(BASE_FILE, &base).map_err(failed)?;
        }
        let short: String = commit.chars().take(12).collect();
        let message = trf(
            "Merge conflict between the steps this one depends on, in: {files}. The merge was aborted and nothing was lost. Run `git merge {commit}` in {path}, solve the conflict, commit it and run this step again.",
            &[
                ("files", &short_file_list(&files)),
                ("commit", &short),
                ("path", &dir.display()),
            ],
        );
        return Err(NodeError::Conflict { files, message });
    }
    // Work left by an earlier attempt still belongs to this node.
    let base = match own_work {
        Some(base) => base,
        None => head(dir).map_err(failed)?,
    };
    notes.write(BASE_FILE, &base).map_err(failed)?;
    Ok(base)
}

/// Complete a new worktree with the local files and the command the person chose for the
/// repository. Waits for the command, because the node may need the dependencies; if it fails
/// the node still runs. Interrupted halfway, it runs again with the node.
fn set_up(
    setup: &WorktreeSetup,
    root: &Path,
    worktree: &Path,
    notes: &Notes,
    cancel: &AtomicBool,
    on_line: &OnLine,
) -> Result<(), String> {
    let files = worktree_setup::copy_files(root, worktree, setup.copy_text());
    if !files.is_empty() {
        on_line(
            true,
            trf("copied: {files}", &[("files", &files.join(", "))]),
        );
        let mut all = notes.copied();
        all.extend(files);
        notes.write(COPIED_FILE, &all.join("\0"))?;
    }
    if let Some(command) = setup.command() {
        on_line(true, trf("setup: {command}", &[("command", &command)]));
        if cancel.load(Ordering::SeqCst) {
            return Ok(());
        }
        let mut shell = shell_command(command);
        shell.env("GIT_TERMINAL_PROMPT", "0");
        let code = run_process(shell, worktree, SETUP_TIMEOUT, cancel, on_line.clone());
        if cancel.load(Ordering::SeqCst) {
            return Ok(());
        }
        if code != Some(0) {
            on_line(
                true,
                tr("warning: the setup failed; the subtask goes on without it").into(),
            );
        }
    }
    let _ = std::fs::remove_file(notes.0.join(SETUP_MARKER));
    Ok(())
}

/// Commit what a node changed in its worktree and return the commit with its file stats.
///
/// Files copied by the worktree setup stay out. A credential file or a secret, staged now or
/// already committed by the agent, blocks the hand-over: the changes stay in the worktree,
/// uncommitted, and the node fails.
pub fn commit_changes(
    worktree: &NodeWorktree,
    title: &str,
    run_id: &str,
    node_id: &str,
    cancel: &AtomicBool,
    on_line: &OnLine,
) -> Result<NodeCommit, String> {
    let dir = worktree.path.as_path();
    let base = worktree.base.as_str();
    let failed = |err: String| {
        trf(
            "The host could not commit the changes of this step: {err}. They are still in {path}.",
            &[("err", &err), ("path", &dir.display())],
        )
    };
    let result = (|| {
        git(dir, &["add", "-A"]).map_err(failed)?;
        if !worktree.copied.is_empty() {
            let mut args = vec!["reset", "--quiet", "HEAD", "--"];
            args.extend(worktree.copied.iter().map(String::as_str));
            git(dir, &args).map_err(failed)?;
        }
        check_changes(worktree)?;
        let clean = succeeds(dir, &["diff", "--cached", "--quiet"]);
        if !clean {
            if cancel.load(Ordering::SeqCst) {
                return Err(tr("interrupted").to_string());
            }
            commit_staged(dir, title, run_id, node_id, cancel, on_line).map_err(failed)?;
        }
        let commit = head(dir).map_err(failed)?;
        if commit == base {
            return Ok(NodeCommit::default());
        }
        let files = file_stats(dir, base, &commit).map_err(failed)?;
        Ok(NodeCommit {
            commit: Some(commit),
            files,
        })
    })();
    if result.is_err() {
        let _ = git(dir, &["reset", "--quiet"]);
    }
    result
}

fn commit_staged(
    dir: &Path,
    title: &str,
    run_id: &str,
    node_id: &str,
    cancel: &AtomicBool,
    on_line: &OnLine,
) -> Result<(), String> {
    let subject = title.split_whitespace().collect::<Vec<_>>().join(" ");
    let subject = if subject.is_empty() {
        format!("Orbit step {node_id}")
    } else {
        subject
    };
    let message = format!("{subject}\n\nOrbit-Flow-Run: {run_id}\nOrbit-Flow-Node: {node_id}\n");
    let mut cmd = git_command(dir);
    cmd.args(identity_args(dir))
        .args(["commit", "--quiet", "--no-gpg-sign", "--cleanup=whitespace"])
        .args(["-m", &message]);
    let output = Arc::new(Mutex::new(String::new()));
    let (sink, forward) = (output.clone(), on_line.clone());
    // Hooks run as in any commit; what they print is shown.
    let code = run_process(
        cmd,
        dir,
        COMMIT_TIMEOUT,
        cancel,
        Arc::new(move |is_err, line| {
            if let Ok(mut out) = sink.lock() {
                out.push_str(&line);
                out.push('\n');
            }
            forward(is_err, line);
        }),
    );
    if code == Some(0) {
        return Ok(());
    }
    let output = output.lock().map(|o| o.clone()).unwrap_or_default();
    Err(match output.trim() {
        "" => tr("git commit failed").to_string(),
        text => short_error(text),
    })
}

/// Refuse credential files and secrets in what is staged and in commits the agent made.
fn check_changes(worktree: &NodeWorktree) -> Result<(), String> {
    let dir = worktree.path.as_path();
    let range = format!("{}..HEAD", worktree.base);
    let staged = ["diff", "--cached"];
    let committed = [
        "log",
        "--format=",
        "--diff-merges=first-parent",
        range.as_str(),
    ];
    let names = ["--name-only", "--no-renames", "--diff-filter=d", "-z"];
    let patch = [
        "-p",
        "-U0",
        "--no-color",
        "--no-ext-diff",
        "--no-textconv",
        "--src-prefix=a/",
        "--dst-prefix=b/",
    ];
    let blocked = |what: String| {
        trf(
            "The host did not commit the changes of this step because they may expose secrets: {what}. Remove them in {path} and run the step again.",
            &[("what", &what), ("path", &dir.display())],
        )
    };
    let unread = |err: String| {
        blocked(trf(
            "the changes could not be read ({err})",
            &[("err", &err)],
        ))
    };

    let mut files = Vec::new();
    for source in [&staged[..], &committed[..]] {
        let out = git(dir, &[source, &names[..]].concat()).map_err(unread)?;
        files.extend(
            paths(&out)
                .into_iter()
                .filter(|p| is_sensitive_path(p) || worktree.copied.contains(p)),
        );
    }
    files.sort();
    files.dedup();
    if !files.is_empty() {
        return Err(blocked(short_file_list(&files)));
    }
    let mut found = Vec::new();
    for source in [&staged[..], &committed[..]] {
        let out = git(dir, &[source, &patch[..]].concat()).map_err(unread)?;
        found.extend(
            scan_unattended_commit(&String::from_utf8_lossy(&out.stdout))
                .into_iter()
                .map(|s| format!("{}:{}", s.path, s.line)),
        );
    }
    if found.is_empty() {
        Ok(())
    } else {
        Err(blocked(short_file_list(&found)))
    }
}

fn file_stats(dir: &Path, base: &str, commit: &str) -> Result<Vec<FileStat>, String> {
    let out = git(
        dir,
        &["diff", "--numstat", "--no-renames", "-z", base, commit],
    )?;
    Ok(paths(&out)
        .iter()
        .filter_map(|entry| {
            let mut fields = entry.splitn(3, '\t');
            // Binary files show `-` instead of a number.
            let mut count = || Some(fields.next()?.parse().unwrap_or(0));
            let (additions, deletions) = (count()?, count()?);
            Some(FileStat {
                path: fields.next()?.to_string(),
                additions,
                deletions,
            })
        })
        .collect())
}

/// Untracked files larger than this stay out of [`working_copy`].
const MAX_UNTRACKED_BYTES: u64 = 10 * 1024 * 1024;

/// Commit with the files of the project as they are now, uncommitted changes included. Neither
/// the person's index nor their branch changes. Credential files that Git does not track, and
/// large ones, stay out.
pub fn working_copy(cwd: &Path) -> Result<String, String> {
    let root = toplevel(cwd).ok_or_else(|| tr("not in a git repository").to_string())?;
    let head = head(&root)?;
    let status = ["status", "--porcelain", "--untracked-files=normal"];
    if stdout(&git(&root, &status)?).is_empty() {
        return Ok(head);
    }
    let own = stdout(&git(&root, &["rev-parse", "--absolute-git-dir"])?);
    let index = Path::new(&own).join(format!("orbit-index-{}", unique()));
    let _ = std::fs::copy(Path::new(&own).join("index"), &index);
    let commit = commit_files(&root, &index, &head);
    let _ = std::fs::remove_file(&index);
    commit
}

/// Commit on top of `head`, through `index`, what [`working_copy`] keeps.
fn commit_files(root: &Path, index: &Path, head: &str) -> Result<String, String> {
    let run = |args: &[&str]| {
        let mut cmd = git_command(root);
        cmd.env("GIT_INDEX_FILE", index).args(args);
        run_git(cmd)
    };
    run(&["add", "-u", "--", "."])?;
    let new = run(&["ls-files", "--others", "--exclude-standard", "-z"])?;
    let new: Vec<String> = paths(&new)
        .into_iter()
        .filter(|p| {
            let size = std::fs::symlink_metadata(root.join(p)).map(|m| m.len());
            !is_sensitive_path(p) && size.is_ok_and(|size| size <= MAX_UNTRACKED_BYTES)
        })
        .collect();
    // In parts, because a command line has a limit.
    for part in new.chunks(100) {
        let mut args = vec!["--literal-pathspecs", "add", "--"];
        args.extend(part.iter().map(String::as_str));
        run(&args)?;
    }
    let tree = stdout(&run(&["write-tree"])?);
    let mut args = identity_args(root);
    let message = "Files as they were when Orbit split the request";
    args.extend([
        "commit-tree",
        "--no-gpg-sign",
        &tree,
        "-p",
        head,
        "-m",
        message,
    ]);
    run(&args).map(|o| stdout(&o))
}

/// Tree of `commit` in the repository of `cwd`.
pub(crate) fn tree_of(cwd: &Path, commit: &str) -> Result<String, String> {
    git(
        cwd,
        &["rev-parse", "--verify", &format!("{commit}^{{tree}}")],
    )
    .map(|o| stdout(&o))
}

/// One commit with everything in `commits`, which finished steps of the same run left.
pub fn join_commits(cwd: &Path, run_id: &str, commits: &[String]) -> Result<String, String> {
    let root = toplevel(cwd).ok_or_else(|| tr("not in a git repository").to_string())?;
    join(&root, run_id, commits).map_err(|err| match err {
        NodeError::Failed(message) => message,
        NodeError::Conflict { files, .. } => trf(
            "the steps changed the same lines in: {files}",
            &[("files", &short_file_list(&files))],
        ),
    })
}

fn join(root: &Path, run_id: &str, commits: &[String]) -> Result<String, NodeError> {
    // A step starts from the commits of the ones before it, so the last one often has it all.
    let mut tips: Vec<String> = Vec::new();
    for commit in commits.iter().rev() {
        let inside = |tip: &String| is_ancestor(root, commit, tip);
        if !tips.iter().any(inside) {
            tips.push(commit.clone());
        }
    }
    tips.reverse();
    match tips.as_slice() {
        [] => return Err(NodeError::Failed(tr("no step changed files").to_string())),
        [only] => return Ok(only.clone()),
        _ => {}
    }
    in_temporary_worktree(root, run_id, &tips[0], |path| {
        let notes = Notes::of(path).map_err(NodeError::Failed)?;
        bring_commits(path, &notes, &tips, false, NodeError::Failed)?;
        head(path).map_err(NodeError::Failed)
    })
}

/// Run `work` in a detached worktree at `start` that is removed afterwards.
fn in_temporary_worktree(
    root: &Path,
    run_id: &str,
    start: &str,
    work: impl FnOnce(&Path) -> Result<String, NodeError>,
) -> Result<String, NodeError> {
    let name = format!("{run_id}-{}", unique());
    let path = worktree_plan(&name, "result", true, root, true).path;
    add_worktree(root, &path, None, start).map_err(NodeError::Failed)?;
    let done = work(&path);
    let _guard = WORKTREE_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    let folder = path.to_string_lossy();
    let _ = git(root, &["worktree", "remove", "--force", &folder]);
    let _ = path.parent().map(std::fs::remove_dir);
    done
}

/// Where a run started, to know where its work goes back to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BranchTarget {
    /// `None` when `HEAD` was detached.
    pub branch: Option<String>,
    /// Commit `HEAD` was at.
    pub base: String,
}

/// Branch and commit checked out in `cwd`; `None` outside git or before the first commit.
pub fn branch_target(cwd: &Path) -> Option<BranchTarget> {
    let base = head(cwd).ok()?;
    Some(BranchTarget {
        branch: current_branch(cwd),
        base,
    })
}

fn current_branch(dir: &Path) -> Option<String> {
    let name = stdout(&git(dir, &["symbolic-ref", "--quiet", "--short", "HEAD"]).ok()?);
    (!name.is_empty()).then_some(name)
}

fn branch_tip(root: &Path, branch: &str) -> Option<String> {
    let reference = format!("refs/heads/{branch}^{{commit}}");
    let tip = git(root, &["rev-parse", "--verify", "--quiet", &reference]).ok()?;
    Some(stdout(&tip))
}

fn is_ancestor(dir: &Path, commit: &str, of: &str) -> bool {
    succeeds(dir, &["merge-base", "--is-ancestor", commit, of])
}

/// Commit where a step without code dependencies starts: the branch of the run as it is now,
/// even if the person has another one checked out meanwhile.
pub fn start_point(cwd: &Path, target: &BranchTarget) -> String {
    let tip = target.branch.as_deref().and_then(|b| branch_tip(cwd, b));
    tip.unwrap_or_else(|| target.base.clone())
}

/// Branch that keeps the joined work of a run that did not reach its target.
pub fn joined_branch(run_id: &str) -> String {
    format!("orbit/flow-{run_id}")
}

/// Finished work of a run and where it goes.
pub struct ConvergeRequest<'a> {
    pub cwd: &'a Path,
    pub run_id: &'a str,
    pub target: &'a BranchTarget,
    /// Commits of the finished steps, in plan order.
    pub commits: &'a [String],
    /// Steps whose worktrees and branches may go afterwards.
    pub steps: &'a [String],
}

/// Why the target branch was not updated.
enum Refused {
    /// It has new commits or is no longer checked out; look at it and join again.
    Moved,
    Blocked {
        reason: String,
        files: Vec<String>,
    },
}

/// Put the work of a finished run in the branch it started from. Runs git and blocks.
///
/// Everything that can conflict happens in temporary worktrees. The person's checkout only ever
/// receives a fast-forward, which git refuses to do over uncommitted changes, so there is never a
/// merge to abort in it. When the branch cannot be updated, the joined work stays in
/// [`joined_branch`]. `cancel` counts until the branch is about to change.
pub fn converge_run_to_branch(
    request: &ConvergeRequest<'_>,
    cancel: &AtomicBool,
) -> ConvergenceStatus {
    let run_id = request.run_id;
    let attention = |kept_branch, reason, files| ConvergenceStatus::NeedsAttention {
        branch: request.target.branch.clone(),
        kept_branch,
        reason,
        files,
    };
    let Some(root) = toplevel(request.cwd) else {
        return attention(None, tr("not in a git repository").into(), Vec::new());
    };
    let has_all = |tip: &str| request.commits.iter().all(|c| is_ancestor(&root, c, tip));
    let converged = |branch: &str, commit: String, files| {
        clean_run(&root, run_id, request.steps, &commit);
        ConvergenceStatus::Converged {
            branch: branch.to_string(),
            commit,
            files,
        }
    };
    let target = request.target.branch.as_deref();
    // Someone may have merged it by hand already.
    if let Some((branch, tip)) = target.and_then(|b| Some((b, branch_tip(&root, b)?))) {
        if !request.commits.is_empty() && has_all(&tip) {
            return converged(branch, tip, 0);
        }
    }
    // The branch kept by an earlier attempt, where a person may have solved a conflict.
    let kept = branch_tip(&root, &joined_branch(run_id)).filter(|tip| has_all(tip));
    let joined = match kept.map_or_else(|| join(&root, run_id, request.commits), Ok) {
        Ok(joined) => joined,
        Err(NodeError::Failed(reason)) => return attention(None, reason, Vec::new()),
        Err(NodeError::Conflict { files, .. }) => {
            let reason = tr("two steps changed the same lines").into();
            return attention(None, reason, files);
        }
    };
    let keep = |commit: &str, reason: String, files| match keep_joined(&root, run_id, commit) {
        Ok(name) => attention(Some(name), reason, files),
        Err(err) => attention(None, format!("{reason} ({err})"), files),
    };
    let Some(branch) = target else {
        let reason = tr("the project was not on a branch when the run started").into();
        return keep(&joined, reason, Vec::new());
    };
    for _ in 0..3 {
        let Some(tip) = branch_tip(&root, branch) else {
            let reason = tr("the branch no longer exists").into();
            return keep(&joined, reason, Vec::new());
        };
        let commit = match merge_onto(&root, run_id, branch, &tip, &joined) {
            Ok(commit) => commit,
            Err(NodeError::Failed(reason)) => return keep(&joined, reason, Vec::new()),
            Err(NodeError::Conflict { files, .. }) => {
                let reason = tr("the branch has other changes to the same lines").into();
                return keep(&joined, reason, files);
            }
        };
        if cancel.load(Ordering::SeqCst) {
            let reason = tr("it was stopped before the branch changed").into();
            return keep(&commit, reason, Vec::new());
        }
        let files = match changed_files(&root, &tip, &commit) {
            Ok(files) => files,
            Err(reason) => return keep(&commit, reason, Vec::new()),
        };
        match advance(&root, branch, &tip, &commit, &files) {
            Ok(()) => return converged(branch, commit, files.len()),
            Err(Refused::Moved) => {}
            Err(Refused::Blocked { reason, files }) => return keep(&commit, reason, files),
        }
    }
    let reason = tr("the branch kept receiving new commits").into();
    keep(&joined, reason, Vec::new())
}

/// `commit` on top of `tip`: itself when it already is, a merge commit otherwise.
fn merge_onto(
    root: &Path,
    run_id: &str,
    branch: &str,
    tip: &str,
    commit: &str,
) -> Result<String, NodeError> {
    if is_ancestor(root, tip, commit) {
        return Ok(commit.to_string());
    }
    in_temporary_worktree(root, run_id, tip, |dir| {
        let message = format!("Merge Orbit Flow {run_id} into {branch}");
        let mut args = identity_args(dir);
        args.extend(["merge", "--no-ff", "--no-edit", "--no-gpg-sign"]);
        args.extend(["-m", &message, commit]);
        let Err(err) = git(dir, &args) else {
            return head(dir).map_err(NodeError::Failed);
        };
        let files = git(dir, &["diff", "--name-only", "--diff-filter=U", "-z"])
            .map(|o| paths(&o))
            .unwrap_or_default();
        Err(if files.is_empty() {
            NodeError::Failed(err)
        } else {
            NodeError::Conflict {
                files,
                message: err,
            }
        })
    })
}

fn changed_files(root: &Path, from: &str, to: &str) -> Result<Vec<String>, String> {
    let args = ["diff", "--name-only", "--no-renames", "-z", from, to];
    git(root, &args).map(|o| paths(&o))
}

/// Move `branch` from `tip` to `commit`, which descends from it.
fn advance(
    root: &Path,
    branch: &str,
    tip: &str,
    commit: &str,
    changed: &[String],
) -> Result<(), Refused> {
    let blocked = |reason: String, files| Refused::Blocked { reason, files };
    match current_branch(root) {
        Some(current) if current == branch => {}
        Some(_) => {
            // Another branch is checked out: only the reference moves, never the files.
            if checked_out_somewhere(root, branch).map_err(|e| blocked(e, Vec::new()))? {
                let reason = tr("the branch is open in another worktree").into();
                return Err(blocked(reason, Vec::new()));
            }
            let reference = format!("refs/heads/{branch}");
            let args = [
                "update-ref",
                "-m",
                "orbit flow: converge",
                &reference,
                commit,
                tip,
            ];
            return git(root, &args).map(|_| ()).map_err(|err| {
                if branch_tip(root, branch).as_deref() == Some(tip) {
                    blocked(err, Vec::new())
                } else {
                    Refused::Moved
                }
            });
        }
        None => {
            let reason = tr("the project is no longer on a branch").into();
            return Err(blocked(reason, Vec::new()));
        }
    }
    let dirty = uncommitted_files(root).map_err(|e| blocked(e, Vec::new()))?;
    let mut overlap: Vec<String> = dirty
        .into_iter()
        .filter(|file| changed.iter().any(|other| same_place(file, other)))
        .collect();
    overlap.sort();
    overlap.dedup();
    if !overlap.is_empty() {
        let reason = tr("you have uncommitted changes in files the run also changed").into();
        return Err(blocked(reason, overlap));
    }
    // Listing the changes can take long, and the merge goes to whatever is checked out by now.
    if current_branch(root).as_deref() != Some(branch) {
        return Err(Refused::Moved);
    }
    let mut cmd = git_command(root);
    // The flags keep the person's merge settings from stashing, squashing or overwriting.
    cmd.args(["-c", "merge.autoStash=false", "merge", "--quiet"])
        .args(["--ff-only", "--no-squash", "--no-overwrite-ignore", commit]);
    let output = Arc::new(Mutex::new(String::new()));
    let sink = output.clone();
    // Never cancelled halfway: git is writing to the person's files.
    let never = AtomicBool::new(false);
    run_process(
        cmd,
        root,
        COMMIT_TIMEOUT,
        &never,
        Arc::new(move |_, line| {
            let mut out = sink.lock().unwrap_or_else(PoisonError::into_inner);
            out.push_str(&line);
            out.push('\n');
        }),
    );
    // A hook that fails after the merge does not undo it, so the branch tells the result.
    match branch_tip(root, branch) {
        Some(now) if is_ancestor(root, commit, &now) => Ok(()),
        Some(now) if now == tip => {
            let output = output.lock().unwrap_or_else(PoisonError::into_inner);
            let reason = match output.trim() {
                "" => tr("git refused to update the branch").to_string(),
                text => short_error(text),
            };
            Err(blocked(reason, Vec::new()))
        }
        _ => Err(Refused::Moved),
    }
}

/// Same path, or one is a folder where the other has a file.
fn same_place(a: &str, b: &str) -> bool {
    let inside = |a: &str, b: &str| a.strip_prefix(b).is_some_and(|rest| rest.starts_with('/'));
    a == b || inside(a, b) || inside(b, a)
}

fn uncommitted_files(root: &Path) -> Result<Vec<String>, String> {
    let args = [
        "status",
        "--porcelain",
        "-z",
        "--no-renames",
        "--untracked-files=all",
    ];
    let out = git(root, &args)?;
    // Two letters and a space before each path.
    Ok(paths(&out)
        .iter()
        .filter_map(|entry| entry.get(3..).map(str::to_string))
        .collect())
}

fn checked_out_somewhere(root: &Path, branch: &str) -> Result<bool, String> {
    let line = format!("branch refs/heads/{branch}");
    git(root, &["worktree", "list", "--porcelain"])
        .map(|out| stdout(&out).lines().any(|l| l == line))
}

/// Keep `commit` in the branch of the run and return its name. Work a person added to that
/// branch is never dropped; then another name is used.
fn keep_joined(root: &Path, run_id: &str, commit: &str) -> Result<String, String> {
    let mut name = joined_branch(run_id);
    let old = branch_tip(root, &name);
    if old.as_deref() == Some(commit) {
        return Ok(name);
    }
    let mut from = String::new();
    if let Some(old) = old {
        if is_ancestor(root, &old, commit) && !checked_out_somewhere(root, &name)? {
            from = old;
        } else {
            name = format!("{name}-{}", unique());
        }
    }
    let reference = format!("refs/heads/{name}");
    // An empty old value means that the branch must not exist yet.
    git(root, &["update-ref", &reference, commit, &from]).map(|_| name)
}

/// Remove what the finished `steps` of a run left behind once the work in `commit` reached the
/// project. Branches with commits that `commit` does not have stay.
pub(crate) fn clean_run(cwd: &Path, run_id: &str, steps: &[String], commit: &str) {
    let Some(root) = toplevel(cwd) else {
        return;
    };
    let root = root.as_path();
    // Commits a person added to the branch of a step afterwards are not in the project.
    let steps: Vec<String> = steps
        .iter()
        .filter(|step| {
            let plan = worktree_plan(run_id, step, true, root, true);
            // A step that changed nothing can still sit on a merge of the ones before it.
            let base = recorded_base(&plan.path);
            match branch_tip(root, &plan.branch) {
                Some(tip) => is_ancestor(root, &tip, commit) || base == Some(tip),
                None => true,
            }
        })
        .cloned()
        .collect();
    remove_run(root, run_id, &steps);
    drop_joined(root, run_id, commit);
}

/// Remove the branch an earlier attempt kept, unless it has work that `commit` does not, such as
/// a conflict the person solved there. Git refuses while it is checked out.
fn drop_joined(root: &Path, run_id: &str, commit: &str) {
    let kept = joined_branch(run_id);
    if branch_tip(root, &kept).is_some_and(|tip| is_ancestor(root, &tip, commit)) {
        let _ = git(root, &["branch", "-D", &kept]);
    }
}

/// Remove the worktrees and branches of a run whose result is already in the project. A worktree
/// with something that was not handed over stays, with its branch.
fn remove_run(cwd: &Path, run_id: &str, steps: &[String]) {
    let Some(root) = toplevel(cwd) else {
        return;
    };
    let _guard = WORKTREE_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    for step in steps {
        let plan = worktree_plan(run_id, step, true, &root, true);
        let folder = plan.path.to_string_lossy();
        if plan.path.exists() && !succeeds(&root, &["worktree", "remove", &folder]) {
            continue;
        }
        let _ = git(&root, &["branch", "-D", &plan.branch]);
        let _ = plan.path.parent().map(std::fs::remove_dir);
    }
}

/// Tells apart files and folders made at the same time.
fn unique() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let next = NEXT.fetch_add(1, Ordering::SeqCst);
    format!("{}-{next}", std::process::id())
}

/// Remove the worktree of a finished read-only node. Git refuses when something was left in
/// it; then it stays.
pub fn discard_review(worktree: &NodeWorktree) {
    if !worktree.detached {
        return;
    }
    let _guard = WORKTREE_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    let path = worktree.path.to_string_lossy();
    let _ = git(&worktree.repo_root, &["worktree", "remove", &path]);
}
