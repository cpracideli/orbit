//! Aviso quando os testes de um PR terminam ([`orbit_core::pr_watch`]), para as pastas e
//! worktrees dos projetos abertos. Se passaram, um aviso curto; se falharam, um cartão com o
//! pedido de correção ao agente.

use super::*;
use iced::widget::column;
use orbit_core::pr_watch::{self, LocalPr, PrWatch, Reading};

/// Intervalo com testes rodando.
const TICK: StdDuration = StdDuration::from_secs(30);
/// Espera, em intervalos, sem nada rodando.
const IDLE_TICKS: u32 = 6;
/// Espera, em intervalos, de um repositório em que o `gh` não respondeu.
const FAILED_TICKS: u32 = 60;
/// Cartões mostrados de uma vez; os outros esperam estes saírem.
const VISIBLE_CARDS: usize = 2;

#[derive(Debug, Clone)]
pub enum Msg {
    Tick,
    Read(Vec<(PathBuf, Reading)>),
    Open(String),
    /// Manda o pedido de correção à fila do agente que está na pasta do PR.
    AskFix(String, SessionId),
    Dismiss(String),
}

#[derive(Default)]
struct Repo {
    watch: PrWatch,
    /// Intervalos até a próxima leitura.
    wait: u32,
}

/// Testes que falharam e esperam a pessoa.
struct Card {
    root: PathBuf,
    local: LocalPr,
}

#[derive(Default)]
pub(super) struct PrNotices {
    repos: HashMap<PathBuf, Repo>,
    reading: bool,
    cards: Vec<Card>,
}

impl PrNotices {
    /// Repositórios que já podem ser lidos de novo; os que saíram dos projetos são esquecidos.
    fn due(&mut self, roots: Vec<PathBuf>) -> Vec<PathBuf> {
        self.repos.retain(|root, _| roots.contains(root));
        self.cards.retain(|card| roots.contains(&card.root));
        roots
            .into_iter()
            .filter(|root| {
                let repo = self.repos.entry(root.clone()).or_default();
                repo.wait = repo.wait.saturating_sub(1);
                repo.wait == 0
            })
            .collect()
    }

    /// Guarda uma leitura e devolve os resultados novos.
    fn record(&mut self, root: &Path, reading: Reading) -> Vec<LocalPr> {
        let Some(repo) = self.repos.get_mut(root) else {
            return Vec::new();
        };
        let Reading::Prs(prs) = reading else {
            repo.wait = FAILED_TICKS;
            return Vec::new();
        };
        let news = repo.watch.observe(&prs);
        repo.wait = if repo.watch.is_waiting() {
            1
        } else {
            IDLE_TICKS
        };
        // O cartão sai quando o PR anda: outro commit, testes rodando de novo ou PR fechado.
        self.cards.retain(|card| {
            let old = &card.local.pr;
            card.root != root
                || prs.iter().any(|now| {
                    now.pr.number == old.number
                        && now.pr.head == old.head
                        && now.pr.checks.running == 0
                        && !now.pr.checks.failed.is_empty()
                })
        });
        for local in news.iter().filter(|l| !l.pr.checks.failed.is_empty()) {
            self.dismiss(&local.pr.url);
            self.cards.push(Card {
                root: root.to_path_buf(),
                local: local.clone(),
            });
        }
        news
    }

    fn dismiss(&mut self, url: &str) {
        self.cards.retain(|card| card.local.pr.url != url);
    }
}

async fn read_all(roots: Vec<PathBuf>) -> Vec<(PathBuf, Reading)> {
    let (tx, rx) = iced::futures::channel::oneshot::channel();
    let _ = std::thread::Builder::new()
        .name("orbit-pr-watch".into())
        .spawn(move || {
            let read = |root: PathBuf| {
                let reading = pr_watch::read(&root);
                (root, reading)
            };
            let _ = tx.send(roots.into_iter().map(read).collect());
        });
    rx.await.unwrap_or_default()
}

/// `lint, windows e mais 2`, para caber no cartão.
fn failed_names(failed: &[String]) -> String {
    const SHOWN: usize = 3;
    let names = failed
        .iter()
        .take(SHOWN)
        .map(|name| truncate_single_line(name, 32))
        .collect::<Vec<_>>()
        .join(", ");
    match failed.len().saturating_sub(SHOWN) {
        0 => names,
        more => trf("{names} e mais {n}", &[("names", &names), ("n", &more)]),
    }
}

