//! Clones a repository into the folder of a new project, with the `git` of the system.
//!
//! The address the person pastes is read here ([`CloneSource::parse`]): Git, GitHub and Azure
//! DevOps addresses, web pages of a repository, `owner/repo` and a whole `git clone` command.
//!
//! No secret ever reaches the command line, the address saved as `origin`, the messages or a
//! file. A password typed inside the address is taken out of it, and [`Login::Password`] reaches
//! git through a credential helper that reads it from the environment of that one process.

use std::fmt;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use crate::git::git_command_with_magic;
use crate::i18n::{tr, trf};

/// Variables read by the credential helper of [`Login::Password`].
const USER_VAR: &str = "ORBIT_CLONE_USER";
const PASSWORD_VAR: &str = "ORBIT_CLONE_PASSWORD";
/// Lines of git kept to explain a failure.
const TAIL_LINES: usize = 60;
/// Seconds without a single byte after which git gives the connection up.
const STALL_SECONDS: u32 = 60;

// ---- Address ----

/// A password or token. It never shows in `{:?}`.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("***")
    }
}

/// Who hosts the repository, for the login and the messages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Host {
    GitHub,
    AzureDevOps { org: String },
    Other(String),
}

/// How git logs in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Login {
    /// Whatever git already does on this computer: credential manager, SSH key, nothing.
    System,
    /// The account connected to the GitHub CLI, the way `gh repo clone` does.
    GitHubCli,
    Password {
        user: String,
        password: Secret,
    },
}

/// A repository to clone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloneSource {
    /// Address for git, with no password in it.
    pub url: String,
    pub host: Host,
    /// Name of the repository, ready to be the name of a folder.
    pub name: String,
    /// What to show: `github.com/acme/loja`.
    pub label: String,
    /// User and password that came inside the address.
    typed: Option<(String, Secret)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceError {
    Empty,
    /// Not an address Orbit knows how to read.
    Unknown,
    /// `ext::` and the like, which make git run a program.
    Refused,
}

impl fmt::Display for SourceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Empty => tr("Informe o endereço do repositório."),
            Self::Unknown => tr("Não reconheci este endereço. Cole o endereço HTTPS ou SSH do repositório."),
            Self::Refused => tr("Este tipo de endereço executa um programa, então o Orbit não o usa. Cole o endereço HTTPS ou SSH."),
        })
    }
}

impl CloneSource {
    /// Reads what the person pasted or typed.
    pub fn parse(raw: &str) -> Result<Self, SourceError> {
        let raw = raw.trim();
        let raw = raw
            .strip_prefix(['"', '\''])
            .and_then(|r| r.strip_suffix(['"', '\'']))
            .unwrap_or(raw)
            .trim();
        if raw.is_empty() {
            return Err(SourceError::Empty);
        }
        if let Some(rest) = raw.strip_prefix("git clone ") {
            // The options stay behind: only the address matters here.
            return rest
                .split_whitespace()
                .filter(|word| !word.starts_with('-'))
                .find_map(|word| match Self::parse(word) {
                    Err(SourceError::Unknown | SourceError::Empty) => None,
                    found => Some(found),
                })
                .unwrap_or(Err(SourceError::Unknown));
        }
        if raw.starts_with('-') || raw.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return Err(SourceError::Unknown);
        }
        if let Some((transport, _)) = raw.split_once("::") {
            if !transport.contains(['/', ':', '@', '[']) {
                return Err(SourceError::Refused);
            }
        }
        if let Some((scheme, rest)) = raw.split_once("://") {
            return match scheme.to_ascii_lowercase().as_str() {
                scheme @ ("https" | "http") => web_source(scheme, rest),
                "ssh" | "git+ssh" | "ssh+git" => ssh_source(rest),
                "git" => plain_source("git", rest),
                "file" => file_source(raw, rest),
                _ => Err(SourceError::Unknown),
            };
        }
        if let Some((left, path)) = raw.split_once(':') {
            // A single letter is a Windows drive, not a server.
            if left.len() < 2 || left.contains(['/', '\\']) {
                return Err(SourceError::Unknown);
            }
            return scp_source(left, path);
        }
        let parts: Vec<&str> = raw.trim_end_matches('/').split('/').collect();
        let simple = |s: &&str| {
            !s.is_empty()
                && !s.starts_with('.')
                && s.chars()
                    .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
        };
        // `github.com/acme/loja`, as the browser shows it.
        if parts.len() > 2 && parts[0].contains('.') && simple(&parts[0]) {
            return web_source("https", raw);
        }
        if parts.len() == 2 && parts.iter().all(simple) {
            return web_source("https", &format!("github.com/{raw}"));
        }
        Err(SourceError::Unknown)
    }

    /// Same value for every address of the same repository (HTTPS, SSH, with or without `.git`).
    pub fn key(&self) -> String {
        self.label.to_lowercase()
    }

    /// Logins worth trying, in order. `azure_token` is a token saved for the organization.
    ///
    /// The one the person chose comes first and the login git already has comes last, so a token
    /// without access to code does not get in the way of the credential manager.
    pub fn logins(&self, github_cli: bool, azure_token: Option<String>) -> Vec<Login> {
        let mut logins = Vec::new();
        if let Some((user, password)) = &self.typed {
            logins.push(Login::Password {
                user: user.clone(),
                password: password.clone(),
            });
        }
        if self.url.starts_with("https://") {
            match &self.host {
                Host::GitHub if github_cli => logins.push(Login::GitHubCli),
                Host::AzureDevOps { .. } => {
                    if let Some(token) = azure_token.filter(|t| !t.trim().is_empty()) {
                        logins.push(Login::Password {
                            user: "orbit".into(),
                            password: Secret::new(token.trim()),
                        });
                    }
                }
                _ => {}
            }
        }
        logins.push(Login::System);
        logins
    }

    pub fn uses_ssh(&self) -> bool {
        self.url.starts_with("ssh://") || !self.url.contains("://")
    }

    /// `https://host` for the credential settings of git.
    fn origin(&self) -> Option<&str> {
        let after = self.url.find("://")? + 3;
        let end = self.url[after..]
            .find('/')
            .map_or(self.url.len(), |at| after + at);
        self.url.starts_with("http").then(|| &self.url[..end])
    }
}

