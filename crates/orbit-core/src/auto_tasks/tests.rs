use std::path::PathBuf;

use super::*;
use crate::agent::DetectedAgent;
use crate::orchestrator::orchestrator_providers;
use crate::storage::AppConfig;

fn entry(provider: &str, model: &str) -> ManualEntry {
    ManualEntry {
        provider: provider.into(),
        model: model.into(),
        effort: None,
    }
}

fn settings(change: impl FnOnce(&mut AutoTasksSettings)) -> AutoTasksSettings {
    let mut settings = AutoTasksSettings {
        enabled: true,
        ..AutoTasksSettings::default()
    };
    change(&mut settings);
    settings
}

#[test]
fn direct_requests_are_not_split() {
    for request in [
        "",
        "oi",
        "corrija o erro de digitação no README",
        "Fix the typo in the title",
        "o que faz a função parse_plan?",
        "Adicione validação de e-mail no formulário de cadastro e escreva os testes",
        "Add a dark theme toggle to the settings screen",
        "Explique como a autenticação funciona e depois diga qual o melhor jeito de testar",
        "o teste do login está falhando no projeto, veja a configuração",
    ] {
        assert_eq!(assess(request), RequestSize::Simple, "{request}");
    }
}

#[test]
fn a_long_report_about_one_thing_is_not_split() {
    let log = "o servidor responde com um valor diferente do esperado nesta tela ".repeat(30);
    let request = format!("Corrija este erro, por favor. {log}");
    assert_eq!(assess(&request), RequestSize::Simple);
    // What is inside a code block does not count as work to do.
    let pasted = "por que isto falha?\n```\n- create the table first\n- update the index\n\
        - remove the old rows\n- test everything\n```";
    assert_eq!(assess(pasted), RequestSize::Simple);
}

#[test]
fn compound_requests_are_split() {
    let medium = "Crie um endpoint de login, escreva os testes e atualize a documentação";
    assert_eq!(assess(medium), RequestSize::Medium);
    assert_eq!(
        assess("Add CSV export to the reports page, test it and document the format"),
        RequestSize::Medium
    );
    let complex = "Redesenhe a autenticação do app inteiro:\n\
        1. Pesquise as opções de biblioteca\n\
        2. Implemente o login com OAuth\n\
        3. Migre os usuários atuais\n\
        4. Escreva os testes\n\
        Por fim, documente tudo.";
    assert_eq!(assess(complex), RequestSize::Complex);
    assert!(RequestSize::Medium.splits() && RequestSize::Complex.splits());
    assert!(!RequestSize::Simple.splits());
}

#[test]
fn the_person_has_the_last_word() {
    let work = "Crie um endpoint de login, escreva os testes e atualize a documentação";
    assert!(!assess(&format!("{work}. Não quebre em tasks.")).splits());
    assert!(!assess(&format!("Don\u{2019}t split this: {work}")).splits());
    assert!(assess("Quebre em tasks: trocar a cor do botão").splits());
    // In the middle of a long text the same words are part of the work.
    let long = format!(
        "{work}. {} para pedidos triviais, não quebre em tasks. {}",
        "Detalhe do que precisa ser feito. ".repeat(20),
        "Mais detalhes do que precisa ser feito. ".repeat(20)
    );
    assert!(assess(&long).splits());
}

#[test]
fn what_belongs_to_the_conversation_stays_in_it() {
    let work = "crie o endpoint, escreva os testes e atualize a documentação";
    for request in [
        format!("/plan {work}"),
        format!("!{work}"),
        format!("[Image #1] {work}"),
        format!("Continue: {work}"),
        format!("Como você sugeriu, {work}"),
        format!("Based on your plan, create the endpoint, test it and document it. {work}"),
    ] {
        assert!(!assess(&request).splits(), "{request}");
    }
}

fn plan_json(items: &[(&str, &str, &[&str], bool)]) -> String {
    let items: Vec<serde_json::Value> = items
        .iter()
        .map(|(id, tier, deps, code)| {
            serde_json::json!({
                "id": id, "title": id, "prompt": "p", "tier": tier,
                "depends_on": deps, "changes_code": code,
            })
        })
        .collect();
    serde_json::json!({ "subtasks": items }).to_string()
}

