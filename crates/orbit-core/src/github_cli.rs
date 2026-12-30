//! Pull request de uma branch pelo GitHub CLI (`gh`), com a conta que a pessoa já conectou nele:
//! estado, testes e criação. Sem o `gh`, sobra o endereço para abrir o PR no navegador.

use std::path::Path;
use std::process::{Command, Output, Stdio};

use serde_json::Value;

use crate::azure_boards::encode_segment as encode;
use crate::links::GitRemoteInfo;

const PR_FIELDS: &str =
    "number,title,url,state,isDraft,headRefOid,isCrossRepository,statusCheckRollup";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrState {
    Open,
    Merged,
    Closed,
}

/// Resultado dos testes do último commit de um PR.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Checks {
    pub passed: usize,
    pub running: usize,
    /// Nomes dos que falharam.
    pub failed: Vec<String>,
}

impl Checks {
    pub fn total(&self) -> usize {
        self.passed + self.running + self.failed.len()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BranchPr {
    pub number: u64,
    pub title: String,
    pub url: String,
    pub state: PrState,
    pub draft: bool,
    /// Commit em que o PR está (ou estava quando entrou).
    pub head: String,
    pub checks: Checks,
}

/// O `gh` não está instalado ou não está conectado a uma conta.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NoCli;

fn gh(dir: &Path, args: &[&str]) -> std::io::Result<Output> {
    let mut cmd = Command::new("gh");
    cmd.current_dir(dir)
        .args(args)
        .env("GH_PROMPT_DISABLED", "1")
        .env("NO_COLOR", "1")
        .stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd.output()
}

/// PR aberto de `branch` neste repositório; sem um aberto, o mais recente.
pub fn branch_pr(dir: &Path, branch: &str) -> Result<Option<BranchPr>, NoCli> {
    let head = format!("--head={branch}");
    let output = gh(
        dir,
        &[
            "pr",
            "list",
            &head,
            "--state=all",
            "--limit=10",
            "--json",
            PR_FIELDS,
        ],
    )
    .map_err(|_| NoCli)?;
    if !output.status.success() {
        return Err(NoCli);
    }
    Ok(pick_pr(&String::from_utf8_lossy(&output.stdout)))
}

/// PRs abertos da conta conectada neste repositório, com a branch de cada um.
pub fn my_open_prs(dir: &Path) -> Result<Vec<(String, BranchPr)>, NoCli> {
    let fields = format!("{PR_FIELDS},headRefName");
    let output = gh(
        dir,
        &[
            "pr",
            "list",
            "--author=@me",
            "--state=open",
            "--limit=30",
            "--json",
            &fields,
        ],
    )
    .map_err(|_| NoCli)?;
    if !output.status.success() {
        return Err(NoCli);
    }
    Ok(with_branches(&String::from_utf8_lossy(&output.stdout)))
}

fn with_branches(json: &str) -> Vec<(String, BranchPr)> {
    let items: Vec<Value> = serde_json::from_str(json).unwrap_or_default();
    items
        .iter()
        .filter_map(|item| Some((item["headRefName"].as_str()?.to_string(), parse_pr(item)?)))
        .collect()
}

/// Escolhe o PR da branch na saída de `gh pr list --json`. Um PR de fork pode ter uma branch
/// com o mesmo nome e fica de fora.
fn pick_pr(json: &str) -> Option<BranchPr> {
    let items: Vec<Value> = serde_json::from_str(json).ok()?;
    let mut prs: Vec<BranchPr> = items
        .iter()
        .filter(|item| item["isCrossRepository"] != Value::Bool(true))
        .filter_map(parse_pr)
        .collect();
    prs.sort_by_key(|pr| (pr.state != PrState::Open, std::cmp::Reverse(pr.number)));
    prs.into_iter().next()
}

fn parse_pr(item: &Value) -> Option<BranchPr> {
    let text = |key: &str| item[key].as_str().map(str::to_string);
    Some(BranchPr {
        number: item["number"].as_u64()?,
        title: text("title")?,
        url: text("url").filter(|url| url.starts_with("https://"))?,
        state: match item["state"].as_str()? {
            "OPEN" => PrState::Open,
            "MERGED" => PrState::Merged,
            _ => PrState::Closed,
        },
        draft: item["isDraft"].as_bool().unwrap_or(false),
        head: text("headRefOid").unwrap_or_default(),
        checks: parse_checks(&item["statusCheckRollup"]),
    })
}

fn parse_checks(rollup: &Value) -> Checks {
    let mut checks = Checks::default();
    for item in rollup.as_array().into_iter().flatten() {
        // Um teste do Actions traz `status` e `conclusion`; um status de fora, `state`.
        let field = |key: &str| item[key].as_str().filter(|v| !v.is_empty());
        let result = field("conclusion").or_else(|| field("state"));
        match result.unwrap_or_default() {
            "SUCCESS" | "NEUTRAL" | "SKIPPED" => checks.passed += 1,
            "" | "PENDING" | "EXPECTED" => checks.running += 1,
            _ => checks.failed.push(
                field("name")
                    .or_else(|| field("context"))
                    .unwrap_or("?")
                    .to_string(),
            ),
        }
    }
    checks
}

/// Repositório que a conta conectada no `gh` pode clonar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountRepo {
    /// `dono/nome`.
    pub full_name: String,
    pub description: String,
    pub private: bool,
    /// HTTPS ou SSH, conforme o protocolo escolhido no `gh`.
    pub clone_url: String,
}

/// Páginas de 100 lidas da lista, dos usados há menos tempo para os mais antigos.
const REPO_PAGES: usize = 5;

/// Verdadeiro quando o `gh` está instalado, conectado ou não.
pub fn is_installed() -> bool {
    gh(&std::env::temp_dir(), &["--version"]).is_ok_and(|o| o.status.success())
}

/// Repositórios da conta conectada: os dela, os em que colabora e os das organizações.
/// O erro diz se falta o `gh` ou o login ([`NoCli`]), ou traz o que ele respondeu.
pub fn account_repos() -> Result<Vec<AccountRepo>, Result<NoCli, String>> {
    let dir = std::env::temp_dir();
    let ssh = gh(
        &dir,
        &["config", "get", "git_protocol", "--host=github.com"],
    )
    .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).trim() == "ssh");
    let mut repos = Vec::new();
    for page in 1..=REPO_PAGES {
        let path = format!(
            "user/repos?per_page=100&page={page}&sort=pushed&affiliation=owner,collaborator,organization_member"
        );
        let output = gh(&dir, &["api", "--hostname=github.com", &path]).map_err(|_| Ok(NoCli))?;
        if !output.status.success() {
            let said = String::from_utf8_lossy(&output.stderr);
            // 4 é o código do `gh` para "falta entrar numa conta".
            if output.status.code() == Some(4) || said.contains("gh auth login") {
                return Err(Ok(NoCli));
            }
            return Err(Err(said.lines().next().unwrap_or_default().trim().into()));
        }
        let found = parse_repos(&String::from_utf8_lossy(&output.stdout), ssh);
        let last = found.len() < 100;
        repos.extend(found);
        if last {
            break;
        }
    }
    Ok(repos)
}