/// Splits `user:password@host`.
fn split_login(authority: &str) -> (Option<&str>, &str) {
    match authority.rsplit_once('@') {
        Some((login, host)) => (Some(login), host),
        None => (None, authority),
    }
}

fn segments(path: &str) -> Vec<&str> {
    let path = path.split(['?', '#']).next().unwrap_or(path);
    path.split('/').filter(|s| !s.is_empty()).collect()
}

fn strip_git(name: &str) -> &str {
    name.strip_suffix(".git").unwrap_or(name)
}

/// A user name alone that is in fact a token, as in `https://ghp_xxx@github.com/...`.
fn looks_like_token(user: &str) -> bool {
    const PREFIXES: [&str; 7] = [
        "ghp_",
        "gho_",
        "ghu_",
        "ghs_",
        "github_pat_",
        "glpat-",
        "ATBB",
    ];
    PREFIXES.iter().any(|p| user.starts_with(p)) || user.len() >= 40
}

fn valid_host(host: &str) -> bool {
    !host.is_empty()
        && !host.starts_with('-')
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.:[]".contains(c))
}

fn web_source(scheme: &str, rest: &str) -> Result<CloneSource, SourceError> {
    let (authority, path) = rest.split_once('/').ok_or(SourceError::Unknown)?;
    let (login, host) = split_login(authority);
    let host = host.to_ascii_lowercase();
    if !valid_host(&host) {
        return Err(SourceError::Unknown);
    }
    let parts = segments(path);
    // The path goes on to git and to messages, so nothing odd may ride in it.
    if parts.is_empty() || parts.contains(&"..") {
        return Err(SourceError::Unknown);
    }

    let mut user_in_url = None;
    let mut typed = None;
    match login.map(|l| l.split_once(':').unwrap_or((l, ""))) {
        Some((user, password)) if !password.is_empty() => {
            typed = Some((decode(user), Secret::new(decode(password))));
        }
        Some((token, _)) if looks_like_token(token) => {
            typed = Some((decode(token), Secret::new(decode(token))));
        }
        Some((user, _)) if !user.is_empty() => user_in_url = Some(user),
        _ => {}
    }

    if host == "github.com" || host == "www.github.com" {
        let [owner, repo, ..] = parts[..] else {
            return Err(SourceError::Unknown);
        };
        let repo = strip_git(repo);
        return Ok(CloneSource {
            url: format!("https://github.com/{owner}/{repo}.git"),
            host: Host::GitHub,
            name: folder_name(repo),
            label: format!("github.com/{owner}/{repo}"),
            typed,
        });
    }
    if let Some(azure) = azure_parts(&host, &parts) {
        // Azure DevOps puts the organization as the user of the address it offers to copy. It
        // says nothing the path does not, and would stand in the way of the login.
        let (org, project, repo) = azure?;
        return Ok(CloneSource {
            url: format!("{scheme}://{host}/{}", azure_path(&parts)),
            typed,
            ..azure_source(&org, &project, &repo)
        });
    }

    // Pages of GitLab (`/-/tree/main`) and of Bitbucket (`/src/main`) lead to the repository.
    let end = match parts.iter().position(|p| *p == "-") {
        Some(at) => at,
        None if host == "bitbucket.org" => parts.len().min(2),
        None => parts.len(),
    };
    let parts = &parts[..end];
    let last = *parts.last().ok_or(SourceError::Unknown)?;
    let user = user_in_url.map(|u| format!("{u}@")).unwrap_or_default();
    let path = parts.join("/");
    Ok(CloneSource {
        url: format!("{scheme}://{user}{host}/{path}"),
        name: folder_name(&decode(strip_git(last))),
        label: format!("{host}/{}", decode(strip_git(&path))),
        host: Host::Other(host),
        typed,
    })
}

