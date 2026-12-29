//! Automatic split of a request into tasks, and the model of each task.
//!
//! The Orchestrator already knows how to plan, run and hand results over between steps. This
//! module decides when a request sent straight to an agent deserves that, without calling any
//! model ([`assess`]), asks the planner for a leaner plan ([`auto_planning_prompt`],
//! [`parse_auto_plan`]) and picks the model of each task ([`route`]). Pure logic, no processes.

use serde::{Deserialize, Serialize};

use crate::agent::AgentKind;
use crate::orchestrator::OrchestratorProvider;
use crate::orchestrator_manual::ManualEntry;
use crate::orchestrator_plan::{
    model_for, parse_plan, planning_prompt, ModelChoice, Plan, PlanError, PlanSubtask, TaskTier,
    AUTO_MODEL,
};
use crate::text_fold::{fold, starts_word};

/// Most tasks asked of the planner.
pub const MAX_AUTO_TASKS: usize = 6;
/// A longer plan than this means the planner did not follow the request.
const MAX_ACCEPTED_TASKS: usize = 10;
/// Id of the closing task added to a plan that ends in several places.
pub const FINAL_TASK_ID: &str = "final";
/// Score from which a request is split.
const MEDIUM_SCORE: u32 = 3;
const COMPLEX_SCORE: u32 = 5;

/// `[auto_tasks]` in `config.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AutoTasksSettings {
    /// Split complex requests into tasks. Off by default: it runs more agents.
    pub enabled: bool,
    /// Pick the model of each task by its complexity. Off = the default model in all of them.
    pub pick_model: bool,
    /// Models that replace the ones Orbit would pick.
    #[serde(skip_serializing_if = "TierModels::is_empty")]
    pub models: TierModels,
}

impl Default for AutoTasksSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            pick_model: true,
            models: TierModels::default(),
        }
    }
}

impl AutoTasksSettings {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// Drops models that point at an unknown provider or have no name.
    pub fn sanitized(mut self) -> Self {
        for &tier in TaskTier::ALL {
            let entry = self.models.get(tier).and_then(ManualEntry::resolved);
            let entry = entry.map(|(kind, model)| ManualEntry::new(kind, &model));
            self.models.set(tier, entry);
        }
        self
    }
}

/// Model chosen by the person for each profile; `None` = picked by Orbit.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TierModels {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub light: Option<ManualEntry>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub standard: Option<ManualEntry>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub heavy: Option<ManualEntry>,
}

impl TierModels {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    pub fn get(&self, tier: TaskTier) -> Option<&ManualEntry> {
        match tier {
            TaskTier::Light => self.light.as_ref(),
            TaskTier::Standard => self.standard.as_ref(),
            TaskTier::Heavy => self.heavy.as_ref(),
        }
    }

    pub fn set(&mut self, tier: TaskTier, entry: Option<ManualEntry>) {
        match tier {
            TaskTier::Light => self.light = entry,
            TaskTier::Standard => self.standard = entry,
            TaskTier::Heavy => self.heavy = entry,
        }
    }
}

/// How much work a request asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum RequestSize {
    /// One direct step: goes to the agent as it is.
    Simple,
    Medium,
    Complex,
}

impl RequestSize {
    pub fn splits(self) -> bool {
        self != Self::Simple
    }
}

/// Kinds of work, by the beginning of the words that ask for them (Portuguese and English,
/// lowercase, without accents). A word ending in `$` has to match whole.
const ACTIONS: &[&[&str]] = &[
    &[
        "crie$",
        "criar$",
        "adicion",
        "acrescent",
        "implement",
        "construa$",
        "construir$",
        "desenvolva$",
        "desenvolver$",
        "create$",
        "add$",
        "adding$",
        "build$",
        "develop$",
    ],
    &[
        "corrij", "corrig", "consert", "arrum", "fix$", "fixing$", "repair",
    ],
    &[
        "refator",
        "refactor",
        "reescrev",
        "rewrite$",
        "reorganiz",
        "extraia$",
        "extract$",
        "simplifi",
    ],
    &[
        "teste$", "testes$", "testar$", "tests$", "test$", "testing$",
    ],
    &[
        "documente$",
        "documentar$",
        "documentacao$",
        "document$",
        "documentation$",
        "docs$",
        "readme$",
        "changelog$",
    ],
    &[
        "pesquis",
        "investig",
        "analis",
        "analyz",
        "audit",
        "mapeie$",
        "mapear$",
        "research$",
        "compare$",
        "comparar$",
        "explore$",
        "explorar$",
    ],
    &[
        "revise$",
        "revisar$",
        "review$",
        "valide$",
        "validar$",
        "validate$",
        "verifique$",
        "verificar$",
        "verify$",
    ],
    &[
        "migr",
        "converta$",
        "converter$",
        "convert$",
        "atualize$",
        "atualizar$",
        "update$",
        "upgrade$",
    ],
    &[
        "integre$",
        "integrar$",
        "integrate$",
        "conecte$",
        "conectar$",
        "connect$",
    ],
    &["otimiz", "optimiz", "acelere$", "acelerar$"],
    &[
        "projete$",
        "projetar$",
        "desenhe$",
        "desenhar$",
        "redesenh",
        "design$",
        "redesign$",
        "planeje$",
        "planejar$",
    ],
    &[
        "configure$",
        "configurar$",
        "deploy$",
        "publique$",
        "publicar$",
        "publish$",
        "automatize$",
        "automatizar$",
        "automate$",
    ],
    &[
        "remova$", "remover$", "remove$", "apague$", "apagar$", "delete$", "elimin",
    ],
];

