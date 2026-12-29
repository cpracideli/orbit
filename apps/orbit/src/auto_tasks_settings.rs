//! Configurações > Orquestrador: split of the requests sent to agents and the model of each task.

use iced::widget::{column, pick_list, toggler};
use iced::{Element, Length};
use orbit_core::auto_tasks::AutoTasksSettings;
use orbit_core::orchestrator_plan::AUTO_MODEL;
use orbit_core::{model_options, ManualEntry, TaskTier};

use crate::density::DensityMetrics;
use crate::i18n::tr;
use crate::orchestrator_ui::ProviderPick;
use crate::settings_ui;
use crate::theme::{self, ThemeTokens};

/// One change made in the section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AutoTasksEdit {
    Enabled(bool),
    PickModel(bool),
    Model(TaskTier, Option<ManualEntry>),
}

pub fn apply(settings: &mut AutoTasksSettings, edit: AutoTasksEdit) {
    match edit {
        AutoTasksEdit::Enabled(on) => settings.enabled = on,
        AutoTasksEdit::PickModel(on) => settings.pick_model = on,
        AutoTasksEdit::Model(tier, entry) => settings.models.set(tier, entry),
    }
}

/// Model of a profile in the list; `None` leaves the choice to Orbit.
#[derive(Debug, Clone, PartialEq, Eq)]
struct TierPick(Option<ManualEntry>);

impl std::fmt::Display for TierPick {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.0.as_ref().and_then(ManualEntry::resolved) {
            None => f.write_str(tr("Automático")),
            Some((kind, model)) if model.model == AUTO_MODEL => {
                write!(f, "{} · {}", kind.display_name(), tr("modelo padrão"))
            }
            Some((kind, model)) => write!(f, "{} · {model}", kind.display_name()),
        }
    }
}

/// The automatic choice first, then every model of the installed agents.
fn tier_picks(providers: &[ProviderPick]) -> Vec<TierPick> {
    let own = providers.iter().flat_map(|p| {
        model_options(p.kind)
            .into_iter()
            .map(|model| TierPick(Some(ManualEntry::new(p.kind, &model))))
    });
    std::iter::once(TierPick(None)).chain(own).collect()
}

/// Name and description of a profile.
fn tier_text(tier: TaskTier) -> (&'static str, &'static str) {
    match tier {
        TaskTier::Light => (
            "Econômico",
            "Tasks simples: buscar, resumir e fazer edições pontuais.",
        ),
        TaskTier::Standard => (
            "Balanceado",
            "Tasks comuns: implementar, refatorar e escrever testes. Também faz o plano.",
        ),
        TaskTier::Heavy => (
            "Avançado",
            "Tasks difíceis: arquitetura, bugs complicados e a revisão final.",
        ),
    }
}

/// The section body.
pub fn view<'a, M: Clone + 'a>(
    settings: &AutoTasksSettings,
    providers: Vec<ProviderPick>,
    narrow: bool,
    density: DensityMetrics,
    tokens: ThemeTokens,
    on_edit: impl Fn(AutoTasksEdit) -> M + Clone + 'a,
) -> Element<'a, M> {
    let toggle = |on: bool, edit: fn(bool) -> AutoTasksEdit| -> Element<'a, M> {
        let on_edit = on_edit.clone();
        toggler(on)
            .size(18)
            .on_toggle(move |on| on_edit(edit(on)))
            .into()
    };
    let mut rows = vec![
        settings_ui::settings_row(
            tr("Quebrar solicitações automaticamente em tasks"),
            tr("Pedidos grandes feitos a um agente viram um plano, e cada task roda à parte, em uma cópia do projeto. As mudanças só entram no projeto quando você traz. Usa mais do seu plano, porque roda mais agentes. Pedidos simples seguem direto."),
            toggle(settings.enabled, AutoTasksEdit::Enabled),
            false,
            density,
            tokens,
        ),
        settings_ui::settings_row(
            tr("Seleção automática de modelo por task"),
            tr("Escolhe o modelo pela dificuldade de cada task. Desligada, todas usam o modelo padrão do agente."),
            toggle(settings.pick_model, AutoTasksEdit::PickModel),
            false,
            density,
            tokens,
        ),
    ];
    if settings.pick_model {
        let picks = tier_picks(&providers);
        for &tier in TaskTier::ALL {
            let on_edit = on_edit.clone();
            let (label, description) = tier_text(tier);
            let model = pick_list(
                picks.clone(),
                Some(TierPick(settings.models.get(tier).cloned())),
                move |pick: TierPick| on_edit(AutoTasksEdit::Model(tier, pick.0)),
            )
            .text_size(12)
            .padding([5, 8])
            .width(Length::Fixed(220.0))
            .style(theme::settings_pick_list);
            rows.push(settings_ui::settings_row(
                tr(label),
                tr(description),
                model.into(),
                narrow,
                density,
                tokens,
            ));
        }
    }
    settings_ui::card(column![
        settings_ui::section_title(tr("Tasks automáticas"), tokens),
        settings_ui::hairline(),
        settings_ui::rows(rows),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbit_core::AgentKind;

    #[test]
    fn edits_change_only_their_option() {
        let mut s = AutoTasksSettings::default();
        apply(&mut s, AutoTasksEdit::Enabled(true));
        assert!(s.enabled && s.pick_model && s.models.is_empty());
        apply(&mut s, AutoTasksEdit::PickModel(false));
        assert!(s.enabled && !s.pick_model);
        let own = model_options(AgentKind::Codex).remove(0);
        let own = ManualEntry::new(AgentKind::Codex, &own);
        apply(
            &mut s,
            AutoTasksEdit::Model(TaskTier::Heavy, Some(own.clone())),
        );
        assert_eq!(s.models.get(TaskTier::Heavy), Some(&own));
        apply(&mut s, AutoTasksEdit::Model(TaskTier::Heavy, None));
        assert!(s.models.is_empty());
    }

    #[test]
    fn the_list_starts_with_the_automatic_choice_and_has_only_installed_agents() {
        let claude = ProviderPick {
            kind: AgentKind::Claude,
        };
        let picks = tier_picks(&[claude]);
        assert_eq!(picks[0], TierPick(None));
        assert_eq!(picks.len(), 1 + model_options(AgentKind::Claude).len());
        assert_eq!(picks[1].to_string(), "Claude Code · haiku");
        assert_eq!(tier_picks(&[]), [TierPick(None)]);
    }

    #[test]
    fn every_profile_has_english_text() {
        for &tier in TaskTier::ALL {
            let (label, description) = tier_text(tier);
            assert!(crate::i18n::has_english(label), "{label}");
            assert!(crate::i18n::has_english(description), "{description}");
        }
    }
}
