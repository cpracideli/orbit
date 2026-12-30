//! A mesma tarefa para vários agentes: liga a janela ([`crate::race_panel`]) às abas.

use super::submit::PromptSource;
use super::*;
use crate::race_panel::{self, Outcome, Start, TabState, Tabs};
use orbit_core::agent_race::{Race, Races};

impl OrbitApp {
    pub(super) fn open_race_panel(&mut self, compose: bool) -> Task<Message> {
        self.agent_picker_open = false;
        if self.palette.is_open() {
            self.palette.close();
        }
        let agent_cwd = self
            .active_session_id()
            .and_then(|sid| self.session_ref(sid))
            .filter(|s| s.agent_kind.is_some())
            .map(|s| s.cwd.clone());
        // A tarefa nova parte da pasta do projeto; a comparação, da aba em foco.
        let project = self.active_workspace().map(|w| w.cwd.clone());
        let cwd = if compose {
            project
        } else {
            agent_cwd.or(project)
        };
        let Some(cwd) = cwd else {
            self.block_notice = Some(tr("Abra um projeto para usar vários agentes").to_string());
            return Task::none();
        };
        if self.detected_agents.iter().all(|a| !a.is_available()) {
            self.rescan_agents();
        }
        let setup = self.worktree_setup_for(&cwd);
        let start = Start {
            config_dir: self.storage.config_dir().to_path_buf(),
            cwd,
            agents: self
                .detected_agents
                .iter()
                .filter(|a| a.is_available())
                .map(|a| a.kind)
                .collect(),
            copy: setup.copy_text().to_string(),
            command: setup.command().map(str::to_string),
        };
        let tabs = self.race_tabs();
        let task = self.race_panel.open(start, tabs, compose);
        self.sync_terminal_focus();
        task.map(Message::RacePanel)
    }

    fn race_tabs(&self) -> Tabs {
        let states = self
            .agent_trackers
            .iter()
            .map(|(sid, tracker)| {
                let state = if self.pending_agent_input.contains_key(sid)
                    || self.prompt_hooks.holds(*sid)
                {
                    if self.agent_asks_choice(*sid) {
                        TabState::Asking
                    } else {
                        TabState::Starting
                    }
                } else if tracker.wait_reason().is_ask() {
                    TabState::Asking
                } else if tracker.status() == AgentStatus::Running {
                    TabState::Working
                } else {
                    TabState::Idle
                };
                (*sid, state)
            })
            .collect();
        let costs = self
            .race_panel
            .sessions()
            .filter_map(|sid| Some((sid, self.race_cost(sid)?)))
            .collect();
        Tabs { states, costs }
    }

    /// O gasto de um agente, dizendo quando o valor é só a equivalência de uma assinatura.
    fn race_cost(&self, sid: SessionId) -> Option<String> {
        let (value, _) = self.usage_history.tab_cost(sid)?;
        let billing = self
            .session_billing
            .get(&sid)
            .copied()
            .unwrap_or(Billing::Unknown);
        let usd = costs_panel::usd(value);
        let agent = self.session_ref(sid).and_then(|s| s.agent_kind)?;
        let limits = costs_panel::account_has_limits(&self.usage_history, agent);
        Some(
            match agent_costs::display_mode(self.config.usage.billing, billing, limits) {
                agent_costs::DisplayMode::Limits => {
                    trf("equivale a {usd} na API", &[("usd", &usd)])
                }
                agent_costs::DisplayMode::Cost => trf("cerca de {usd}", &[("usd", &usd)]),
            },
        )
    }

    pub(super) fn tick_race_panel(&mut self) -> Task<Message> {
        if !self.race_panel.is_open() {
            return Task::none();
        }
        let tabs = self.race_tabs();
        self.race_panel.tick(tabs).map(Message::RacePanel)
    }