/// Words that put one step after another. Like every phrase below, it counts at the start of a
/// word.
const SEQUENCE: &[&str] = &[
    "depois",
    "em seguida",
    "por fim",
    "alem disso",
    "ao final",
    "no final",
    "then ",
    "after that",
    "afterwards",
    "finally",
    "as well as",
    "in addition",
];

/// Words that widen the request to a whole area.
const SCOPE: &[&str] = &[
    "ponta a ponta",
    "do zero",
    "projeto inteiro",
    "app inteiro",
    "todo o projeto",
    "todo o codigo",
    "todas as telas",
    "todos os modulos",
    "sistema completo",
    "arquitetura",
    "end to end",
    "end-to-end",
    "from scratch",
    "whole project",
    "whole app",
    "entire",
    "codebase",
    "all modules",
    "all screens",
    "architecture",
];

/// The request leans on what was said before, which a task does not see.
const CONVERSATION: &[&str] = &[
    "voce fez",
    "voce disse",
    "voce sugeriu",
    "voce acabou",
    "voce mencionou",
    "como combinamos",
    "conversamos",
    "que eu pedi antes",
    "sua sugestao",
    "seu plano",
    "sua resposta",
    "you did",
    "you said",
    "you suggested",
    "you just",
    "you mentioned",
    "we discussed",
    "your suggestion",
    "your plan",
    "your answer",
    "your last",
];

/// Short messages that only continue the conversation start like this.
const CONTINUES: &[&str] = &[
    "continu",
    "agora ",
    "ok ",
    "ok,",
    "sim ",
    "sim,",
    "nao,",
    "isso",
    "tambem",
    "now ",
    "yes",
    "no,",
    "also ",
    "go on",
    "keep going",
    "prossiga",
];

const DO_NOT_SPLIT: &[&str] = &[
    "nao divid",
    "nao quebr",
    "sem dividir",
    "sem quebrar",
    "don't split",
    "do not split",
    "don't break",
    "do not break",
    "without splitting",
];

const DO_SPLIT: &[&str] = &[
    "divida em t",
    "dividir em t",
    "quebre em t",
    "quebrar em t",
    "divida em etapas",
    "quebre em etapas",
    "split into task",
    "split it into",
    "split this into",
    "break it into",
    "break this into",
    "break it down",
    "break this down",
];

/// What the person says about the request itself comes at one of its ends; in the middle of a long
/// text, the same words are part of the work being described.
const EDGE_CHARS: usize = 300;

/// Longest message still read as a reply to the agent.
const REPLY_CHARS: usize = 200;

