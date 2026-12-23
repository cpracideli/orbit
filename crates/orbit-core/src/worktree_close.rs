//! Fim da vida de uma worktree: o que ainda há nela, se o trabalho já entrou na branch
//! principal e a limpeza da pasta e da branch. Nada aqui apaga commits que só existem ali.

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::git::{self, run_checked, GitError};
use crate::i18n::{tr, trf};
use crate::links::{detect_git_remote_in_dir, GitRemoteInfo};
use crate::worktree_setup::main_repo_root;

/// Títulos de commits guardados para o texto do PR.
const MAX_SUBJECTS: &str = "--max-count=30";
/// Branches que nunca saem junto com a worktree.
const KEPT_BRANCHES: [&str; 3] = ["main", "master", "develop"];

/// Uma worktree além da árvore principal.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OpenWork {
    pub path: PathBuf,
    /// `None` com o HEAD solto.
    pub branch: Option<String>,
    /// Commit atual, inteiro.
    pub head: String,
    /// Arquivos mudados e ainda sem commit.
    pub dirty: usize,
    /// Commits que não estão na branch principal, nem aqui nem no remoto.
    pub ahead: usize,
    /// Títulos desses commits, do mais antigo ao mais novo.
    pub subjects: Vec<String>,
    pub locked: bool,
    /// A pasta foi apagada por fora.
    pub missing: bool,
    /// O git não conseguiu ler esta worktree: os números acima não valem e a branch fica.
    pub unreadable: bool,
}

/// As worktrees de um repositório.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Overview {
    /// Árvore principal.
    pub root: PathBuf,
    pub remote: Option<GitRemoteInfo>,
    /// Branch principal, sem o nome do remoto.
    pub base: Option<String>,
    pub works: Vec<OpenWork>,
}

/// Lê as worktrees do repositório que contém `dir`. Chama o git várias vezes.
pub fn read(dir: &Path) -> Result<Overview, GitError> {
    let root = match main_repo_root(dir) {
        Some(root) => root,
        None => git::discover_root(dir)?,
    };
    let bases = main_refs(&root)?;
    let base = bases
        .first()
        .map(|b| b.strip_prefix("origin/").unwrap_or(b.as_str()).to_string());
    let works = git::list_worktrees(&root)?
        .into_iter()
        .skip(1)
        .filter(|w| !w.bare)
        .map(|w| {
            let mut work = OpenWork {
                path: w.path,
                branch: w.branch,
                locked: w.locked,
                missing: w.prunable,
                ..OpenWork::default()
            };
            work.unreadable = refresh(&root, &bases, &mut work).is_err();
            work
        })
        .collect();
    Ok(Overview {
        remote: detect_git_remote_in_dir(&root),
        root,
        base,
        works,
    })
}

/// A branch principal, aqui e no remoto.
fn main_refs(root: &Path) -> Result<Vec<String>, GitError> {
    let all = git::read_base_candidates(root, None)?;
    let Some(first) = all.first() else {
        return Ok(all);
    };
    let name = first.strip_prefix("origin/").unwrap_or(first).to_string();
    let remote = format!("origin/{name}");
    Ok(all
        .into_iter()
        .filter(|r| *r == name || *r == remote)
        .collect())
}