#[test]
fn a_plan_of_one_step_sends_the_request_whole() {
    assert_eq!(parse_auto_plan(r#"{"subtasks":[]}"#), Err(NoSplit::OneStep));
    let one = plan_json(&[("1", "light", &[], false)]);
    assert_eq!(parse_auto_plan(&one), Err(NoSplit::OneStep));
    assert!(matches!(
        parse_auto_plan("I would rather not"),
        Err(NoSplit::Invalid(PlanError::NoJson))
    ));
    let ids: Vec<String> = (0..MAX_ACCEPTED_TASKS + 1).map(|i| i.to_string()).collect();
    let many: Vec<_> = ids
        .iter()
        .map(|id| (id.as_str(), "light", &[][..], false))
        .collect();
    assert_eq!(
        parse_auto_plan(&plan_json(&many)),
        Err(NoSplit::TooMany(many.len()))
    );
}

#[test]
fn a_plan_with_loose_ends_gets_a_final_task() {
    let raw = plan_json(&[
        ("1", "low", &[], false),
        ("2", "medium", &["1"], true),
        ("3", "high", &["1"], false),
    ]);
    let plan = parse_auto_plan(&raw).unwrap();
    let tiers: Vec<_> = plan.subtasks.iter().map(|t| t.tier).collect();
    assert_eq!(
        tiers,
        [
            TaskTier::Light,
            TaskTier::Standard,
            TaskTier::Heavy,
            TaskTier::Heavy
        ]
    );
    let last = final_task(&plan).unwrap();
    assert_eq!(last.id, FINAL_TASK_ID);
    assert_eq!(last.depends_on, ["2", "3"]);
    assert!(last.changes_code, "it may have to fix how the parts fit");

    // A plan that already ends in one task stays as it came.
    let chain = plan_json(&[("1", "light", &[], false), ("2", "heavy", &["1"], false)]);
    let plan = parse_auto_plan(&chain).unwrap();
    assert_eq!(plan.subtasks.len(), 2);
    assert_eq!(final_task(&plan).unwrap().id, "2");
}

#[test]
fn the_scope_of_a_task_is_a_hint_and_never_breaks_the_plan() {
    let raw = r#"{"subtasks":[
        {"id":"1","prompt":"p","tier":"light","context":["src/a.rs","  docs/\nx ",3]},
        {"id":"2","prompt":"p","tier":"light","depends_on":["1"],"context":"src"},
        {"id":"3","prompt":"p","tier":"light","depends_on":["2"],"context":{"a":1}}]}"#;
    let plan = parse_auto_plan(raw).unwrap();
    assert_eq!(plan.subtasks[1].context, ["src"]);
    assert!(plan.subtasks[2].context.is_empty());
    let prompt = with_scope("Do it", &plan.subtasks[0].context);
    assert!(prompt.starts_with("Do it\n\nStart from"));
    assert!(prompt.ends_with("- src/a.rs\n- docs/ x"), "{prompt}");
    assert_eq!(with_scope("Do it", &[]), "Do it");
}