impl OrbitApp {
    pub(super) fn pr_notices_subscription(&self) -> Option<Subscription<Message>> {
        self.config
            .notify_pr_checks
            .then(|| iced::time::every(TICK).map(|_| Message::PrNotices(Msg::Tick)))
    }

    pub(super) fn set_notify_pr_checks(&mut self, on: bool) {
        if self.config.notify_pr_checks != on {
            self.config.notify_pr_checks = on;
            // Ao religar, o que terminou nesse meio tempo não vira novidade.
            self.pr_notices = PrNotices::default();
            self.persist_config();
        }
    }

    pub(super) fn handle_pr_notices(&mut self, msg: Msg) -> Task<Message> {
        match msg {
            Msg::Tick => {
                if self.pr_notices.reading {
                    return Task::none();
                }
                let roots = pr_watch::roots(self.workspaces.iter().flat_map(|w| {
                    std::iter::once(w.cwd.as_path())
                        .chain(w.sessions.iter().map(|s| s.cwd.as_path()))
                }));
                let due = self.pr_notices.due(roots);
                if due.is_empty() {
                    return Task::none();
                }
                self.pr_notices.reading = true;
                return Task::perform(read_all(due), |r| Message::PrNotices(Msg::Read(r)));
            }
            Msg::Read(readings) => {
                self.pr_notices.reading = false;
                for (root, reading) in readings {
                    for local in self.pr_notices.record(&root, reading) {
                        self.tell_pr_result(&local.pr);
                    }
                }
            }
            Msg::Open(url) => self.open_web_url(&url, true),
            Msg::AskFix(url, session) => {
                let request = self
                    .pr_notices
                    .cards
                    .iter()
                    .find(|card| card.local.pr.url == url)
                    .map(|card| crate::worktrees_panel::fix_request(&card.local.pr));
                let workspace = self
                    .workspaces
                    .iter()
                    .find(|w| w.sessions.iter().any(|s| s.id == session))
                    .map(|w| w.id);
                if let (Some(request), Some(workspace)) = (request, workspace) {
                    self.pr_notices.dismiss(&url);
                    self.block_notice = Some(self.queue_request(workspace, session, &request));
                    return self.run_queue();
                }
            }
            Msg::Dismiss(url) => self.pr_notices.dismiss(&url),
        }
        Task::none()
    }

    fn tell_pr_result(&mut self, pr: &orbit_core::github_cli::BranchPr) {
        let passed = pr.checks.failed.is_empty();
        let title = if passed {
            trf("Os testes do PR #{n} passaram", &[("n", &pr.number)])
        } else {
            trf("Os testes do PR #{n} falharam", &[("n", &pr.number)])
        };
        let name = truncate_single_line(&pr.title, 80);
        if passed {
            self.block_notice = Some(format!("{title}: {name}"));
        }
        if !self.window_focused {
            crate::notify::deliver(crate::notify::Notification {
                title,
                body: if passed {
                    name
                } else {
                    format!("{name}\n{}", failed_names(&pr.checks.failed))
                },
            });
        }
    }

    /// Agente aberto na pasta do PR, sem contar os que estão numa worktree dentro dela.
    fn agent_for(&self, local: &LocalPr) -> Option<SessionId> {
        let real = |path: &Path| dunce::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let home = real(&local.path);
        self.workspaces
            .iter()
            .flat_map(|w| w.sessions.iter())
            .filter(|s| {
                self.agent_trackers
                    .get(&s.id)
                    .is_some_and(|t| !t.status().is_exited())
            })
            .find(|s| {
                let cwd = real(&s.cwd);
                cwd.ancestors().find(|d| d.join(".git").exists()) == Some(home.as_path())
            })
            .map(|s| s.id)
    }

