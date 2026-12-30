//! Fila de pedidos e worktrees pela API: as mesmas regras das telas "Fila de pedidos" e
//! "Worktrees do projeto".

use orbit_core::agent_queue::{Pause, QueueTask, TaskState};
use orbit_core::github_cli::{self, Created, NewPr, PrState};
use orbit_core::worktree_close::{self, BranchFate, OpenWork, Overview};
use orbit_core::{git, worktree_setup};

use super::*;
use crate::queue_panel::Hold;
use crate::worktrees_panel::{self, Prs};

/// Pedidos esperando a partir dos quais a API não põe outro: um programa em laço para aqui.
const MAX_WAITING: usize = 100;

const MAX_PR_BODY: usize = 60_000;

fn failed(err: impl std::fmt::Display) -> ApiError {
    ApiError::failed(err.to_string())
}

fn hold_id(hold: Option<Hold>) -> &'static str {
    match hold {
        None => "free",
        Some(Hold::Working) => "working",
        Some(Hold::Asking) => "waiting_for_an_answer",
        Some(Hold::Draft) => "has_unsent_text",
        Some(Hold::UsageLimit(_)) => "at_the_usage_limit",
    }
}

fn pause_id(pause: Pause) -> &'static str {
    match pause {
        Pause::Asked => "paused_by_request",
        Pause::Restored => "orbit_reopened",
        Pause::Interrupted => "an_agent_stopped_midway",
    }
}

fn request_json(task: &QueueTask) -> Value {
    let mut out = json!({ "request": task.id, "text": task.text });
    let (state, session) = match task.state {
        TaskState::Waiting => ("waiting", task.target),
        TaskState::Running { session, since } => {
            out["started_at"] = json!(since.to_rfc3339());
            ("running", Some(session))
        }
        TaskState::Done { session, at, .. } => {
            out["finished_at"] = json!(at.to_rfc3339());
            ("done", Some(session))
        }
        TaskState::Stopped { session, .. } => ("stopped", Some(session)),
    };
    out["state"] = json!(state);
    out["terminal"] = json!(session.map(short_id));
    out
}

/// Acha uma worktree pela branch, pelo caminho ou pelo nome da pasta.
fn pick_work<'a>(overview: &'a Overview, raw: &str) -> Result<&'a OpenWork, ApiError> {
    let wanted = Path::new(raw);
    let real = |path: &Path| dunce::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let found = overview
        .works
        .iter()
        .find(|w| w.branch.as_deref() == Some(raw))
        .or_else(|| {
            overview
                .works
                .iter()
                .find(|w| w.path == wanted || real(&w.path) == real(wanted))
        });
    if let Some(work) = found {
        return Ok(work);
    }
    let named: Vec<&OpenWork> = overview
        .works
        .iter()
        .filter(|w| w.path.file_name().is_some_and(|name| name == raw))
        .collect();
    match named[..] {
        [one] => Ok(one),
        _ => Err(ApiError::not_found(format!(
            "No worktree '{raw}'. Call list_worktrees for the current ones. The project's main folder is not one of them."
        ))),
    }
}

fn fate_of(overview: &Overview, work: &OpenWork, prs: &Prs) -> BranchFate {
    let merged = work
        .branch
        .as_ref()
        .and_then(|branch| prs.get(branch))
        .filter(|pr| pr.state == PrState::Merged)
        .map(|pr| pr.head.as_str());
    work.branch_fate(overview.base.as_deref(), merged)
}

fn worktree_json(
    overview: &Overview,
    work: &OpenWork,
    prs: &Prs,
    tabs: &[crate::worktrees_panel::TabHere],
) -> Value {
    let pr = work.branch.as_ref().and_then(|branch| prs.get(branch));
    json!({
        "folder": work.path,
        "branch": work.branch,
        "uncommitted_files": work.dirty,
        "commits_not_in_main": work.ahead,
        "commit_titles": work.subjects,
        "folder_missing": work.missing,
        "git_could_not_read_it": work.unreadable,
        "terminals": tabs.iter().map(|t| json!({
            "terminal": short_id(t.session), "title": t.title, "agent": t.agent,
        })).collect::<Vec<_>>(),
        "pull_request": pr.map(|pr| json!({
            "number": pr.number,
            "title": pr.title,
            "url": pr.url,
            "state": match pr.state {
                PrState::Open => "open",
                PrState::Merged => "merged",
                PrState::Closed => "closed",
            },
            "draft": pr.draft,
            "checks": {
                "passed": pr.checks.passed,
                "running": pr.checks.running,
                "failed": pr.checks.failed,
            },
        })),
        "branch_when_finished": match fate_of(overview, work, prs) {
            BranchFate::Deleted => "deleted, its work is already in main",
            BranchFate::Kept => "kept, it has commits that are not in main",
            BranchFate::NoBranch if work.branch.is_none() => "none, its HEAD is detached",
            BranchFate::NoBranch => "kept",
        },
    })
}

