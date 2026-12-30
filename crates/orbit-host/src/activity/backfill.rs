//! One-time import of what happened before the activity record existed: the conversations of the
//! cost history and the committed nodes of the Flow history. Never the Git log, because Orbit
//! cannot tell which old commits it made.
//!
//! Everything is read in a thread of its own, so neither the caller nor live recording waits.
//! The recorder thread then applies the result as a single change.

use std::fs::File;
use std::io::{BufRead, BufReader};

use chrono::{DateTime, Utc};
use orbit_core::agent_costs::{UsageHistory, UsageRecord};
use orbit_core::agent_usage::{find_claude_transcript, ClaudeUsageReader, SessionUsage};
use orbit_core::orchestrator_history::{load_runs_in, OrchestratorRunRecord, SubtaskRecord};
use orbit_core::AgentKind;

use super::capture::{flow_entry, folder_project, repository, resolve, Project};
use super::*;

/// Where to look for older data.
#[derive(Debug, Clone, Default)]
pub struct BackfillSources {
    /// The cost history file.
    pub usage_history: PathBuf,
    /// Folder with the Flow runs.
    pub runs: PathBuf,
    /// Claude Code configuration folders.
    pub claude_dirs: Vec<PathBuf>,
    /// Folder of each known tab.
    pub tabs: HashMap<SessionId, PathBuf>,
    /// Name and folder of each project; the cost history only stores the name.
    pub folders: Vec<(String, PathBuf)>,
}

impl ActivityHandle {
    /// Starts the backfill in the background, unless recording is off. The thread ends at once
    /// if it already ran or the record was cleared, and returns whether it imported anything
    /// new. Turning recording off while it reads cancels it; the next start tries again.
    pub fn backfill(&self, sources: BackfillSources) -> Option<JoinHandle<bool>> {
        if !self.enabled() {
            return None;
        }
        let handle = self.clone();
        std::thread::Builder::new()
            .name("orbit-activity-backfill".to_string())
            .spawn(move || handle.run_backfill(sources).unwrap_or(false))
            .map_err(|err| eprintln!("orbit: activity backfill: {err}"))
            .ok()
    }

    fn run_backfill(&self, sources: BackfillSources) -> Option<bool> {
        let epoch = self.backfill_epoch()?;
        let items = Gather::new(self, sources).run()?;
        self.apply_backfill(epoch, items)
    }

    pub(super) fn backfill_epoch(&self) -> Option<u64> {
        let (reply, answer) = channel();
        self.send(Msg::BackfillStart(reply));
        answer.recv().ok()?
    }

    pub(super) fn apply_backfill(&self, epoch: u64, items: Vec<BackfillItem>) -> Option<bool> {
        if !self.enabled() {
            return None;
        }
        let (reply, answer) = channel();
        self.send(Msg::Backfill(epoch, items, reply));
        answer.recv().ok()
    }
}

struct Gather<'a> {
    handle: &'a ActivityHandle,
    sources: BackfillSources,
    projects: HashMap<PathBuf, Option<Project>>,
}

impl<'a> Gather<'a> {
    fn new(handle: &'a ActivityHandle, sources: BackfillSources) -> Self {
        Self {
            handle,
            sources,
            projects: HashMap::new(),
        }
    }

    /// `None` when recording was turned off meanwhile.
    fn run(mut self) -> Option<Vec<BackfillItem>> {
        let mut items = Vec::new();
        for record in UsageHistory::load(&self.sources.usage_history).records {
            if !self.handle.enabled() {
                return None;
            }
            self.conversation(&record, &mut items);
        }
        let runs = load_runs_in(&self.sources.runs);
        if runs.iter().any(|run| committed(run).next().is_some()) {
            let repositories = self.repositories();
            for run in &runs {
                if !self.handle.enabled() {
                    return None;
                }
                flow_nodes(run, &repositories, &mut items);
            }
        }
        Some(items)
    }

    fn project(&mut self, folder: &Path) -> Option<Project> {
        self.projects
            .entry(folder.to_path_buf())
            .or_insert_with(|| repository(folder).or_else(|| folder_project(folder)))
            .clone()
    }

    fn conversation(&mut self, record: &UsageRecord, items: &mut Vec<BackfillItem>) {
        let transcript = self.transcript(record);
        let (cwd, usage) = transcript.map_or((None, None), |(cwd, usage)| (cwd, Some(usage)));
        // The folder of the tab is what live recording uses.
        let folders = [
            self.sources.tabs.get(&record.tab).cloned(),
            cwd,
            self.named_folder(&record.project),
        ];
        let found = folders
            .into_iter()
            .flatten()
            .find_map(|folder| self.project(&folder));
        let Some(project) = found else {
            return;
        };
        let last = local_day(record.updated_at);
        let mut push = |day: NaiveDate, usage: DayUsage, total: bool| {
            if usage == DayUsage::default() {
                return;
            }
            let mut entry = SourceEntry::new(day, project.key.clone());
            entry.stats.tokens = usage.tokens;
            entry.stats.cost_micros = usage.cost_micros;
            let id = format!("conv:{}:{day}", record.id);
            items.push(item(id, entry, &project, total.then(|| record.id.clone())));
        };
        match usage.filter(|usage| !usage.by_day.is_empty()) {
            // Days before Orbit saw the conversation, or after, were not spent in Orbit.
            Some(usage) => {
                let first = local_day(record.started_at);
                for (day, models) in &usage.by_day {
                    if (first..=last).contains(day) {
                        push(*day, DayUsage::of_models(models), false);
                    }
                }
            }
            None => {
                // Live recording estimates Claude and takes what the other agents report.
                let estimated = record
                    .estimated_usd
                    .filter(|_| record.agent == AgentKind::Claude);
                let cost = estimated.or_else(|| record.cost().map(|(usd, _)| usd));
                let usage = DayUsage {
                    tokens: record.tokens.total(),
                    cost_micros: (cost.unwrap_or(0.0) * 1e6) as u64,
                };
                push(last, usage, true);
            }
        }
    }