#[test]
fn the_planner_may_give_the_request_back() {
    let providers = orchestrator_providers(&[DetectedAgent::new(
        AgentKind::Claude,
        Some(PathBuf::from("/usr/bin/claude")),
    )]);
    let prompt = auto_planning_prompt("Do X and Y", &providers);
    assert!(prompt.contains("Do X and Y"));
    assert!(prompt.contains(r#"{"subtasks":[]}"#));
    assert!(prompt.contains("- Claude Code (claude)"));
    assert!(prompt.contains("change nothing"));
}

#[test]
fn each_profile_gets_its_model() {
    let default = default_route(AgentKind::Claude, Some("opus"));
    let on = settings(|_| {});
    let model = |tier| route(&on, tier, &default, &[AgentKind::Claude]).1.model;
    assert_eq!(model(TaskTier::Light), "haiku");
    assert_eq!(model(TaskTier::Standard), "sonnet");
    assert_eq!(model(TaskTier::Heavy), "opus");
}

#[test]
fn without_the_choice_every_task_uses_the_default_model() {
    let off = settings(|s| {
        s.pick_model = false;
        s.models.light = Some(entry("codex", "gpt-5"));
    });
    let default = default_route(AgentKind::Claude, Some(" sonnet "));
    for &tier in TaskTier::ALL {
        assert_eq!(route(&off, tier, &default, AgentKind::ALL), default);
    }
    assert_eq!(default.1.model, "sonnet");
    // Nothing chosen, or an odd name: the CLI decides.
    assert_eq!(default_route(AgentKind::Claude, None).1.model, AUTO_MODEL);
    assert_eq!(
        default_route(AgentKind::Claude, Some("--model x")).1.model,
        AUTO_MODEL
    );
}

#[test]
fn a_provider_with_one_model_falls_back_to_the_default() {
    let on = settings(|_| {});
    for kind in [AgentKind::Copilot, AgentKind::OpenCode, AgentKind::Qwen] {
        let default = default_route(kind, Some("my-model"));
        for &tier in TaskTier::ALL {
            assert_eq!(route(&on, tier, &default, &[kind]), default);
        }
    }
}

#[test]
fn own_models_win_only_when_their_cli_is_installed() {
    let own = settings(|s| s.models.light = Some(entry("codex", "gpt-5-mini")));
    let default = default_route(AgentKind::Claude, None);
    let both = [AgentKind::Claude, AgentKind::Codex];
    let (kind, model) = route(&own, TaskTier::Light, &default, &both);
    assert_eq!(
        (kind, model.model.as_str()),
        (AgentKind::Codex, "gpt-5-mini")
    );
    let (kind, model) = route(&own, TaskTier::Light, &default, &[AgentKind::Claude]);
    assert_eq!((kind, model.model.as_str()), (AgentKind::Claude, "haiku"));
    // The other profiles keep the choice of Orbit.
    let (kind, model) = route(&own, TaskTier::Heavy, &default, &both);
    assert_eq!((kind, model.model.as_str()), (AgentKind::Claude, "opus"));
}

#[test]
fn only_trouble_with_the_model_is_worth_the_default_one() {
    for output in [
        "There's an issue with the selected model (opus). It may not exist or you may not have access to it.",
        "error: {\"type\":\"not_found_error\"}",
        "Credit balance is too low",
    ] {
        assert!(is_model_error(output), "{output}");
    }
    assert!(!is_model_error("error[E0382]: use of moved value"));
    assert!(!is_model_error(""));
    // Only the end of the output counts.
    let old = format!("model not found\n{}", "ok\n".repeat(30));
    assert!(!is_model_error(&old));
}

#[test]
fn old_and_partial_configs_still_load() {
    let old = "font_family = \"JetBrains Mono\"\nfont_size = 14.0\ntheme = \"orbit-dark\"\n";
    let config: AppConfig = toml::from_str(old).unwrap();
    assert_eq!(config.auto_tasks, AutoTasksSettings::default());
    assert!(!config.auto_tasks.enabled, "nobody starts with it on");
    assert!(!toml::to_string(&config).unwrap().contains("auto_tasks"));

    let some = format!("{old}[auto_tasks]\nenabled = true\nfuture_option = 3\n");
    let config: AppConfig = toml::from_str(&some).unwrap();
    assert!(config.auto_tasks.enabled && config.auto_tasks.pick_model);
    assert!(config.auto_tasks.models.is_empty());
}

#[test]
fn settings_survive_a_round_trip_and_bad_models_are_dropped() {
    let mut config = AppConfig {
        auto_tasks: settings(|s| {
            s.pick_model = false;
            s.models.light = Some(entry(" Codex ", " gpt-5-mini "));
            s.models.standard = Some(entry("nope", "x"));
            s.models.heavy = Some(entry("claude", "  "));
        }),
        ..AppConfig::default()
    };
    config = config.sanitized();
    let models = &config.auto_tasks.models;
    assert_eq!(models.light, Some(entry("codex", "gpt-5-mini")));
    assert_eq!((&models.standard, &models.heavy), (&None, &None));
    let text = toml::to_string(&config).unwrap();
    let back: AppConfig = toml::from_str(&text).unwrap();
    assert_eq!(back.auto_tasks, config.auto_tasks);
}