fn parse_repos(json: &str, ssh: bool) -> Vec<AccountRepo> {
    let items: Vec<Value> = serde_json::from_str(json).unwrap_or_default();
    items
        .iter()
        .filter_map(|item| {
            let text = |key: &str| item[key].as_str().unwrap_or_default().to_string();
            let url = text(if ssh { "ssh_url" } else { "clone_url" });
            Some(AccountRepo {
                full_name: item["full_name"].as_str()?.to_string(),
                description: text("description"),
                private: item["private"].as_bool().unwrap_or(false),
                clone_url: Some(url).filter(|url| !url.is_empty())?,
            })
        })
        .collect()
}

/// Rascunho do que vai para o PR.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NewPr {
    pub branch: String,
    /// Branch de destino, sem o nome do remoto.
    pub base: String,
    pub title: String,
    pub body: String,
    pub draft: bool,
}

/// O que aconteceu com o pedido de criar um PR.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Created {
    Pr(String),
    /// Sem o `gh`: página do GitHub com o PR preenchido, para a pessoa confirmar.
    Page(String),
}

/// Cria o PR de uma branch que já está no GitHub.
pub fn create_pr(dir: &Path, remote: &GitRemoteInfo, pr: &NewPr) -> Result<Created, String> {
    let page = || compare_url(remote, pr).map(Created::Page);
    // `gh auth status` olha todas as contas; perguntar pelo repositório testa a que vale aqui.
    let connected = gh(dir, &["repo", "view", "--json", "name"]).is_ok_and(|o| o.status.success());
    if !connected {
        return page().ok_or_else(|| "github".to_string());
    }
    let fields = [
        format!("--head={}", pr.branch),
        format!("--base={}", pr.base),
        format!("--title={}", pr.title),
        format!("--body={}", pr.body),
    ];
    let mut args = vec!["pr", "create"];
    args.extend(fields.iter().map(String::as_str));
    if pr.draft {
        args.push("--draft");
    }
    let output = gh(dir, &args).map_err(|err| err.to_string())?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let url = stdout
        .lines()
        .rev()
        .map(str::trim)
        .find(|l| l.starts_with("https://"));
    match url {
        Some(url) if output.status.success() => Ok(Created::Pr(url.to_string())),
        _ => Err(String::from_utf8_lossy(&output.stderr).trim().to_string()),
    }
}