fn text(dir: &Path, args: &[&str]) -> Result<String, GitError> {
    let output = run_checked(dir, args)?;
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

fn refresh(root: &Path, bases: &[String], work: &mut OpenWork) -> Result<(), GitError> {
    if work.missing && work.branch.is_none() {
        return Ok(());
    }
    let tip = match &work.branch {
        Some(branch) => format!("refs/heads/{branch}"),
        None => "HEAD".to_string(),
    };
    let dir = if work.missing { root } else { &work.path };
    work.head = text(dir, &["rev-parse", "--verify", "--quiet", &tip])?;
    if !work.missing {
        work.dirty = git::read_status(&work.path)?.entries.len();
    }
    if bases.is_empty() {
        return Ok(());
    }
    let outside = |command: &[&str]| {
        let mut args = command.to_vec();
        args.extend([work.head.as_str(), "--not"]);
        args.extend(bases.iter().map(String::as_str));
        text(dir, &args)
    };
    let ahead = outside(&["rev-list", "--count"])?;
    let ahead = ahead
        .parse()
        .map_err(|_| GitError::Failed(tr("git falhou").into()))?;
    if ahead > 0 {
        let log = outside(&["log", "--format=%s", "--no-merges", MAX_SUBJECTS])?;
        let mut subjects: Vec<String> = log.lines().map(str::to_string).collect();
        subjects.reverse();
        work.subjects = subjects;
    }
    work.ahead = ahead;
    Ok(())
}

/// Envia `branch`, que está em uso em `path`, para uma branch de mesmo nome no remoto.
pub fn push(path: &Path, branch: &str) -> Result<(), GitError> {
    let remotes = text(path, &["remote"])?;
    let remote = remotes
        .lines()
        .find(|r| *r == "origin")
        .or_else(|| remotes.lines().next());
    crate::git_history::push(path, branch, false, remote, false)
}

/// O que acontece com a branch quando a worktree sai.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BranchFate {
    /// HEAD solto ou branch principal: não há o que apagar.
    NoBranch,
    /// O trabalho já está na branch principal.
    Deleted,
    /// Tem commits que só existem nela.
    Kept,
}

impl OpenWork {
    /// `merged_head` é o commit com que o PR desta branch entrou, se entrou. Num squash os
    /// commits daqui não aparecem na branch principal, e é ele que mostra que nada se perde.
    pub fn branch_fate(&self, base: Option<&str>, merged_head: Option<&str>) -> BranchFate {
        let Some(branch) = &self.branch else {
            return BranchFate::NoBranch;
        };
        if base == Some(branch.as_str()) || KEPT_BRANCHES.contains(&branch.as_str()) {
            return BranchFate::NoBranch;
        }
        // Sem branch principal conhecida não dá para saber se o trabalho entrou.
        let merged = base.is_some() && !self.unreadable && self.ahead == 0;
        if !self.head.is_empty() && (merged || merged_head == Some(self.head.as_str())) {
            BranchFate::Deleted
        } else {
            BranchFate::Kept
        }
    }
}

/// Com o HEAD solto, os commits desta worktree que nenhuma branch, tag ou remoto guarda. Eles
/// somem com a pasta.
pub fn has_loose_commits(root: &Path, work: &OpenWork) -> Result<bool, GitError> {
    if work.branch.is_some() || work.head.is_empty() {
        return Ok(false);
    }
    let args = ["for-each-ref", "--count=1", "--contains", &work.head];
    Ok(text(root, &args)?.is_empty())
}

/// Confere, antes de fechar as abas, se a worktree continua como a pessoa viu ao confirmar.
pub fn check(root: &Path, seen: &OpenWork) -> Result<(), GitError> {
    let mut now = OpenWork {
        path: seen.path.clone(),
        branch: seen.branch.clone(),
        missing: seen.missing,
        ..OpenWork::default()
    };
    refresh(root, &main_refs(root)?, &mut now)?;
    if now.head != seen.head || now.dirty != seen.dirty {
        return Err(GitError::Failed(
            tr("A worktree mudou desde que você abriu esta tela. Confira de novo antes de concluir.")
                .into(),
        ));
    }
    Ok(())
}

/// Apaga a pasta da worktree e, conforme `fate`, a branch. Com arquivos sem commit, só segue se
/// `discard` for verdadeiro. Chame depois de [`check`] e de fechar as abas abertas nela.
pub fn finish(
    root: &Path,
    work: &OpenWork,
    fate: BranchFate,
    discard: bool,
) -> Result<(), GitError> {
    if work.dirty > 0 && !discard {
        return Err(GitError::Failed(trf(
            "{path} tem arquivos sem commit.",
            &[("path", &work.path.display())],
        )));
    }
    check(root, work)?;
    let path = work.path.to_string_lossy();
    let force = if work.dirty > 0 {
        &["--force"][..]
    } else {
        &[]
    };
    // A pasta apagada por fora não tem o que esperar.
    if work.path.exists() {
        wait_until_free(&work.path)?;
    }
    let mut args = vec!["worktree", "remove"];
    args.extend(force);
    args.push(&path);
    let removed = run_checked(root, &args);
    if removed.is_err() && work.path.exists() && !work.path.join(".git").exists() {
        // O git já a esqueceu e parou no meio. O que havia nela foi conferido acima.
        std::fs::remove_dir_all(&work.path).map_err(|e| GitError::Failed(e.to_string()))?;
    } else {
        removed?;
    }
    if let (BranchFate::Deleted, Some(branch)) = (fate, &work.branch) {
        run_checked(root, &["branch", "-D", "--quiet", "--", branch])?;
    }
    Ok(())
}

