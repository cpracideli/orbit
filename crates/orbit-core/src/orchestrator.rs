//! Provider registry for the model orchestrator.
//!
//! Providers are the local agent CLIs already known to [`crate::agent`]. This
//! module is pure: it only combines detection results with the user's saved
//! choice, so it is trivially testable.

use std::path::PathBuf;

use crate::agent::{AgentKind, DetectedAgent};
use crate::custom_agents::CustomAgent;

/// A provider the orchestrator can use, with its availability on this machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrchestratorProvider {
    /// CLI, or for a custom agent the CLI whose headless command line it accepts.
    pub kind: AgentKind,
    /// Stable identifier persisted in `config.toml` (`claude`, `codex`, ... or the id of a
    /// custom agent, which is never one of those).
    pub id: String,
    pub name: String,
    pub resolved_path: Option<PathBuf>,
    pub available: bool,
    /// Arguments of a custom agent's command, which go before the headless ones.
    pub base_args: Vec<String>,
    /// Registered by the user in Settings > Agents.
    pub custom: bool,
}

/// All known providers in default priority order, flagged by availability.
pub fn orchestrator_providers(detected: &[DetectedAgent]) -> Vec<OrchestratorProvider> {
    AgentKind::ALL
        .iter()
        .map(|&kind| {
            let resolved_path = detected
                .iter()
                .find(|d| d.kind == kind)
                .and_then(|d| d.resolved_path.clone());
            OrchestratorProvider {
                kind,
                id: kind.id().to_string(),
                name: kind.display_name().to_string(),
                available: resolved_path.is_some(),
                resolved_path,
                base_args: Vec::new(),
                custom: false,
            }
        })
        .collect()
}

/// [`orchestrator_providers`] followed by the custom agents that can run headless, each with
/// the path of its program (`None` when it was not found).
pub fn orchestrator_providers_with_custom(
    detected: &[DetectedAgent],
    custom: &[(CustomAgent, Option<PathBuf>)],
) -> Vec<OrchestratorProvider> {
    let mut providers = orchestrator_providers(detected);
    providers.extend(custom.iter().filter_map(|(agent, path)| {
        // Registering an agent already refuses these ids.
        if AgentKind::from_id(&agent.id).is_some() {
            return None;
        }
        let kind = agent.headless_kind()?;
        let (_, base_args) = agent.program_and_args()?;
        // Nodes run in other folders, where a relative path would point elsewhere.
        let resolved_path = path
            .as_ref()
            .map(|p| std::path::absolute(p).unwrap_or_else(|_| p.clone()));
        Some(OrchestratorProvider {
            kind,
            id: agent.id.clone(),
            name: agent.name.clone(),
            available: resolved_path.is_some(),
            resolved_path,
            base_args,
            custom: true,
        })
    }));
    providers
}