/// Organization, project and repository of an Azure DevOps web address. `None` when the server
/// is another one, `Some(Err)` when the address does not reach a repository.
#[allow(clippy::type_complexity)]
fn azure_parts(
    host: &str,
    parts: &[&str],
) -> Option<Result<(String, String, String), SourceError>> {
    let (org, rest) = if host == "dev.azure.com" {
        (parts.first().map(|o| decode(o)), parts.get(1..)?)
    } else if host == "ssh.dev.azure.com" {
        // Shape that `parse_git_remote_url` gives to an SSH address.
        return Some(match parts {
            ["v3", org, project, repo] => Ok((decode(org), decode(project), decode(repo))),
            _ => Err(SourceError::Unknown),
        });
    } else {
        let org = host.strip_suffix(".visualstudio.com")?;
        let skip = usize::from(
            parts
                .first()
                .is_some_and(|p| p.eq_ignore_ascii_case("DefaultCollection")),
        );
        (Some(org.to_string()), &parts[skip..])
    };
    let org = org.unwrap_or_default();
    Some(match rest {
        ["_git", repo, ..] => Ok((org, decode(repo), decode(repo))),
        [project, "_git", repo, ..] => Ok((org, decode(project), decode(repo))),
        _ => Err(SourceError::Unknown),
    })
}

/// The path of the address up to the repository, without what only the web page uses.
fn azure_path(parts: &[&str]) -> String {
    let end = parts
        .iter()
        .position(|p| *p == "_git")
        .map_or(parts.len(), |at| (at + 2).min(parts.len()));
    parts[..end].join("/")
}

fn azure_source(org: &str, project: &str, repo: &str) -> CloneSource {
    CloneSource {
        url: String::new(),
        host: Host::AzureDevOps { org: org.into() },
        name: folder_name(repo),
        label: format!("dev.azure.com/{org}/{project}/{repo}"),
        typed: None,
    }
}

fn ssh_source(rest: &str) -> Result<CloneSource, SourceError> {
    let (authority, path) = rest.split_once('/').ok_or(SourceError::Unknown)?;
    let (login, host) = split_login(authority);
    // A password in an SSH address is not used by git; it only would stay written in the project.
    let user = login.map(|l| l.split(':').next().unwrap_or(l));
    let source = remote_source(host.split(':').next().unwrap_or(host), user, path)?;
    let user = user.map(|u| format!("{u}@")).unwrap_or_default();
    if !valid_host(host) {
        return Err(SourceError::Unknown);
    }
    Ok(CloneSource {
        url: format!("ssh://{user}{host}/{path}"),
        ..source
    })
}

fn scp_source(left: &str, path: &str) -> Result<CloneSource, SourceError> {
    let (user, host) = split_login(left);
    let source = remote_source(host, user, path)?;
    Ok(CloneSource {
        url: format!("{left}:{path}"),
        ..source
    })
}

/// What an SSH address says, whichever way it is written.
fn remote_source(host: &str, user: Option<&str>, path: &str) -> Result<CloneSource, SourceError> {
    let parts = segments(path);
    let last = *parts.last().ok_or(SourceError::Unknown)?;
    let odd_user = user.is_some_and(|u| u.starts_with('-') || u.contains(':'));
    if !valid_host(host) || odd_user || path.starts_with('-') {
        return Err(SourceError::Unknown);
    }
    let host = host.to_ascii_lowercase();
    if host == "ssh.dev.azure.com" || host == "vs-ssh.visualstudio.com" {
        let ["v3", org, project, repo] = parts[..] else {
            return Err(SourceError::Unknown);
        };
        return Ok(azure_source(&decode(org), &decode(project), &decode(repo)));
    }
    let path = parts.join("/");
    Ok(CloneSource {
        url: String::new(),
        name: folder_name(&decode(strip_git(last))),
        label: format!("{host}/{}", decode(strip_git(&path))),
        host: if host == "github.com" {
            Host::GitHub
        } else {
            Host::Other(host)
        },
        typed: None,
    })
}

