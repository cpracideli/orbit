//! Quando avisar que os testes de um PR terminaram. Recebe as leituras periódicas do GitHub e
//! devolve cada resultado uma vez: um por commit, e outro se os testes rodarem de novo.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::git;
use crate::github_cli::{self, BranchPr, NoCli};
use crate::links::detect_git_remote_in_dir;
use crate::worktree_setup::main_repo_root;

/// PR aberto de uma branch que está em alguma pasta deste computador.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalPr {
    pub path: PathBuf,
    pub pr: BranchPr,
}

/// Uma leitura dos PRs de um repositório.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reading {
    /// Não é do GitHub.
    NotGithub,
    /// O `gh` não está instalado ou conectado, ou a rede falhou.
    Failed,
    Prs(Vec<LocalPr>),
}

/// Árvores principais dos repositórios em que estas pastas estão, sem repetir.
pub fn roots<'a>(dirs: impl IntoIterator<Item = &'a Path>) -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = dirs.into_iter().filter_map(main_repo_root).collect();
    roots.sort();
    roots.dedup();
    roots
}

/// Lê os PRs de um repositório. Chama o git e a rede.
pub fn read(root: &Path) -> Reading {
    if !detect_git_remote_in_dir(root).is_some_and(|r| r.is_github()) {
        return Reading::NotGithub;
    }
    let Ok(trees) = git::list_worktrees(root) else {
        return Reading::Failed;
    };
    match github_cli::my_open_prs(root) {
        Err(NoCli) => Reading::Failed,
        Ok(prs) => Reading::Prs(
            prs.into_iter()
                .filter_map(|(branch, pr)| {
                    let tree = trees
                        .iter()
                        .find(|t| t.branch.as_deref() == Some(branch.as_str()))?;
                    Some(LocalPr {
                        path: tree.path.clone(),
                        pr,
                    })
                })
                .collect(),
        ),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Seen {
    Running,
    /// Tudo terminou numa leitura só. O GitHub cria alguns testes depois que outros acabam,
    /// então o resultado só vale se a leitura seguinte disser o mesmo.
    MaybeDone {
        head: String,
        total: usize,
    },
    Told {
        head: String,
        passed: bool,
    },
}

/// O que já se sabe dos PRs de um repositório.
#[derive(Debug, Clone, Default)]
pub struct PrWatch {
    seen: HashMap<u64, Seen>,
    started: bool,
}

impl PrWatch {
    /// Resultados novos. A primeira leitura só anota o que já tinha terminado.
    pub fn observe(&mut self, prs: &[LocalPr]) -> Vec<LocalPr> {
        self.seen
            .retain(|number, _| prs.iter().any(|p| p.pr.number == *number));
        let mut news = Vec::new();
        for local in prs {
            let pr = &local.pr;
            let checks = &pr.checks;
            let passed = checks.failed.is_empty();
            let before = self.seen.get(&pr.number);
            let now = if checks.running > 0 {
                Seen::Running
            } else if checks.total() == 0 {
                // Sem testes, ou eles ainda não apareceram: não há o que contar.
                continue;
            } else if !self.started {
                Seen::Told {
                    head: pr.head.clone(),
                    passed,
                }
            } else {
                match before {
                    Some(Seen::Told { head, passed: told })
                        if *head == pr.head && *told == passed =>
                    {
                        continue
                    }
                    Some(Seen::MaybeDone { head, total })
                        if *head == pr.head && *total == checks.total() =>
                    {
                        news.push(local.clone());
                        Seen::Told {
                            head: pr.head.clone(),
                            passed,
                        }
                    }
                    _ => Seen::MaybeDone {
                        head: pr.head.clone(),
                        total: checks.total(),
                    },
                }
            };
            self.seen.insert(pr.number, now);
        }
        self.started = true;
        news
    }

    /// Há um resultado por vir: vale olhar de novo logo.
    pub fn is_waiting(&self) -> bool {
        self.seen
            .values()
            .any(|s| matches!(s, Seen::Running | Seen::MaybeDone { .. }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::github_cli::{Checks, PrState};

    fn pr(number: u64, head: &str, passed: usize, running: usize, failed: &[&str]) -> LocalPr {
        LocalPr {
            path: PathBuf::from("/loja"),
            pr: BranchPr {
                number,
                title: "Cupom".into(),
                url: String::new(),
                state: PrState::Open,
                draft: false,
                head: head.into(),
                checks: Checks {
                    passed,
                    running,
                    failed: failed.iter().map(|s| s.to_string()).collect(),
                },
            },
        }
    }

    #[test]
    fn what_had_finished_before_is_not_news() {
        let mut watch = PrWatch::default();
        let done = [pr(1, "a", 2, 0, &[]), pr(2, "b", 1, 0, &["lint"])];
        for _ in 0..3 {
            assert!(watch.observe(&done).is_empty());
        }
        assert!(!watch.is_waiting());
    }

    #[test]
    fn each_result_is_told_once_after_two_equal_readings() {
        let mut watch = PrWatch::default();
        assert!(watch.observe(&[pr(1, "a", 1, 1, &[])]).is_empty());
        assert!(watch.is_waiting());
        // O primeiro grupo acabou e o segundo só apareceu na leitura seguinte.
        assert!(watch.observe(&[pr(1, "a", 2, 0, &[])]).is_empty());
        assert!(watch.observe(&[pr(1, "a", 2, 1, &[])]).is_empty());
        let end = [pr(1, "a", 3, 0, &[])];
        assert!(watch.observe(&end).is_empty());
        assert_eq!(watch.observe(&end), end);
        assert!(watch.observe(&end).is_empty());
        assert!(!watch.is_waiting());
    }

    #[test]
    fn a_new_commit_and_a_rerun_are_told_again() {
        let mut watch = PrWatch::default();
        watch.observe(&[]);
        let red = [pr(1, "a", 1, 0, &["lint"])];
        watch.observe(&red);
        assert_eq!(watch.observe(&red), red);
        // Rodou de novo no mesmo commit e falhou igual.
        watch.observe(&[pr(1, "a", 1, 1, &[])]);
        watch.observe(&red);
        assert_eq!(watch.observe(&red), red);
        // Commit novo, com testes tão curtos que ninguém os viu rodando.
        let green = [pr(1, "b", 2, 0, &[])];
        watch.observe(&green);
        assert_eq!(watch.observe(&green), green);
    }

    #[test]
    fn a_pr_without_checks_yet_says_nothing() {
        let mut watch = PrWatch::default();
        watch.observe(&[]);
        for _ in 0..3 {
            assert!(watch.observe(&[pr(1, "a", 0, 0, &[])]).is_empty());
        }
    }
}