    /// Folder and usage of the transcript, when it still exists and can be read.
    fn transcript(&self, record: &UsageRecord) -> Option<(Option<PathBuf>, SessionUsage)> {
        if record.agent != AgentKind::Claude {
            return None;
        }
        let id = record.id.parse().ok()?;
        let path = self
            .sources
            .claude_dirs
            .iter()
            .find_map(|dir| find_claude_transcript(dir, id))?;
        read_transcript(&path).ok()
    }

    /// The project with this name, unless two different folders share it.
    fn named_folder(&self, name: &str) -> Option<PathBuf> {
        let mut found = self
            .sources
            .folders
            .iter()
            .filter(|(other, _)| other == name)
            .map(|(_, folder)| folder);
        let folder = found.next()?;
        found.all(|other| other == folder).then(|| folder.clone())
    }

    fn repositories(&mut self) -> Vec<Project> {
        let folders: Vec<PathBuf> = self
            .sources
            .folders
            .iter()
            .map(|(_, folder)| folder)
            .chain(self.sources.tabs.values())
            .cloned()
            .collect();
        let mut seen = HashSet::new();
        folders
            .iter()
            .filter_map(|folder| self.project(folder))
            .filter(|project| project.repo && seen.insert(project.key.0.clone()))
            .collect()
    }
}

fn item(
    id: String,
    entry: SourceEntry,
    project: &Project,
    total_of: Option<String>,
) -> BackfillItem {
    BackfillItem {
        id,
        entry,
        total_of,
        name: project.name.clone(),
        parent: project.parent.clone(),
    }
}

fn local_day(at: DateTime<Utc>) -> NaiveDate {
    at.with_timezone(&Local).date_naive()
}

/// Reads a whole transcript line by line. A line that is not valid is ignored.
fn read_transcript(path: &Path) -> io::Result<(Option<PathBuf>, SessionUsage)> {
    let mut file = BufReader::new(File::open(path)?);
    let mut reader = ClaudeUsageReader::default();
    let mut cwd = None;
    let mut line = Vec::new();
    while file.read_until(b'\n', &mut line)? > 0 {
        if cwd.is_none() {
            cwd = serde_json::from_slice::<serde_json::Value>(&line)
                .ok()
                .and_then(|value| value["cwd"].as_str().map(PathBuf::from));
        }
        reader.feed(&line);
        line.clear();
    }
    Ok((cwd, reader.summary()))
}

/// Nodes of a run that made a commit, with the commit.
fn committed(run: &OrchestratorRunRecord) -> impl Iterator<Item = (&SubtaskRecord, &str)> {
    run.subtasks.iter().filter_map(|node| {
        let commit = node.outcome.as_ref()?.commit.as_deref()?;
        Some((node, commit))
    })
}

/// The history does not say where a run happened: it belongs to the project that has the commit.
fn flow_nodes(run: &OrchestratorRunRecord, projects: &[Project], items: &mut Vec<BackfillItem>) {
    for (node, commit) in committed(run) {
        let (Some(day), Some(project)) = (
            node_day(run, node),
            projects
                .iter()
                .find(|project| resolve(&project.root, commit).is_some()),
        ) else {
            continue;
        };
        let files = node
            .outcome
            .as_ref()
            .map(|outcome| outcome.files.clone())
            .unwrap_or_default();
        let entry = flow_entry(project, files, day);
        let id = format!("flow:{}:{}", run.id, node.id);
        items.push(item(id, entry, project, None));
    }
}

/// Local day the node finished; the end or the start of the run when its times are unknown.
fn node_day(run: &OrchestratorRunRecord, node: &SubtaskRecord) -> Option<NaiveDate> {
    let parse = |text: &str| DateTime::parse_from_rfc3339(text).ok();
    let started = parse(&run.started_at);
    let finished = started.zip(node.start_ms).and_then(|(at, start)| {
        let ms = start.saturating_add(node.duration_ms.unwrap_or(0));
        at.checked_add_signed(chrono::Duration::try_milliseconds(i64::try_from(ms).ok()?)?)
    });
    let at = finished
        .or_else(|| run.finished_at.as_deref().and_then(parse))
        .or(started)?;
    Some(local_day(at.with_timezone(&Utc)))
}