    pub(super) fn handle_race_panel(&mut self, msg: race_panel::Msg) -> Task<Message> {
        let tabs = self.race_tabs();
        let (outcome, task) = self.race_panel.update(msg, tabs);
        match outcome {
            Outcome::None => {}
            Outcome::Closed => self.sync_terminal_focus(),
            Outcome::Launch(race, copied) => self.launch_race(&race, copied),
            Outcome::Talk(session) => self.focus_session_anywhere(session),
            Outcome::CloseTabs(sessions, folders) => self.close_race_tabs(&sessions, &folders),
            Outcome::FilesChanged => {
                if self.explorer.is_open() {
                    self.explorer.refresh_git_status();
                }
            }
        }
        task.map(Message::RacePanel)
    }

    /// Uma aba por agente, cada uma na sua worktree, com a tarefa enviada quando a CLI estiver
    /// pronta.
    fn launch_race(&mut self, race: &Race, copied: usize) {
        let command = self
            .worktree_setup_for(&race.root)
            .command()
            .map(str::to_string);
        let races = Races::new(self.storage.config_dir());
        let mut first = None;
        let mut opened = 0;
        for runner in &race.runners {
            if let Some(command) = &command {
                self.open_worktree_setup(runner.isolation.worktree.clone(), command);
            }
            let Some(sid) = self.launch_agent_at(runner.agent, Some(runner.start_dir.clone()))
            else {
                continue;
            };
            opened += 1;
            self.race_sessions.insert(sid);
            first = first.or(Some(sid));
            // O assunto é o mesmo em todos: o que os distingue é o nome na corrida.
            if let Some(session) = self.session_mut(sid) {
                session.title = race.name(runner.id);
            }
            let _ = self.submit_agent_prompt(sid, &race.task, PromptSource::RaceLaunch);
            if let Err(err) = races.opened(race.id, runner.id, sid) {
                eprintln!("orbit: agent race: {err}");
            }
        }
        if let Some(sid) = first {
            self.focus_session_anywhere(sid);
        }
        let mut notice = trf(
            "{n} agentes abertos com a mesma tarefa. Para ver o que cada um fez, use Comparar os resultados dos agentes (Ctrl+K)",
            &[("n", &opened)],
        );
        if opened < race.runners.len() {
            notice = trf(
                "Só {n} de {total} agentes abriram. As worktrees dos outros saem em Comparar os resultados dos agentes (Ctrl+K)",
                &[("n", &opened), ("total", &race.runners.len())],
            );
        }
        if copied > 0 || command.is_some() {
            notice.push_str(". ");
            notice.push_str(tr("As worktrees foram preparadas"));
        }
        self.block_notice = Some(notice);
        self.persist_state();
    }

    /// Fecha as abas dos agentes e as que ficaram numa pasta que vai ser apagada.
    fn close_race_tabs(&mut self, sessions: &[SessionId], folders: &[PathBuf]) {
        for sid in sessions {
            self.race_sessions.remove(sid);
            if self.session_ref(*sid).is_some() {
                self.close_exited_session(*sid);
            }
        }
        for folder in folders {
            for tab in self.tabs_in(folder) {
                self.close_exited_session(tab.session);
            }
        }
    }

    /// Atalho no iniciador de agentes.
    pub(super) fn view_race_shortcut(&self) -> Element<'_, Message> {
        let tokens = self.active_tokens;
        row![
            icons::icon(Icon::GitFork, 14.0, tokens.text_secondary),
            ui_text(
                tr("A mesma tarefa em vários agentes, para comparar"),
                tokens
            )
            .size(12)
            .color(tokens.text_primary)
            .width(Length::Fill),
            button(ui_text(tr("Escolher"), tokens).size(11))
                .padding([3, 8])
                .style(theme::secondary_button)
                .on_press(Message::RacePanelOpen(true)),
        ]
        .spacing(10)
        .padding([2, 4])
        .align_y(Alignment::Center)
        .into()
    }
}