/// PRs das branches; sem o `gh`, lista vazia e `false`.
fn pull_requests(overview: &Overview) -> (Prs, bool) {
    if !overview.remote.as_ref().is_some_and(|r| r.is_github()) {
        return (Prs::new(), false);
    }
    let branches: Vec<String> = overview
        .works
        .iter()
        .filter_map(|w| w.branch.clone())
        .collect();
    match worktrees_panel::load_prs(&overview.root, &branches) {
        Ok(prs) => (prs, true),
        Err(github_cli::NoCli) => (Prs::new(), false),
    }
}

impl OrbitApp {
    // --- Fila --------------------------------------------------------------------------

    pub(super) fn api_list_requests(&self, args: Args<'_>) -> Outcome {
        let ws = self.api_group(args.text("group"))?;
        let requests: Vec<Value> = self
            .queue
            .list
            .tasks()
            .iter()
            .filter(|t| t.workspace == ws)
            .map(request_json)
            .collect();
        let agents: Vec<Value> = self
            .api_workspace(ws)?
            .sessions
            .iter()
            .filter(|s| {
                self.agent_trackers
                    .get(&s.id)
                    .is_some_and(|t| !t.status().is_exited())
            })
            .map(|s| {
                let hold = match (self.queue.list.running_on(s.id), self.usage_hold(s.id)) {
                    (Some(_), Some(held)) => Some(Hold::UsageLimit(held.reset)),
                    (Some(_), None) => Some(Hold::Working),
                    (None, _) => self.agent_hold(s.id),
                };
                json!({
                    "terminal": short_id(s.id),
                    "title": self.session_tab_title(s.id),
                    "state": hold_id(hold),
                })
            })
            .collect();
        done(json!({
            "group": short_id(ws),
            "paused": self.queue.list.pause().map(pause_id),
            "requests": requests,
            "agents": agents,
        }))
    }

    pub(super) fn api_queue_request(&mut self, args: Args<'_>) -> Outcome {
        let target = args
            .text("terminal")
            .map(|raw| self.api_terminal(raw))
            .transpose()?;
        if let Some(sid) = target {
            let open = self
                .agent_trackers
                .get(&sid)
                .is_some_and(|t| !t.status().is_exited());
            if !open {
                return Err(ApiError::invalid(
                    "That terminal has no agent open. Leave 'terminal' out for the first free agent.",
                ));
            }
        }
        let ws = match target {
            Some(sid) => self.api_group_of(sid)?,
            None => self.api_group(args.text("group"))?,
        };
        let text = clean_prompt(args.need("text")?)?;
        if self.queue.list.waiting_count() >= MAX_WAITING {
            return Err(ApiError::new(
                "queue_full",
                format!("{MAX_WAITING} requests are already waiting. Wait for some to finish."),
            ));
        }
        let Some(id) = self.queue.list.add(ws, &text, target) else {
            return Err(ApiError::invalid("'text' is empty."));
        };
        self.save_queue();
        let task = self.run_queue();
        let mut out = self
            .queue
            .list
            .task(id)
            .map(request_json)
            .unwrap_or_default();
        out["group"] = json!(short_id(ws));
        out["paused"] = json!(self.queue.list.pause().map(pause_id));
        let has_agent = self.api_workspace(ws)?.sessions.iter().any(|s| {
            self.agent_trackers
                .get(&s.id)
                .is_some_and(|t| !t.status().is_exited())
        });
        if !has_agent {
            out["note"] =
                json!("No agent is open in this group. It goes out when one is: see start_agent.");
        }
        done_with(out, task)
    }

    pub(super) fn api_remove_request(&mut self, args: Args<'_>) -> Outcome {
        let id = args
            .whole("request")
            .ok_or_else(|| ApiError::invalid("Missing 'request', a number from list_requests."))?;
        let Some(task) = self.queue.list.task(id) else {
            return Err(ApiError::not_found(format!(
                "No request {id}. Call list_requests for the current ones."
            )));
        };
        if matches!(task.state, TaskState::Running { .. }) {
            return Err(ApiError::new(
                "running",
                "An agent is already on it. To stop the agent, send_input the key 'escape' to its terminal.",
            ));
        }
        if self.queue.form.editing == Some(id) {
            return Err(ApiError::new(
                "being_edited",
                "The person is editing this request in Orbit right now.",
            ));
        }
        self.queue.list.remove(id);
        self.save_queue();
        done(json!({ "removed": id }))
    }