/// Decides, without calling a model, whether `request` is worth splitting. In doubt the request
/// stays whole: the agent it was sent to can always do it alone.
pub fn assess(request: &str) -> RequestSize {
    let request = request.trim();
    // Commands of the CLI and of the terminal, and what only the agent's own screen has.
    if request.starts_with(['/', '!', '#']) || request.contains("[Image #") {
        return RequestSize::Simple;
    }
    let text = fold(&without_code(request)).replace('\u{2019}', "'");
    let has = |words: &[&str]| words.iter().any(|w| starts_word(&text, w));
    let edges = edges(&text);
    let says = |words: &[&str]| words.iter().any(|w| starts_word(&edges, w));
    if says(DO_NOT_SPLIT) || says(CONVERSATION) {
        return RequestSize::Simple;
    }
    if says(DO_SPLIT) {
        return RequestSize::Complex;
    }
    if text.chars().count() <= REPLY_CHARS && CONTINUES.iter().any(|w| text.starts_with(w)) {
        return RequestSize::Simple;
    }
    let words: Vec<&str> = text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    let mut score = match actions(&words) {
        0 | 1 => 0,
        2 => 1,
        3 => 3,
        _ => 4,
    };
    score += match list_items(&text) {
        0 | 1 => 0,
        2 => 1,
        3 | 4 => 2,
        _ => 3,
    };
    score += u32::from(has(SEQUENCE));
    score += u32::from(has(SCOPE));
    score += match words.len() {
        0..=59 => 0,
        60..=179 => 1,
        _ => 2,
    };
    // A long report about a single thing is still a single thing.
    if actions(&words) < 2 && list_items(&text) < 3 {
        score = score.min(MEDIUM_SCORE - 1);
    }
    match score {
        COMPLEX_SCORE.. => RequestSize::Complex,
        MEDIUM_SCORE.. => RequestSize::Medium,
        _ => RequestSize::Simple,
    }
}

/// `text` without fenced blocks: pasted code and logs say nothing about the size of the work. A
/// request that is one single block keeps it.
fn without_code(text: &str) -> String {
    let mut out = String::new();
    let mut inside = false;
    for line in text.lines() {
        if line.trim_start().starts_with("```") {
            inside = !inside;
        } else if !inside {
            out.push_str(line);
            out.push('\n');
        }
    }
    if out.trim().is_empty() {
        text.replace("```", "")
    } else {
        out
    }
}

/// The first and the last [`EDGE_CHARS`] of `text`, or all of it when it is short.
fn edges(text: &str) -> String {
    let text = text.trim();
    let total = text.chars().count();
    if total <= EDGE_CHARS * 2 {
        return text.to_string();
    }
    let start: String = text.chars().take(EDGE_CHARS).collect();
    let end: String = text.chars().skip(total - EDGE_CHARS).collect();
    format!("{start}\n{end}")
}

/// Different kinds of work asked for.
fn actions(words: &[&str]) -> usize {
    let asked = |stem: &&str| match stem.strip_suffix('$') {
        Some(whole) => words.contains(&whole),
        None => words.iter().any(|w| w.starts_with(*stem)),
    };
    ACTIONS
        .iter()
        .filter(|stems| stems.iter().any(asked))
        .count()
}

/// Lines of a list with something written in them.
fn list_items(text: &str) -> usize {
    text.lines()
        .filter(|line| {
            let line = line.trim_start();
            let digits = line.chars().take_while(char::is_ascii_digit).count();
            let rest = if digits > 0 {
                line[digits..].strip_prefix(['.', ')'])
            } else {
                line.strip_prefix(['-', '*', '•'])
            };
            rest.is_some_and(|r| r.starts_with(' ') && r.trim().chars().count() >= 8)
        })
        .count()
}

/// Prompt of the planner: the Orchestrator's, plus when not to split and how little each task
/// may count on.
pub fn auto_planning_prompt(request: &str, providers: &[OrchestratorProvider]) -> String {
    format!(
        "{}\n\n\
This request was sent to a single agent, so first decide whether splitting it helps. Reply with \
{{\"subtasks\":[]}} when one agent would do it well in one step, or when it depends on an earlier \
conversation that is not here.\n\
Otherwise use the fewest subtasks that help, at most {MAX_AUTO_TASKS}:\n\
- Each subtask runs in a new session that sees only its own prompt and the outcome of the \
subtasks in depends_on. Put every requirement it needs in its prompt.\n\
- Give each one \"context\": the files or folders it should start from, at most 8, and nothing \
it can do without.\n\
- Subtasks that change the same files must depend on each other.\n\
- light: search, summary, one-off edit, boilerplate, parsing. standard: a feature, a local \
refactor, tests. heavy: architecture, hard debugging, final review.\n\
- The last subtask depends on the others, checks that everything works together and answers the \
person.\n\
Only read what you need to plan, and change nothing.",
        planning_prompt(request, providers)
    )
}

/// Why a request goes to the agent whole after all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoSplit {
    /// The planner saw a single step.
    OneStep,
    /// The answer of the planner is of no use.
    Invalid(PlanError),
    TooMany(usize),
}

/// Reads the planner's answer. A plan with several endings gets a closing task.
pub fn parse_auto_plan(raw: &str) -> Result<Plan, NoSplit> {
    let plan = match parse_plan(raw) {
        Err(PlanError::Empty) => return Err(NoSplit::OneStep),
        other => other.map_err(NoSplit::Invalid)?,
    };
    match plan.subtasks.len() {
        1 => Err(NoSplit::OneStep),
        n if n > MAX_ACCEPTED_TASKS => Err(NoSplit::TooMany(n)),
        _ => Ok(with_final_task(plan)),
    }
}