/// No Windows, uma pasta com um programa dentro não pode ser apagada, e o git pararia no meio,
/// com parte dos arquivos já apagada. Renomear mostra isso sem tocar em nada, e o agente pode
/// levar um instante para sair depois que a aba fecha.
fn wait_until_free(worktree: &Path) -> Result<(), GitError> {
    if !cfg!(windows) {
        return Ok(());
    }
    let mut name = worktree.as_os_str().to_os_string();
    name.push(".orbit");
    let aside = PathBuf::from(name);
    for attempt in 0..20 {
        if attempt > 0 {
            std::thread::sleep(Duration::from_millis(300));
        }
        if std::fs::rename(worktree, &aside).is_ok() {
            // Um antivírus pode segurar a pasta por um instante logo depois da troca.
            for _ in 0..20 {
                if std::fs::rename(&aside, worktree).is_ok() {
                    return Ok(());
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            return Err(GitError::Failed(trf(
                "a worktree ficou em {path}",
                &[("path", &aside.display())],
            )));
        }
    }
    Err(GitError::Failed(trf(
        "{path} está em uso por outro programa",
        &[("path", &worktree.display())],
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    struct Repo {
        dir: PathBuf,
        root: PathBuf,
        wt: PathBuf,
    }

    fn git(dir: &Path, args: &[&str]) {
        let out = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@t"])
            .args(args)
            .current_dir(dir)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    /// Repositório em `main` com a worktree `orbit/claude-1`.
    fn repo() -> Repo {
        let dir = std::env::temp_dir().join(format!("orbit-close-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let base = dunce::canonicalize(&dir).unwrap();
        let (root, wt) = (base.join("loja"), base.join("loja-claude"));
        std::fs::create_dir(&root).unwrap();
        git(&root, &["init", "-q", "-b", "main"]);
        std::fs::write(root.join(".gitignore"), ".env\n").unwrap();
        git(&root, &["add", "."]);
        git(&root, &["commit", "-qm", "um"]);
        let path = wt.to_string_lossy();
        git(
            &root,
            &["worktree", "add", "-q", "-b", "orbit/claude-1", &path],
        );
        Repo { dir, root, wt }
    }

    impl Drop for Repo {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    impl Repo {
        fn commit(&self, name: &str) {
            std::fs::write(self.wt.join(name), name).unwrap();
            git(&self.wt, &["add", "."]);
            git(&self.wt, &["commit", "-qm", name]);
        }

        /// Lê de dentro da worktree, como quando a aba ativa é a do agente.
        fn work(&self) -> OpenWork {
            let seen = read(&self.wt).unwrap();
            assert_eq!(seen.root, self.root);
            assert_eq!(seen.base.as_deref(), Some("main"));
            assert_eq!(seen.works.len(), 1);
            seen.works[0].clone()
        }

        fn has_branch(&self) -> bool {
            git::list_branches(&self.root)
                .unwrap()
                .iter()
                .any(|b| b.name == "orbit/claude-1")
        }
    }

    #[test]
    fn commits_of_a_loose_head_are_noticed_until_something_keeps_them() {
        let repo = repo();
        let loose = || has_loose_commits(&repo.root, &repo.work()).unwrap();
        git(&repo.wt, &["switch", "-q", "--detach"]);
        assert!(!loose());
        repo.commit("dois");
        assert!(loose());
        git(&repo.wt, &["branch", "guarda"]);
        assert!(!loose());
        // Numa branch, quem cuida é o destino dela.
        git(&repo.wt, &["switch", "-q", "-c", "outra"]);
        repo.commit("tres");
        assert!(!loose());
    }

    #[test]
    fn work_that_only_exists_here_is_counted_and_its_branch_stays() {
        let repo = repo();
        repo.commit("dois");
        repo.commit("tres");
        std::fs::write(repo.wt.join("solto"), "x").unwrap();
        // Ignorado pelo git: não conta como trabalho.
        std::fs::write(repo.wt.join(".env"), "A=1").unwrap();
        let work = repo.work();
        assert_eq!((work.ahead, work.dirty), (2, 1));
        assert_eq!(work.subjects, ["dois", "tres"]);
        let fate = work.branch_fate(Some("main"), None);
        assert_eq!(fate, BranchFate::Kept);
        assert!(finish(&repo.root, &work, fate, false).is_err());
        assert!(repo.wt.join("solto").exists());
        finish(&repo.root, &work, fate, true).unwrap();
        assert!(!repo.wt.exists() && repo.has_branch());
        assert!(read(&repo.root).unwrap().works.is_empty());
    }

    #[test]
    fn merged_work_takes_the_branch_along() {
        let repo = repo();
        repo.commit("dois");
        git(
            &repo.root,
            &["merge", "-q", "--no-ff", "--no-edit", "orbit/claude-1"],
        );
        let work = repo.work();
        assert_eq!(work.ahead, 0);
        let fate = work.branch_fate(Some("main"), None);
        assert_eq!(fate, BranchFate::Deleted);
        finish(&repo.root, &work, fate, false).unwrap();
        assert!(!repo.wt.exists() && !repo.has_branch());
    }

    #[test]
    fn a_squashed_pr_counts_only_for_the_commit_it_had() {
        let repo = repo();
        repo.commit("dois");
        let work = repo.work();
        let fate = |merged: &str| work.branch_fate(Some("main"), Some(merged));
        assert_eq!(fate(&work.head), BranchFate::Deleted);
        assert_eq!(fate("outro"), BranchFate::Kept);
        // Sem saber qual é a branch principal, nada sai.
        let empty = OpenWork {
            ahead: 0,
            ..work.clone()
        };
        assert_eq!(empty.branch_fate(None, None), BranchFate::Kept);
        for name in ["main", "develop"] {
            let shared = OpenWork {
                branch: Some(name.into()),
                ..empty.clone()
            };
            assert_eq!(shared.branch_fate(Some("main"), None), BranchFate::NoBranch);
        }
    }

    #[test]
    fn nothing_is_removed_when_the_worktree_changed_meanwhile() {
        let repo = repo();
        let work = repo.work();
        std::fs::write(repo.wt.join("novo"), "x").unwrap();
        let fate = work.branch_fate(Some("main"), None);
        assert!(finish(&repo.root, &work, fate, true).is_err());
        repo.commit("novo");
        assert!(finish(&repo.root, &work, fate, true).is_err());
        assert!(repo.wt.join("novo").exists() && repo.has_branch());
    }

    #[test]
    fn a_worktree_git_cannot_read_is_never_removed() {
        let repo = repo();
        repo.commit("dois");
        let index = repo.root.join(".git/worktrees/loja-claude/index");
        std::fs::write(&index, "estragado").unwrap();
        let work = repo.work();
        assert!(work.unreadable);
        let fate = work.branch_fate(Some("main"), None);
        assert_eq!(fate, BranchFate::Kept);
        assert!(finish(&repo.root, &work, fate, true).is_err());
        assert!(repo.wt.join("dois").exists() && repo.has_branch());
    }

    #[test]
    fn a_folder_deleted_outside_can_still_be_cleaned() {
        let repo = repo();
        repo.commit("dois");
        std::fs::remove_dir_all(&repo.wt).unwrap();
        let seen = read(&repo.root).unwrap();
        let work = &seen.works[0];
        assert!(work.missing);
        assert_eq!(work.ahead, 1);
        finish(
            &repo.root,
            work,
            work.branch_fate(Some("main"), None),
            false,
        )
        .unwrap();
        assert!(repo.has_branch());
        assert!(read(&repo.root).unwrap().works.is_empty());
    }
}