    pub(super) fn api_pause_requests(&mut self, args: Args<'_>) -> Outcome {
        let Some(paused) = args.0.get("paused").and_then(Value::as_bool) else {
            return Err(ApiError::invalid("Missing 'paused': true or false."));
        };
        let pause = match (paused, self.queue.list.pause()) {
            (false, _) => None,
            (true, Some(reason)) => Some(reason),
            (true, None) => Some(Pause::Asked),
        };
        // Quem pausou pode ter sido a pessoa: ela vê que a fila voltou a gastar.
        if !paused && self.queue.list.pause().is_some() && self.queue.list.waiting_count() > 0 {
            self.block_notice =
                Some(tr("A fila de pedidos foi retomada por um programa, pela API.").to_string());
        }
        self.queue.list.set_pause(pause);
        let task = self.run_queue();
        done_with(
            json!({
                "paused": self.queue.list.pause().map(pause_id),
                "waiting": self.queue.list.waiting_count(),
            }),
            task,
        )
    }

    // --- Worktrees ---------------------------------------------------------------------

    pub(super) fn api_list_worktrees(&self, args: Args<'_>) -> Outcome {
        let dir = self
            .api_workspace(self.api_group(args.text("group"))?)?
            .cwd
            .clone();
        let folders = self.tab_folders();
        work(move || {
            let overview = worktree_close::read(&dir).map_err(failed)?;
            let (prs, github) = pull_requests(&overview);
            let works: Vec<Value> = overview
                .works
                .iter()
                .map(|w| {
                    let tabs = crate::app::worktrees::tabs_under(&folders, &w.path);
                    worktree_json(&overview, w, &prs, &tabs)
                })
                .collect();
            Ok(json!({
                "main_folder": overview.root,
                "main_branch": overview.base,
                "pull_requests_checked": github,
                "worktrees": works,
            }))
        })
    }

    pub(super) fn api_create_worktree(&self, args: Args<'_>) -> Outcome {
        let dir = self
            .api_workspace(self.api_group(args.text("group"))?)?
            .cwd
            .clone();
        let branch = args.need("branch")?.to_string();
        let setup = self.worktree_setup_for(&dir);
        work(move || {
            // O preparo e o nome da pasta partem da árvore principal, mesmo de dentro de outra.
            let from = git::discover_root(&dir).map_err(failed)?;
            let root = worktree_setup::main_repo_root(&from).unwrap_or_else(|| from.clone());
            let path = git::suggested_worktree_path(&root, &branch);
            git::add_worktree(&from, &path, &branch).map_err(failed)?;
            let copied = worktree_setup::copy_files(&root, &path, setup.copy_text());
            Ok(json!({
                "folder": path,
                "branch": branch,
                "copied_files": copied,
                "setup_command": setup.command(),
            }))
        })
    }

    pub(super) fn api_open_pull_request(&self, args: Args<'_>) -> Outcome {
        let dir = self
            .api_workspace(self.api_group(args.text("group"))?)?
            .cwd
            .clone();
        let which = args.need("worktree")?.to_string();
        let title = args.need("title")?.to_string();
        if title.chars().any(char::is_control) {
            return Err(ApiError::invalid("'title' is a single line."));
        }
        let body = args.text("body").unwrap_or_default().to_string();
        if body.len() > MAX_PR_BODY {
            return Err(ApiError::invalid("'body' is larger than 60 KB."));
        }
        let base = args.text("base").map(str::to_string);
        let draft = args.flag("draft");
        work(move || {
            let overview = worktree_close::read(&dir).map_err(failed)?;
            let found = pick_work(&overview, &which)?;
            let remote = overview
                .remote
                .clone()
                .filter(|r| r.is_github())
                .ok_or_else(|| {
                    ApiError::failed("This project is not on GitHub. git_sync pushes the branch.")
                })?;
            let branch = found.branch.clone().ok_or_else(|| {
                ApiError::failed("This worktree has no branch: its HEAD is detached.")
            })?;
            let base = base
                .or_else(|| overview.base.clone())
                .ok_or_else(|| ApiError::invalid("Main branch unknown. Say it in 'base'."))?;
            if found.ahead == 0 {
                return Err(ApiError::failed(format!(
                    "{branch} has no commit that is not in the main branch yet."
                )));
            }
            if let Ok(Some(pr)) = github_cli::branch_pr(&found.path, &branch) {
                if pr.state == PrState::Open {
                    return Err(ApiError::new(
                        "already_open",
                        format!(
                            "{branch} already has pull request #{}: {}",
                            pr.number, pr.url
                        ),
                    ));
                }
            }
            worktree_close::push(&found.path, &branch).map_err(failed)?;
            let pr = NewPr {
                branch: branch.clone(),
                base,
                title,
                body,
                draft,
            };
            let created = github_cli::create_pr(&found.path, &remote, &pr).map_err(failed)?;
            let mut out = json!({ "branch": branch, "uncommitted_files": found.dirty });
            match created {
                Created::Pr(url) => out["pull_request"] = json!(url),
                Created::Page(url) => {
                    out["page"] = json!(url);
                    out["note"] = json!("The branch was pushed, but the GitHub CLI (gh) is missing or signed out. The person creates the pull request on this page, already filled in.");
                }
            }
            Ok(out)
        })
    }