fn plain_source(scheme: &str, rest: &str) -> Result<CloneSource, SourceError> {
    let (host, path) = rest.split_once('/').ok_or(SourceError::Unknown)?;
    Ok(CloneSource {
        url: format!("{scheme}://{host}/{path}"),
        ..remote_source(host, None, path)?
    })
}

fn file_source(raw: &str, rest: &str) -> Result<CloneSource, SourceError> {
    let path = decode(rest.trim_end_matches(['/', '\\']));
    let last = path
        .rsplit(['/', '\\'])
        .next()
        .filter(|s| !s.is_empty())
        .ok_or(SourceError::Unknown)?;
    Ok(CloneSource {
        url: raw.to_string(),
        name: folder_name(strip_git(last)),
        label: strip_git(&path).to_string(),
        host: Host::Other(String::new()),
        typed: None,
    })
}

/// Undoes `%20` and the like. What is not valid stays as it is.
fn decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let code = (bytes[at] == b'%')
            .then(|| s.get(at + 1..at + 3))
            .flatten()
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        match code {
            Some(byte) => {
                out.push(byte);
                at += 3;
            }
            None => {
                out.push(bytes[at]);
                at += 1;
            }
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| s.to_string())
}

// ---- Folder ----

/// Names Windows keeps for devices, with or without an extension.
fn is_reserved(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).to_ascii_uppercase();
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.ends_with(|c: char| ('1'..='9').contains(&c)))
}

/// A folder name valid in the three systems, from the name of a repository.
fn folder_name(repo: &str) -> String {
    let name: String = repo
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '-',
            c if c.is_control() => '-',
            c => c,
        })
        .collect();
    let name = name.trim().trim_end_matches(['.', ' ']);
    if name.is_empty() || name.chars().all(|c| c == '.') {
        return "repo".into();
    }
    if is_reserved(name) {
        return format!("repo-{name}");
    }
    name.to_string()
}

/// `None` when `name` can be the folder of the project; otherwise what is wrong with it.
pub fn folder_name_problem(name: &str) -> Option<&'static str> {
    let name = name.trim();
    if name.is_empty() {
        return Some(tr("Informe o nome da pasta."));
    }
    if name.contains(['/', '\\']) || name == "." || name == ".." {
        return Some(tr("O nome da pasta não pode ter barras."));
    }
    (folder_name(name) != name).then(|| tr("Este nome não serve para uma pasta. Tire os símbolos."))
}

/// What is already in the place the project would go to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// Nothing there, or an empty folder.
    Free,
    /// The very same repository is already cloned there.
    SameRepo,
    /// A folder with something in it, or a file.
    Taken,
}

/// Looks at `dest` before cloning. Runs `git`, so it belongs outside the interface thread.
pub fn look_at(dest: &Path, source: &CloneSource) -> Place {
    match std::fs::symlink_metadata(dest) {
        Err(_) => Place::Free,
        Ok(_) if is_empty_dir(dest) => Place::Free,
        Ok(_) => {
            let here = dest
                .join(".git")
                .exists()
                .then(|| crate::links::detect_git_remote_in_dir(dest))
                .flatten()
                .and_then(|remote| CloneSource::parse(&remote.web_url).ok());
            match here {
                Some(here) if here.key() == source.key() => Place::SameRepo,
                _ => Place::Taken,
            }
        }
    }
}

fn is_empty_dir(path: &Path) -> bool {
    std::fs::read_dir(path).is_ok_and(|mut entries| entries.next().is_none())
}

// ---- Progress ----

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Stage {
    #[default]
    Connecting,
    /// The server is packing what it will send.
    Preparing,
    Receiving,
    Resolving,
    /// Writing the files of the branch.
    Files,
}