/// Resolve the active provider. A saved choice wins only when it is a known and
/// available provider; otherwise falls back to the first available one in
/// default order (`claude`, `codex`, `agy`, ...).
pub fn resolve_active_provider<'a>(
    providers: &'a [OrchestratorProvider],
    saved: Option<&str>,
) -> Option<&'a OrchestratorProvider> {
    saved
        .map(str::trim)
        .and_then(|id| {
            providers
                .iter()
                .find(|p| p.available && p.id.eq_ignore_ascii_case(id))
        })
        .or_else(|| providers.iter().find(|p| p.available))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn detected(kinds: &[AgentKind]) -> Vec<DetectedAgent> {
        AgentKind::ALL
            .iter()
            .map(|&k| {
                let path = kinds
                    .contains(&k)
                    .then(|| PathBuf::from(format!("/usr/bin/{}", k.id())));
                DetectedAgent::new(k, path)
            })
            .collect()
    }

    #[test]
    fn lists_every_provider_with_availability_in_order() {
        let list = orchestrator_providers(&detected(&[AgentKind::Codex, AgentKind::Agy]));
        let ids: Vec<_> = list.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(
            ids,
            ["claude", "codex", "agy", "copilot", "opencode", "qwen"]
        );
        let avail: Vec<_> = list.iter().map(|p| p.available).collect();
        assert_eq!(avail, [false, true, true, false, false, false]);
        assert_eq!(list[0].name, "Claude Code");
        assert!(list[1].resolved_path.is_some());
    }

    #[test]
    fn empty_detection_marks_all_unavailable() {
        let list = orchestrator_providers(&[]);
        assert_eq!(list.len(), AgentKind::ALL.len());
        assert!(list.iter().all(|p| !p.available));
        assert!(resolve_active_provider(&list, Some("claude")).is_none());
    }

    #[test]
    fn default_is_first_available_in_order() {
        let list = orchestrator_providers(&detected(&[AgentKind::Agy, AgentKind::Codex]));
        assert_eq!(resolve_active_provider(&list, None).unwrap().id, "codex");
    }

    #[test]
    fn saved_choice_wins_when_available() {
        let list = orchestrator_providers(&detected(&[AgentKind::Claude, AgentKind::Agy]));
        assert_eq!(
            resolve_active_provider(&list, Some(" Agy ")).unwrap().id,
            "agy"
        );
    }

    fn custom(name: &str, command: &str, found: bool) -> (CustomAgent, Option<PathBuf>) {
        let agent = crate::custom_agents::validate_new(name, command, &[]).unwrap();
        (agent, found.then(|| PathBuf::from("/opt/own")))
    }

    #[test]
    fn custom_agents_follow_the_built_in_ones() {
        let mut wrapper = custom("Wrapper", "my-wrapper --profile 'a b'", true);
        wrapper.0.claude = true;
        let list = orchestrator_providers_with_custom(
            &detected(&[AgentKind::Codex]),
            &[
                wrapper,
                custom("Work", "codex-work --profile work", false),
                custom("Aider", "aider --yes", true),
            ],
        );
        let own = &list[AgentKind::ALL.len()..];
        // Aider speaks no known protocol.
        assert_eq!(own.len(), 2);
        assert!(own.iter().all(|p| p.custom));
        assert_eq!(
            (own[0].id.as_str(), own[0].kind),
            ("wrapper", AgentKind::Claude)
        );
        assert_eq!(own[0].name, "Wrapper");
        assert_eq!(own[0].base_args, ["--profile", "a b"]);
        assert!(own[0].available && own[0].resolved_path.is_some());
        assert_eq!(
            (own[1].id.as_str(), own[1].kind),
            ("work", AgentKind::Codex)
        );
        assert!(!own[1].available);
        assert!(list[..AgentKind::ALL.len()]
            .iter()
            .all(|p| !p.custom && p.base_args.is_empty()));
    }

    #[test]
    fn a_saved_custom_agent_is_resolved_by_its_id() {
        let builtin = detected(&[AgentKind::Claude]);
        let own = |found| [custom("Claude Work", "claude-work", found)];
        let list = orchestrator_providers_with_custom(&builtin, &own(true));
        let id = |list: &[OrchestratorProvider], saved| {
            resolve_active_provider(list, saved).map(|p| p.id.clone())
        };
        assert_eq!(id(&list, Some(" Claude-Work ")).unwrap(), "claude-work");
        assert_eq!(id(&list, Some("claude")).unwrap(), "claude");
        // A saved choice does not leave the built-in default behind when it is missing.
        assert_eq!(id(&list, None).unwrap(), "claude");
        let gone = orchestrator_providers_with_custom(&builtin, &own(false));
        assert_eq!(id(&gone, Some("claude-work")).unwrap(), "claude");
        // With no built-in CLI, a custom one is enough.
        let only = orchestrator_providers_with_custom(&[], &own(true));
        assert_eq!(id(&only, None).unwrap(), "claude-work");
    }

    #[test]
    fn invalid_or_unavailable_saved_choice_falls_back() {
        let list = orchestrator_providers(&detected(&[AgentKind::Codex, AgentKind::Agy]));
        assert_eq!(
            resolve_active_provider(&list, Some("nope")).unwrap().id,
            "codex"
        );
        assert_eq!(
            resolve_active_provider(&list, Some("claude")).unwrap().id,
            "codex"
        );
    }
}