    pub(super) fn api_finish_worktree(&mut self, args: Args<'_>) -> Outcome {
        let dir = self
            .api_workspace(self.api_group(args.text("group"))?)?
            .cwd
            .clone();
        let which = args.need("worktree")?.to_string();
        let discard = args.flag("discard_changes");
        let folders = self.tab_folders();
        let subtasks = self.orchestrator.running_worktrees();
        work(move || {
            let overview = worktree_close::read(&dir).map_err(failed)?;
            let found = pick_work(&overview, &which)?;
            if subtasks.iter().any(|dir| found.path.ends_with(dir)) {
                return Err(ApiError::new(
                    "in_use",
                    "An orchestrator subtask is running in this worktree. Wait for it to end.",
                ));
            }
            // Fechar aba é da interface: quem chama fecha antes, vendo o que está nela.
            let tabs = crate::app::worktrees::tabs_under(&folders, &found.path);
            if !tabs.is_empty() {
                let ids: Vec<String> = tabs.iter().map(|t| short_id(t.session)).collect();
                return Err(ApiError::new(
                    "terminals_open",
                    format!(
                        "Terminals are open in this worktree: {}. Close them first with close_terminal.",
                        ids.join(", ")
                    ),
                ));
            }
            if found.unreadable {
                return Err(ApiError::failed(
                    "Git could not read this worktree, so what would be lost is unknown. Nothing was removed.",
                ));
            }
            if found.dirty > 0 && !discard {
                return Err(ApiError::new(
                    "uncommitted_files",
                    format!(
                        "{} files are not committed. Commit them, or use discard_changes only if the person agrees to lose them.",
                        found.dirty
                    ),
                ));
            }
            // `discard_changes` fala de arquivos: commits soltos não vão junto sem ninguém dizer.
            if worktree_close::has_loose_commits(&overview.root, found).map_err(failed)? {
                return Err(ApiError::new(
                    "loose_commits",
                    "Its HEAD is detached and has commits that no branch keeps. Create a branch there first, with git switch -c NAME.",
                ));
            }
            let (prs, _) = pull_requests(&overview);
            let fate = fate_of(&overview, found, &prs);
            worktree_close::finish(&overview.root, found, fate, discard).map_err(failed)?;
            Ok(json!({
                "removed": found.path,
                "branch": found.branch,
                "branch_deleted": fate == BranchFate::Deleted,
            }))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn work_at(path: &str, branch: Option<&str>) -> OpenWork {
        OpenWork {
            path: PathBuf::from(path),
            branch: branch.map(str::to_string),
            head: "abc".into(),
            ..OpenWork::default()
        }
    }

    #[test]
    fn a_worktree_is_found_by_branch_folder_or_name() {
        let overview = Overview {
            works: vec![
                work_at("/x/loja-login", Some("orbit/login")),
                work_at("/x/loja-solta", None),
                work_at("/y/loja-solta", Some("outra")),
            ],
            ..Overview::default()
        };
        let path = |raw: &str| pick_work(&overview, raw).map(|w| w.path.display().to_string());
        assert_eq!(path("orbit/login").unwrap(), "/x/loja-login");
        assert_eq!(path("/x/loja-solta").unwrap(), "/x/loja-solta");
        assert_eq!(path("loja-login").unwrap(), "/x/loja-login");
        // Duas pastas com o mesmo nome: não escolhe por conta própria.
        assert!(path("loja-solta").is_err());
        assert!(path("login").is_err());
    }

    #[test]
    fn requests_show_who_has_them() {
        let now = Utc::now();
        let session = SessionId::from_u128(0xabcd_ef01 << 96);
        let mut task = QueueTask {
            id: 3,
            workspace: WorkspaceId::from_u128(1),
            text: "teste".into(),
            target: None,
            origin: None,
            state: TaskState::Waiting,
        };
        let out = request_json(&task);
        assert_eq!(
            (&out["request"], &out["state"]),
            (&json!(3), &json!("waiting"))
        );
        assert!(out["terminal"].is_null());
        task.state = TaskState::Running {
            session,
            since: now,
        };
        let out = request_json(&task);
        assert_eq!(out["state"], "running");
        assert_eq!(out["terminal"], short_id(session));
    }
}