impl Stage {
    /// In the interface language.
    pub fn label(self) -> &'static str {
        match self {
            Self::Connecting => tr("Conectando ao servidor"),
            Self::Preparing => tr("O servidor está preparando os arquivos"),
            Self::Receiving => tr("Baixando"),
            Self::Resolving => tr("Montando o histórico"),
            Self::Files => tr("Escrevendo os arquivos"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Progress {
    pub stage: Stage,
    /// 0 to 100 within the stage.
    pub percent: u8,
    /// `12.40 MiB | 3.10 MiB/s`, as git writes it.
    pub detail: String,
}

impl Progress {
    /// 0 to 1 over the whole clone. Most of the time goes in the download.
    pub fn fraction(&self) -> f32 {
        let (from, to) = match self.stage {
            Stage::Connecting => (0.0, 0.0),
            Stage::Preparing => (0.0, 0.05),
            Stage::Receiving => (0.05, 0.80),
            Stage::Resolving => (0.80, 0.90),
            Stage::Files => (0.90, 1.0),
        };
        from + (to - from) * f32::from(self.percent.min(100)) / 100.0
    }

    /// Reads a line of `git clone --progress`.
    fn parse(line: &str) -> Option<Self> {
        let line = line.trim();
        let line = line.strip_prefix("remote: ").unwrap_or(line);
        let (name, rest) = line.split_once(':')?;
        let stage = match name {
            "Enumerating objects" | "Counting objects" | "Compressing objects" => Stage::Preparing,
            "Receiving objects" => Stage::Receiving,
            "Resolving deltas" => Stage::Resolving,
            "Updating files" | "Checking out files" | "Filtering content" => Stage::Files,
            _ => return None,
        };
        let percent = rest
            .split_once('%')
            .and_then(|(n, _)| n.trim().parse::<u8>().ok())
            .unwrap_or(0)
            .min(100);
        let detail = match stage {
            Stage::Receiving => rest
                .split_once("), ")
                .map(|(_, d)| d.trim_end_matches(", done.").trim().to_string())
                .unwrap_or_default(),
            _ => String::new(),
        };
        Some(Self {
            stage,
            percent,
            detail,
        })
    }
}

// ---- Failure ----

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    Cancelled,
    NoGit,
    /// The server asked for a login, or did not accept the one it got.
    Login,
    /// It does not exist, or this account does not see it.
    NotFound,
    /// SSH does not know this server yet.
    UnknownServer,
    Network,
    /// The place has something in it.
    PlaceTaken,
    /// The system did not let Orbit create the folder.
    Folder,
    DiskFull,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloneError {
    pub kind: Failure,
    /// What git or the system said, with no password in it.
    pub detail: String,
    /// Part of the clone could not be deleted.
    pub left_behind: bool,
}

impl CloneError {
    fn new(kind: Failure, detail: impl Into<String>) -> Self {
        Self {
            kind,
            detail: detail.into(),
            left_behind: false,
        }
    }

    /// What happened and what to do, in the interface language.
    pub fn message(&self, source: &CloneSource) -> String {
        match self.kind {
            Failure::Cancelled => tr("Clonagem cancelada.").into(),
            Failure::NoGit => tr("Não encontrei o git neste computador. Instale o git e tente de novo.").into(),
            Failure::Login if source.uses_ssh() => tr("O servidor não aceitou a sua chave SSH. Confira se ela está cadastrada na sua conta, ou use o endereço HTTPS.").into(),
            Failure::Login => match &source.host {
                Host::GitHub => tr("O GitHub não liberou o acesso. Confira o endereço ou rode gh auth login num terminal e tente de novo.").into(),
                Host::AzureDevOps { .. } => tr("O Azure DevOps pediu login. Conecte um token com leitura em Code e tente de novo.").into(),
                Host::Other(host) => trf(
                    "{host} pediu login. Entre pelo gerenciador de credenciais do git ou use o endereço SSH.",
                    &[("host", host)],
                ),
            },
            Failure::NotFound => tr("Repositório não encontrado. Confira o endereço e se a sua conta tem acesso a ele.").into(),
            Failure::UnknownServer => tr("O SSH ainda não conhece este servidor. Conecte uma vez pelo terminal para conferir a identidade dele, ou use o endereço HTTPS.").into(),
            Failure::Network => tr("A conexão com o servidor falhou. Confira a internet e tente de novo.").into(),
            Failure::PlaceTaken => tr("Já existe algo nessa pasta. Escolha outro nome ou outro lugar.").into(),
            Failure::Folder => tr("Não consegui criar a pasta. Escolha um lugar em que você possa gravar.").into(),
            Failure::DiskFull => tr("O disco ficou sem espaço durante a clonagem.").into(),
            Failure::Other => tr("O git não conseguiu clonar o repositório.").into(),
        }
    }
}

/// Finds the cause in what git wrote (always in English, see [`clone_command`]).
fn classify(lines: &[String]) -> Failure {
    let text = lines.join("\n").to_lowercase();
    let has = |needles: &[&str]| needles.iter().any(|n| text.contains(n));
    if has(&[
        "no space left on device",
        "disk quota exceeded",
        "not enough space",
    ]) {
        Failure::DiskFull
    } else if has(&[
        "host key verification failed",
        "remote host identification has changed",
    ]) {
        Failure::UnknownServer
    } else if has(&[
        "authentication failed",
        "could not read username",
        "could not read password",
        "permission denied (",
        "invalid username or",
        "invalid credentials",
        "terminal prompts disabled",
        "tf400813",
        "http basic: access denied",
        "returned error: 401",
        "returned error: 403",
    ]) {
        Failure::Login
    } else if has(&[
        "repository not found",
        "tf401019",
        "tf200016",
        "does not appear to be a git repository",
        "could not be found or you don't have permission",
        "returned error: 404",
        "' not found",
        "does not exist",
    ]) {
        Failure::NotFound
    } else if has(&[
        "could not resolve host",
        "failed to connect",
        "couldn't connect",
        "connection timed out",
        "connection refused",
        "connection reset",
        "connection closed",
        "operation timed out",
        "operation too slow",
        "network is unreachable",
        "no route to host",
        "early eof",
        "rpc failed",
        "unexpected disconnect",
        "the remote end hung up",
        "could not resolve hostname",
        "ssl_",
        "gnutls",
        "schannel",
        "returned error: 5",
    ]) {
        Failure::Network
    } else if has(&["already exists and is not an empty directory"]) {
        Failure::PlaceTaken
    } else if has(&["could not create work tree dir", "could not create leading"]) {
        Failure::Folder
    } else {
        Failure::Other
    }
}

/// The line that says the most: what the server answered, then what git concluded.
fn telling_line(lines: &[String]) -> String {
    let starts = |prefix: &str| {
        lines
            .iter()
            .map(|l| l.trim())
            .find(|l| l.to_lowercase().starts_with(prefix) && l.len() > prefix.len())
    };
    ["remote: tf", "remote: error", "fatal:", "error:", "ssh:"]
        .iter()
        .find_map(|p| starts(p))
        .or_else(|| lines.iter().rev().map(|l| l.trim()).find(|l| !l.is_empty()))
        .unwrap_or_default()
        .chars()
        .take(300)
        .collect()
}

/// Hides `user:password@` in addresses and any secret in use.
fn redact(line: &str, secrets: &[&str]) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(at) = rest.find("://") {
        let (before, after) = rest.split_at(at + 3);
        out.push_str(before);
        let end = after
            .find(|c: char| c == '/' || c.is_whitespace() || c == '\'' || c == '"')
            .unwrap_or(after.len());
        rest = match after[..end].rfind('@') {
            Some(login) => &after[login + 1..],
            None => after,
        };
    }
    out.push_str(rest);
    for secret in secrets.iter().filter(|s| s.len() >= 4) {
        out = out.replace(secret, "***");
    }
    out
}

// ---- Clone ----

pub struct CloneRequest {
    pub source: CloneSource,
    /// Folder of the new project; its parents are created when missing.
    pub dest: PathBuf,
    /// Tried in order while the server refuses the login.
    pub logins: Vec<Login>,
}

/// Clones and answers when it is over. Blocks: run it outside the interface thread.
///
/// Whatever was written is deleted when it fails or `cancel` turns true, and only that: a folder
/// that already existed stays, empty as it was.
pub fn clone_repository(
    request: &CloneRequest,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(Progress),
) -> Result<(), CloneError> {
    let place = Landing::prepare(&request.dest)?;
    let mut first: Option<CloneError> = None;
    for login in &request.logins {
        match attempt(request, login, cancel, on_progress) {
            Ok(()) => return Ok(()),
            Err(mut error) => {
                let retry = matches!(error.kind, Failure::Login | Failure::NotFound);
                error.left_behind = !place.empty();
                let stop = !retry || error.left_behind;
                // The refusal of the login the person chose says more than the one after it,
                // unless the next one went further.
                let keep = first.as_ref().is_none_or(|f| {
                    stop || (f.kind == Failure::Login && error.kind == Failure::NotFound)
                });
                if keep {
                    first = Some(error);
                }
                if stop {
                    break;
                }
                on_progress(Progress::default());
            }
        }
    }
    place.undo();
    Err(first.unwrap_or_else(|| CloneError::new(Failure::Other, "")))
}

/// The folder of the new project, and what Orbit created to have it.
struct Landing {
    dest: PathBuf,
    /// Folders that did not exist, from the outermost to `dest`.
    created: Vec<PathBuf>,
}

impl Landing {
    fn prepare(dest: &Path) -> Result<Self, CloneError> {
        let refused = |e: std::io::Error| {
            let kind = match e.raw_os_error() {
                // ENOSPC and ERROR_DISK_FULL.
                Some(28) if cfg!(unix) => Failure::DiskFull,
                Some(112) if cfg!(windows) => Failure::DiskFull,
                _ => Failure::Folder,
            };
            CloneError::new(kind, e.to_string())
        };
        if std::fs::symlink_metadata(dest).is_ok() {
            return if is_empty_dir(dest) {
                Ok(Self {
                    dest: dest.to_path_buf(),
                    created: Vec::new(),
                })
            } else {
                Err(CloneError::new(
                    Failure::PlaceTaken,
                    dest.display().to_string(),
                ))
            };
        }
        let mut missing: Vec<PathBuf> = dest
            .ancestors()
            .take_while(|p| !p.as_os_str().is_empty() && !p.exists())
            .map(Path::to_path_buf)
            .collect();
        missing.reverse();
        let mut landing = Self {
            dest: dest.to_path_buf(),
            created: Vec::new(),
        };
        for folder in missing {
            // `create_dir` fails when the folder appeared meanwhile, so what is in `created` is
            // certainly from this clone and can be deleted.
            if let Err(e) = std::fs::create_dir(&folder) {
                landing.undo();
                return Err(refused(e));
            }
            landing.created.push(folder);
        }
        Ok(landing)
    }

    /// Deletes what the clone wrote inside the folder. On Windows a file may stay locked for a
    /// moment after its program ends, so it insists for a while.
    fn empty(&self) -> bool {
        for pause in [0, 100, 300, 600, 1000, 2000] {
            std::thread::sleep(Duration::from_millis(pause));
            let Ok(entries) = std::fs::read_dir(&self.dest) else {
                return true;
            };
            let mut clean = true;
            for entry in entries.flatten() {
                clean &= remove(&entry.path());
            }
            if clean {
                return true;
            }
        }
        false
    }

    /// Deletes the folders this clone created, as long as nothing is in them.
    fn undo(&self) {
        for folder in self.created.iter().rev() {
            if std::fs::remove_dir(folder).is_err() {
                break;
            }
        }
    }
}

/// Deletes a file or folder, without following links. Git leaves its objects read-only.
fn remove(path: &Path) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return true;
    };
    if meta.is_dir() {
        if std::fs::remove_dir_all(path).is_ok() {
            return true;
        }
        let mut clean = true;
        for entry in std::fs::read_dir(path).into_iter().flatten().flatten() {
            clean &= remove(&entry.path());
        }
        return clean && std::fs::remove_dir(path).is_ok();
    }
    #[cfg(windows)]
    {
        let mut permissions = meta.permissions();
        if permissions.readonly() {
            #[allow(clippy::permissions_set_readonly_false)]
            permissions.set_readonly(false);
            let _ = std::fs::set_permissions(path, permissions);
        }
    }
    std::fs::remove_file(path).is_ok()
}

