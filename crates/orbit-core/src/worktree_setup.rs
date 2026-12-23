//! Preparo de uma worktree nova: copiar os arquivos que o git ignora (`.env` e afins) e
//! sugerir o comando que instala as dependências.
//!
//! As escolhas ficam no `config.toml` da pessoa, por repositório, e nunca num arquivo do
//! próprio projeto: um repositório baixado não consegue mandar o Orbit rodar um comando.

use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::git;

/// O que é copiado quando a pessoa não escolheu nada.
pub const DEFAULT_COPY: &str = ".env, .env.*, .envrc, .claude/settings.local.json";

/// Arquivos demais ou grandes demais não são configuração local.
const MAX_FILES: usize = 200;
const MAX_FILE_BYTES: u64 = 5 * 1024 * 1024;

/// Preparo escolhido para um repositório.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorktreeSetup {
    /// Padrões separados por vírgula; `None` usa [`DEFAULT_COPY`] e vazio não copia nada.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub copy: Option<String>,
    /// Comando que roda num terminal na worktree nova; vazio não roda nada.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub command: String,
}

impl WorktreeSetup {
    pub fn copy_text(&self) -> &str {
        self.copy.as_deref().unwrap_or(DEFAULT_COPY)
    }

    pub fn command(&self) -> Option<&str> {
        Some(self.command.trim()).filter(|c| !c.is_empty())
    }

    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// Árvore principal do repositório que contém `dir`; dentro de uma worktree, a de onde ela
/// saiu. É a chave de [`WorktreeSetup`] no `config.toml`. Só lê arquivos, sem chamar o git.
pub fn main_repo_root(dir: &Path) -> Option<PathBuf> {
    let root = dir.ancestors().find(|d| d.join(".git").exists())?;
    let dot_git = root.join(".git");
    let main = if dot_git.is_file() {
        // `gitdir: /repo/.git/worktrees/nome`
        std::fs::read_to_string(&dot_git)
            .ok()
            .and_then(|text| {
                // Pode ser relativo a worktree (`worktree.useRelativePaths`).
                let git_dir = root.join(text.trim().strip_prefix("gitdir:")?.trim());
                let common = git_dir.parent()?.parent()?;
                (git_dir.parent()?.file_name()? == "worktrees" && common.file_name()? == ".git")
                    .then(|| common.parent().map(Path::to_path_buf))?
            })
            .unwrap_or_else(|| root.to_path_buf())
    } else {
        root.to_path_buf()
    };
    Some(dunce::canonicalize(&main).unwrap_or(main))
}

/// Copia de `from` para `to` os arquivos ignorados pelo git que casam com `patterns`
/// (separados por vírgula). Um arquivo que o git não ignora fica de fora: na worktree, um
/// `git add .` do agente o levaria para o commit. Nunca troca um arquivo que já existe.
/// Devolve os caminhos copiados.
///
/// Um padrão sem barra vale para o nome do arquivo em qualquer pasta; com barra, para o
/// caminho desde a raiz. `*` vale por qualquer texto dentro de um nome.
pub fn copy_files(from: &Path, to: &Path, patterns: &str) -> Vec<String> {
    let patterns: Vec<&str> = patterns
        .split([',', '\n'])
        .map(|p| p.trim().trim_start_matches("./"))
        .filter(|p| !p.is_empty())
        .collect();
    if patterns.is_empty() {
        return Vec::new();
    }
    let mut found = ignored_files(from);
    // O git resume numa linha só uma pasta toda ignorada, então caminhos exatos são
    // perguntados um a um.
    for pattern in patterns.iter().filter(|p| !p.contains('*')) {
        if from.join(pattern).is_file() && is_ignored(from, pattern) {
            found.push(pattern.to_string());
        }
    }
    found.sort();
    found.dedup();
    let mut copied = Vec::new();
    for rel in found {
        if copied.len() >= MAX_FILES {
            break;
        }
        if patterns.iter().any(|p| matches(p, &rel)) && copy_one(from, to, &rel) {
            copied.push(rel);
        }
    }
    copied
}

fn copy_one(from: &Path, to: &Path, rel: &str) -> bool {
    // Um padrão como `../segredo` não sai do repositório.
    if !Path::new(rel)
        .components()
        .all(|c| matches!(c, Component::Normal(_)))
    {
        return false;
    }
    let (source, target) = (from.join(rel), to.join(rel));
    let fits = std::fs::metadata(&source).is_ok_and(|m| m.is_file() && m.len() <= MAX_FILE_BYTES);
    if !fits || target.symlink_metadata().is_ok() {
        return false;
    }
    if let Some(parent) = target.parent() {
        if std::fs::create_dir_all(parent).is_err() {
            return false;
        }
    }
    std::fs::copy(&source, &target).is_ok()
}

/// Arquivos que o git ignora, com `/` entre as pastas. Pastas inteiras ignoradas
/// (`node_modules/`) não são abertas.
fn ignored_files(root: &Path) -> Vec<String> {
    let args = [
        "ls-files",
        "-z",
        "--others",
        "--ignored",
        "--exclude-standard",
        "--directory",
    ];
    let Ok(out) = git::run(root, &args) else {
        return Vec::new();
    };
    String::from_utf8_lossy(&out.stdout)
        .split('\0')
        .filter(|p| !p.is_empty() && !p.ends_with('/'))
        .map(str::to_string)
        .collect()
}

/// `check-ignore` não considera ignorado um arquivo que já está no git.
fn is_ignored(root: &Path, rel: &str) -> bool {
    git::run_checked(root, &["check-ignore", "-q", "--", rel]).is_ok()
}

fn matches(pattern: &str, rel: &str) -> bool {
    if !pattern.contains('/') {
        let name = rel.rsplit('/').next().unwrap_or(rel);
        return wildcard(pattern, name);
    }
    let (mut p, mut r) = (pattern.split('/'), rel.split('/'));
    loop {
        match (p.next(), r.next()) {
            (None, None) => return true,
            (Some(p), Some(r)) if wildcard(p, r) => {}
            _ => return false,
        }
    }
}

/// `*` vale por qualquer texto, inclusive vazio.
fn wildcard(pattern: &str, name: &str) -> bool {
    let mut parts = pattern.split('*');
    let first = parts.next().unwrap_or_default();
    let Some(mut rest) = name.strip_prefix(first) else {
        return false;
    };
    let mut parts = parts.peekable();
    if parts.peek().is_none() {
        return rest.is_empty();
    }
    while let Some(part) = parts.next() {
        if parts.peek().is_none() {
            return rest.ends_with(part);
        }
        match rest.find(part) {
            Some(at) => rest = &rest[at + part.len()..],
            None => return false,
        }
    }
    true
}

/// Comando que instala as dependências, pelo arquivo de travas do projeto. É só uma sugestão:
/// nada roda sem a pessoa aceitar.
pub fn suggest_command(root: &Path) -> Option<&'static str> {
    const BY_FILE: &[(&str, &str)] = &[
        ("pnpm-lock.yaml", "pnpm install"),
        ("yarn.lock", "yarn install"),
        ("bun.lock", "bun install"),
        ("bun.lockb", "bun install"),
        ("package-lock.json", "npm ci"),
        ("package.json", "npm install"),
        ("uv.lock", "uv sync"),
        ("poetry.lock", "poetry install"),
        ("composer.lock", "composer install"),
        ("Gemfile.lock", "bundle install"),
        ("go.sum", "go mod download"),
        ("Cargo.lock", "cargo fetch"),
    ];
    BY_FILE
        .iter()
        .find(|(file, _)| root.join(file).is_file())
        .map(|(_, command)| *command)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("orbit-wt-{name}-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dunce::canonicalize(dir).unwrap()
    }