/// Adds a task that joins the others, when the plan does not already end in a single one.
fn with_final_task(mut plan: Plan) -> Plan {
    let is_needed = |id: &str| {
        plan.subtasks
            .iter()
            .any(|t| t.depends_on.iter().any(|d| d == id))
    };
    let endings: Vec<String> = plan
        .subtasks
        .iter()
        .filter(|t| !is_needed(&t.id))
        .map(|t| t.id.clone())
        .collect();
    if endings.len() < 2 || plan.subtasks.iter().any(|t| t.id == FINAL_TASK_ID) {
        return plan;
    }
    let changes_code = plan.subtasks.iter().any(|t| t.changes_code);
    plan.subtasks.push(PlanSubtask {
        id: FINAL_TASK_ID.to_string(),
        title: crate::i18n::tr("Revisar e juntar o resultado").to_string(),
        prompt: "The previous tasks were done by separate agents. Check that their results work \
together and fix what does not. Then write the final answer for the person: what was done, what \
was found and anything left open, in the language of the outcomes below."
            .to_string(),
        tier: TaskTier::Heavy,
        depends_on: endings,
        changes_code,
        ..PlanSubtask::default()
    });
    plan
}

/// The task that closes `plan`: its answer is what the person reads.
pub fn final_task(plan: &Plan) -> Option<&PlanSubtask> {
    let needed = |id: &str| {
        plan.subtasks
            .iter()
            .any(|t| t.depends_on.iter().any(|d| d == id))
    };
    let mut endings = plan.subtasks.iter().filter(|t| !needed(&t.id));
    let last = endings.next()?;
    endings.next().is_none().then_some(last)
}

/// `prompt` with the files the task should start from.
pub fn with_scope(prompt: &str, context: &[String]) -> String {
    let files: Vec<String> = context
        .iter()
        .map(|c| c.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|c| !c.is_empty())
        .take(8)
        .map(|c| format!("- {c}"))
        .collect();
    if files.is_empty() {
        return prompt.to_string();
    }
    format!(
        "{prompt}\n\nStart from these files or folders and open others only when you need them:\n{}",
        files.join("\n")
    )
}

/// Provider and model that run a task.
pub type Route = (AgentKind, ModelChoice);

/// The default model of the person in `kind`: `chosen`, or whatever the CLI is set to.
pub fn default_route(kind: AgentKind, chosen: Option<&str>) -> Route {
    let model = chosen
        .map(str::trim)
        .filter(|m| crate::agent_options::is_model_name(m))
        .unwrap_or(AUTO_MODEL);
    let choice = ModelChoice {
        model: model.to_string(),
        effort: None,
    };
    (kind, choice)
}

/// Model of a task of `tier`. In order: the default when the choice is off, the person's own
/// model for the profile when its CLI is installed, the profile's model in the default provider.
/// A provider with a single model gives the default one.
pub fn route(
    settings: &AutoTasksSettings,
    tier: TaskTier,
    default: &Route,
    available: &[AgentKind],
) -> Route {
    if !settings.pick_model {
        return default.clone();
    }
    let own = settings.models.get(tier).and_then(ManualEntry::resolved);
    if let Some(own) = own.filter(|(kind, _)| available.contains(kind)) {
        return own;
    }
    let choice = model_for(default.0, tier);
    if choice.model == AUTO_MODEL {
        return default.clone();
    }
    (default.0, choice)
}

/// Whether the end of a failed run says that the model itself could not be used (not in the
/// account, no credits, not signed in), so that the default model is worth a try.
pub fn is_model_error(output: &str) -> bool {
    const SIGNS: &[&str] = &[
        "issue with the selected model",
        "model not found",
        "model_not_found",
        "unknown model",
        "invalid model",
        "unsupported model",
        "model is not supported",
        "not have access to",
        "may not exist or you may not have",
        "not_found_error",
        "permission_error",
        "authentication_error",
        "invalid api key",
        "please run /login",
        "not logged in",
        "credit balance is too low",
        "insufficient_quota",
        "deploymentnotfound",
    ];
    let lines: Vec<&str> = output.lines().rev().take(15).collect();
    let text = fold(&lines.join("\n"));
    SIGNS.iter().any(|sign| text.contains(sign))
}

#[cfg(test)]
mod tests;