fn clone_command(request: &CloneRequest, login: &Login) -> Command {
    let source = &request.source;
    let parent = request.dest.parent().unwrap_or(&request.dest);
    let mut cmd = git_command_with_magic(parent);
    // The causes are found by the words of git, so it has to speak English.
    cmd.env("LC_ALL", "C")
        .env("GIT_ALLOW_PROTOCOL", "https:http:ssh:git:file")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .arg("-c")
        .arg("http.lowSpeedLimit=1")
        .arg("-c")
        .arg(format!("http.lowSpeedTime={STALL_SECONDS}"));
    if let (Some(origin), Some(helper)) = (source.origin(), helper(login)) {
        // An empty value drops the helpers of the computer for this address; then comes ours.
        for value in ["", helper] {
            cmd.arg("-c")
                .arg(format!("credential.{origin}.helper={value}"));
        }
        // No window asking for a password: a refusal moves on to the next login.
        cmd.env("GIT_ASKPASS", "").env_remove("SSH_ASKPASS");
        if let Login::Password { user, password } = login {
            cmd.env(USER_VAR, user).env(PASSWORD_VAR, &password.0);
        }
    }
    if source.uses_ssh() {
        quiet_ssh(&mut cmd, parent);
    }
    cmd.args(["clone", "--progress"]);
    if cfg!(windows) {
        cmd.args(["--config", "core.longpaths=true"]);
    }
    cmd.arg("--").arg(&source.url).arg(&request.dest);
    cmd
}