    /// Cartões dos testes que falharam, no mesmo canto dos avisos de agente.
    pub(super) fn view_pr_notices(&self, first: bool) -> Option<Element<'_, Message>> {
        if self.pr_notices.cards.is_empty() {
            return None;
        }
        let tokens = self.active_tokens;
        let mut cards = column![].spacing(8).width(Length::Fixed(NOTICE_CARD_WIDTH));
        for card in self.pr_notices.cards.iter().rev().take(VISIBLE_CARDS) {
            let pr = &card.local.pr;
            let action = |label: &'static str, msg: Msg| {
                button(
                    text(label)
                        .size(theme::type_scale::META)
                        .font(tokens.font_medium()),
                )
                .padding([5, 12])
                .style(theme::secondary_button)
                .on_press(Message::PrNotices(msg))
            };
            let head = row![
                icons::icon(Icon::Alert, 16.0, tokens.danger),
                text(trf("Os testes do PR #{n} falharam", &[("n", &pr.number)]))
                    .size(theme::type_scale::BODY)
                    .font(tokens.font_medium())
                    .color(tokens.text_primary)
                    .wrapping(Wrapping::None)
                    .width(Length::Fill),
                button(icons::icon(Icon::Close, 12.0, tokens.text_muted))
                    .padding([5, 5])
                    .style(theme::icon_ghost_button)
                    .on_press(Message::PrNotices(Msg::Dismiss(pr.url.clone()))),
            ]
            .spacing(10)
            .align_y(Alignment::Center);
            let mut actions = row![].spacing(8);
            if let Some(session) = self.agent_for(&card.local) {
                actions = actions.push(action(
                    tr("Pedir correção"),
                    Msg::AskFix(pr.url.clone(), session),
                ));
            }
            actions = actions.push(action(tr("Ver no GitHub"), Msg::Open(pr.url.clone())));
            cards = cards.push(
                container(
                    column![
                        head,
                        text(truncate_single_line(&pr.title, 80))
                            .size(theme::type_scale::BODY)
                            .font(tokens.font_regular())
                            .color(tokens.text_primary),
                        text(failed_names(&pr.checks.failed))
                            .size(theme::type_scale::META)
                            .font(tokens.font_regular())
                            .color(tokens.text_muted),
                        actions,
                    ]
                    .spacing(6),
                )
                .padding([10, 12])
                .width(Length::Fill)
                .style(theme::notice_card),
            );
        }
        Some(
            row![horizontal_space(), cards]
                .padding(Padding {
                    top: if first { 40.0 } else { 8.0 },
                    right: 16.0,
                    bottom: 0.0,
                    left: 16.0,
                })
                .width(Length::Fill)
                .into(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbit_core::github_cli::{BranchPr, Checks, PrState};

    fn local(head: &str, running: usize, failed: &[&str]) -> LocalPr {
        LocalPr {
            path: PathBuf::from("/loja"),
            pr: BranchPr {
                number: 7,
                title: "Cupom".into(),
                url: "https://github.com/o/r/pull/7".into(),
                state: PrState::Open,
                draft: false,
                head: head.into(),
                checks: Checks {
                    passed: 1,
                    running,
                    failed: failed.iter().map(|s| s.to_string()).collect(),
                },
            },
        }
    }

    #[test]
    fn a_quiet_repository_is_read_less_often() {
        let mut notices = PrNotices::default();
        let root = PathBuf::from("/loja");
        let reads = |notices: &mut PrNotices, reading: &Reading, ticks: usize| {
            (0..ticks)
                .filter(|_| {
                    let due = notices.due(vec![root.clone()]);
                    for root in &due {
                        notices.record(root, reading.clone());
                    }
                    !due.is_empty()
                })
                .count()
        };
        assert_eq!(reads(&mut notices, &Reading::Prs(vec![]), 13), 3);
        let running = Reading::Prs(vec![local("a", 1, &[])]);
        assert_eq!(reads(&mut notices, &running, 12), 7);
        assert_eq!(reads(&mut notices, &Reading::Failed, 60), 1);
        // Fechar o projeto esquece o que se sabia dele.
        assert!(notices.due(vec![]).is_empty() && notices.repos.is_empty());
    }

    #[test]
    fn the_card_leaves_when_the_pr_moves_on() {
        let root = PathBuf::from("/loja");
        for next in [
            vec![],
            vec![local("b", 0, &["lint"])],
            vec![local("a", 1, &["lint"])],
            vec![local("a", 0, &[])],
        ] {
            let mut notices = PrNotices::default();
            notices.due(vec![root.clone()]);
            let red = Reading::Prs(vec![local("a", 0, &["lint"])]);
            notices.record(&root, Reading::Prs(vec![]));
            notices.record(&root, red.clone());
            assert!(notices.cards.is_empty());
            assert_eq!(notices.record(&root, red.clone()).len(), 1);
            notices.record(&root, red);
            assert_eq!(notices.cards.len(), 1);
            notices.record(&root, Reading::Prs(next));
            assert!(notices.cards.is_empty());
        }
    }

    #[test]
    fn many_failures_fit_in_one_line() {
        let names: Vec<String> = ["a", "b", "c", "d", "e"].map(String::from).to_vec();
        assert_eq!(failed_names(&names[..2]), "a, b");
        assert_eq!(failed_names(&names), "a, b, c e mais 2");
    }
}