    fn git(dir: &Path, args: &[&str]) -> bool {
        Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@t"])
            .args(args)
            .current_dir(dir)
            .output()
            .is_ok_and(|o| o.status.success())
    }

    fn write(root: &Path, rel: &str, text: &str) {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    #[test]
    fn patterns_match_names_anywhere_and_paths_from_the_root() {
        assert!(matches(".env", ".env"));
        assert!(matches(".env", "apps/web/.env"));
        assert!(!matches(".env", ".env.local"));
        assert!(matches(".env.*", "apps/web/.env.local"));
        assert!(!matches(".env.*", ".environment"));
        assert!(matches("config/*.local.json", "config/a.local.json"));
        assert!(!matches("config/*.local.json", "x/config/a.local.json"));
        assert!(!matches("config/*", "config/a/b"));
        assert!(matches("*", "qualquer"));
        assert!(wildcard("a*b*c", "a1b2c"));
        assert!(!wildcard("a*b*c", "a1c"));
        assert!(!wildcard("ab*ba", "aba"));
    }

    #[test]
    fn copies_only_ignored_files_and_never_replaces() {
        let base = temp("copy");
        let repo = base.join("repo");
        let wt = base.join("wt");
        write(&repo, "src/a.txt", "a");
        write(&repo, ".env.example", "MODELO=1");
        write(&repo, "apps/web/x.txt", "x");
        write(
            &repo,
            ".gitignore",
            ".env\n.env.local\nnode_modules/\n.claude/settings.local.json\n",
        );
        if !git(&repo, &["init", "-q", "-b", "main"]) {
            return; // git indisponível
        }
        assert!(git(&repo, &["add", "."]));
        assert!(git(&repo, &["commit", "-qm", "um"]));
        write(&repo, ".env", "SEGREDO=1");
        write(&repo, "apps/web/.env", "WEB=1");
        write(&repo, ".env.local", "LOCAL=1");
        // Sem regra no .gitignore, o agente poderia levar este para um commit.
        write(&repo, ".env.producao", "SOLTO=1");
        write(&repo, "node_modules/pacote/.env", "NAO=1");
        write(&repo, ".claude/settings.local.json", "{}");
        write(&base, "fora.txt", "fora");
        // Uma cópia rastreada e mudada fica como está na branch nova.
        write(&repo, ".env.example", "MODELO=2");
        let wt_text = wt.to_string_lossy().into_owned();
        assert!(git(
            &repo,
            &["worktree", "add", "-q", "-b", "nova", &wt_text]
        ));
        write(&wt, ".env.local", "JA=1");

        assert_eq!(
            copy_files(&repo, &wt, DEFAULT_COPY),
            [".claude/settings.local.json", ".env", "apps/web/.env"]
        );
        let read = |rel: &str| std::fs::read_to_string(wt.join(rel)).unwrap();
        assert_eq!(read(".env"), "SEGREDO=1");
        assert_eq!(read(".env.local"), "JA=1");
        assert_eq!(read(".env.example"), "MODELO=1");
        assert!(!wt.join("node_modules").exists());
        assert!(!wt.join(".env.producao").exists());

        assert!(copy_files(&repo, &wt, "").is_empty());
        assert!(copy_files(&repo, &wt, "../fora.txt").is_empty());

        // A worktree e uma subpasta dela levam à mesma árvore principal.
        assert_eq!(main_repo_root(&repo.join("src")), Some(repo.clone()));
        assert_eq!(main_repo_root(&wt.join("src")), Some(repo.clone()));
        // Com `worktree.useRelativePaths`, o endereço é relativo à worktree.
        let name = repo.file_name().unwrap().to_string_lossy();
        let admin = std::fs::read_to_string(wt.join(".git")).unwrap();
        let admin = admin.trim().rsplit('/').next().unwrap();
        let relative = format!("gitdir: ../{name}/.git/worktrees/{admin}\n");
        std::fs::write(wt.join(".git"), relative).unwrap();
        assert_eq!(main_repo_root(&wt), Some(repo.clone()));
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn folder_without_git_has_no_root() {
        // A pasta temporária da máquina de testes não fica dentro de um repositório.
        let dir = temp("nogit");
        assert_eq!(main_repo_root(&dir), None);
        assert!(copy_files(&dir, &dir.join("x"), DEFAULT_COPY).is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn suggestion_follows_the_lock_file() {
        let dir = temp("lock");
        assert_eq!(suggest_command(&dir), None);
        write(&dir, "package.json", "{}");
        assert_eq!(suggest_command(&dir), Some("npm install"));
        write(&dir, "package-lock.json", "{}");
        assert_eq!(suggest_command(&dir), Some("npm ci"));
        write(&dir, "pnpm-lock.yaml", "");
        assert_eq!(suggest_command(&dir), Some("pnpm install"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn choices_round_trip_and_default_stays_out_of_the_file() {
        let setup = WorktreeSetup {
            copy: Some(String::new()),
            command: "npm ci".into(),
        };
        let text = toml::to_string(&setup).unwrap();
        assert_eq!(toml::from_str::<WorktreeSetup>(&text).unwrap(), setup);
        assert_eq!(setup.copy_text(), "");
        assert!(WorktreeSetup::default().is_default());
        assert_eq!(WorktreeSetup::default().copy_text(), DEFAULT_COPY);
        assert_eq!(WorktreeSetup::default().command(), None);
    }
}