/// Credential helper of a login. Git runs it in a shell (its own one on Windows); the names of
/// the variables are in the command line, their values are not.
fn helper(login: &Login) -> Option<&'static str> {
    match login {
        Login::System => None,
        Login::GitHubCli => Some("!gh auth git-credential"),
        Login::Password { .. } => Some(
            "!f() { test \"$1\" = get && printf 'username=%s\\npassword=%s\\n' \"$ORBIT_CLONE_USER\" \"$ORBIT_CLONE_PASSWORD\"; }; f",
        ),
    }
}

/// SSH asks in the terminal, and the terminal Orbit was opened from may be one nobody sees. With
/// no window to ask in, it fails at once and says why. A command the person set stays.
fn quiet_ssh(cmd: &mut Command, cwd: &Path) {
    let set = |name: &str| std::env::var_os(name).is_some_and(|v| !v.is_empty());
    if set("SSH_ASKPASS") {
        cmd.env("SSH_ASKPASS_REQUIRE", "force");
        return;
    }
    if set("GIT_SSH_COMMAND") || set("GIT_SSH") {
        return;
    }
    let configured = git_command_with_magic(cwd)
        .args(["config", "--get", "core.sshCommand"])
        .output()
        .is_ok_and(|o| o.status.success());
    if !configured {
        cmd.env(
            "GIT_SSH_COMMAND",
            "ssh -o BatchMode=yes -o ConnectTimeout=20 -o ServerAliveInterval=15 -o ServerAliveCountMax=4",
        );
    }
}