/// Endereço do GitHub com o PR preenchido.
fn compare_url(remote: &GitRemoteInfo, pr: &NewPr) -> Option<String> {
    if !remote.is_github() {
        return None;
    }
    Some(format!(
        "https://github.com/{}/{}/compare/{}...{}?expand=1&title={}&body={}",
        encode(&remote.owner),
        encode(&remote.repo),
        encode(&pr.base),
        encode(&pr.branch),
        encode(&pr.title),
        encode(&pr.body)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_open_pr_of_the_branch_wins_and_forks_are_ignored() {
        let pr = |n: u64, state: &str, fork: bool| {
            serde_json::json!({"number": n, "title": "t", "url": format!("https://github.com/o/r/pull/{n}"),
                "state": state, "isDraft": false, "headRefOid": "abc", "isCrossRepository": fork,
                "statusCheckRollup": []})
        };
        let pick = |items: &[Value]| {
            pick_pr(&serde_json::to_string(items).unwrap()).map(|p| (p.number, p.state))
        };
        assert_eq!(pick(&[]), None);
        assert_eq!(pick(&[pr(9, "OPEN", true)]), None);
        assert_eq!(
            pick(&[pr(8, "MERGED", false), pr(3, "OPEN", false)]),
            Some((3, PrState::Open))
        );
        assert_eq!(
            pick(&[pr(4, "CLOSED", false), pr(8, "MERGED", false)]),
            Some((8, PrState::Merged))
        );
        assert_eq!(pick_pr("erro"), None);
        let mut mine = pr(5, "OPEN", true);
        mine["headRefName"] = "cupom".into();
        let list = with_branches(&serde_json::to_string(&[mine, pr(6, "OPEN", false)]).unwrap());
        assert_eq!(list.len(), 1);
        assert_eq!((list[0].0.as_str(), list[0].1.number), ("cupom", 5));
        assert!(with_branches("erro").is_empty());
    }

    #[test]
    fn account_repos_come_with_the_address_of_the_chosen_protocol() {
        let json = r#"[
            {"full_name": "acme/loja", "description": null, "private": true,
             "clone_url": "https://github.com/acme/loja.git", "ssh_url": "git@github.com:acme/loja.git"},
            {"full_name": "acme/site", "description": "O site", "private": false,
             "clone_url": "https://github.com/acme/site.git", "ssh_url": "git@github.com:acme/site.git"},
            {"message": "sem nome"}
        ]"#;
        let repos = parse_repos(json, false);
        assert_eq!(repos.len(), 2);
        assert_eq!(repos[0].clone_url, "https://github.com/acme/loja.git");
        assert!(repos[0].private && repos[0].description.is_empty());
        assert_eq!(repos[1].description, "O site");
        assert_eq!(
            parse_repos(json, true)[1].clone_url,
            "git@github.com:acme/site.git"
        );
        assert!(parse_repos(r#"{"message": "Bad credentials"}"#, false).is_empty());
    }

    #[test]
    fn checks_from_actions_and_from_outside_are_counted_together() {
        let checks = parse_checks(&serde_json::json!([
            {"name": "test", "status": "COMPLETED", "conclusion": "SUCCESS"},
            {"name": "docs", "status": "COMPLETED", "conclusion": "SKIPPED"},
            {"name": "windows", "status": "IN_PROGRESS", "conclusion": ""},
            {"name": "lint", "status": "COMPLETED", "conclusion": "FAILURE"},
            {"context": "deploy", "state": "PENDING"},
            {"context": "cla", "state": "ERROR"},
        ]));
        assert_eq!((checks.passed, checks.running), (2, 2));
        assert_eq!(checks.failed, ["lint", "cla"]);
        assert_eq!(checks.total(), 6);
        assert_eq!(parse_checks(&Value::Null), Checks::default());
    }

    #[test]
    fn without_the_cli_the_page_comes_filled_in() {
        let remote = crate::links::parse_git_remote_url("git@github.com:o/r.git").unwrap();
        let pr = NewPr {
            branch: "orbit/claude-1".into(),
            base: "main".into(),
            title: "Corrige A & B".into(),
            body: "- um\n- dois".into(),
            draft: false,
        };
        assert_eq!(
            compare_url(&remote, &pr).unwrap(),
            "https://github.com/o/r/compare/main...orbit%2Fclaude-1?expand=1&title=Corrige%20A%20%26%20B&body=-%20um%0A-%20dois"
        );
        let other = crate::links::parse_git_remote_url("git@gitlab.com:o/r.git");
        assert_eq!(other.and_then(|r| compare_url(&r, &pr)), None);
    }
}