fn attempt(
    request: &CloneRequest,
    login: &Login,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(Progress),
) -> Result<(), CloneError> {
    let mut cmd = clone_command(request, login);
    cmd.stdout(Stdio::null()).stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        cmd.process_group(0);
    }
    if cancel.load(Ordering::SeqCst) {
        return Err(CloneError::new(Failure::Cancelled, ""));
    }
    let mut child = cmd.spawn().map_err(|e| {
        let kind = match e.kind() {
            std::io::ErrorKind::NotFound => Failure::NoGit,
            _ => Failure::Other,
        };
        CloneError::new(kind, e.to_string())
    })?;
    let secret = match login {
        Login::Password { password, .. } => vec![password.0.clone()],
        _ => Vec::new(),
    };
    let (tx, rx) = mpsc::channel();
    if let Some(stderr) = child.stderr.take() {
        std::thread::spawn(move || read_lines(stderr, &tx));
    }

    let mut tail: Vec<String> = Vec::new();
    let mut take = |line: String, on_progress: &mut dyn FnMut(Progress)| {
        if let Some(progress) = Progress::parse(&line) {
            on_progress(progress);
        } else {
            let secrets: Vec<&str> = secret.iter().map(String::as_str).collect();
            if tail.len() == TAIL_LINES {
                tail.remove(0);
            }
            tail.push(redact(&line, &secrets));
        }
    };
    let status = loop {
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(line) => take(line, on_progress),
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        if cancel.load(Ordering::SeqCst) {
            kill_tree(&mut child);
            return Err(CloneError::new(Failure::Cancelled, ""));
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {}
            Err(e) => {
                kill_tree(&mut child);
                return Err(CloneError::new(Failure::Other, e.to_string()));
            }
        }
    };
    // What was still in the pipe. A program git left behind may hold it open, so it has a limit.
    let until = Instant::now() + Duration::from_secs(2);
    while let Ok(line) = rx.recv_timeout(until.saturating_duration_since(Instant::now())) {
        take(line, on_progress);
    }
    if status.success() {
        return Ok(());
    }
    Err(CloneError::new(classify(&tail), telling_line(&tail)))
}

/// Git rewrites the progress on the same line with `\r`.
fn read_lines(mut stream: impl Read, tx: &mpsc::Sender<String>) {
    let mut buffer = [0u8; 4096];
    let mut line: Vec<u8> = Vec::new();
    while let Ok(n) = stream.read(&mut buffer) {
        if n == 0 {
            break;
        }
        for &byte in &buffer[..n] {
            if byte == b'\n' || byte == b'\r' {
                if !line.is_empty() {
                    let text = String::from_utf8_lossy(&line).into_owned();
                    line.clear();
                    if tx.send(text).is_err() {
                        return;
                    }
                }
            } else {
                line.push(byte);
            }
        }
    }
    if !line.is_empty() {
        let _ = tx.send(String::from_utf8_lossy(&line).into_owned());
    }
}

/// Ends git and the programs it started (`git-remote-https`, `ssh`).
fn kill_tree(child: &mut Child) {
    #[cfg(unix)]
    {
        let _ = Command::new("kill")
            .args(["-KILL", "--", &format!("-{}", child.id())])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let _ = Command::new("taskkill")
            .args(["/T", "/F", "/PID", &child.id().to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .status();
    }
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(test)]
mod tests;
