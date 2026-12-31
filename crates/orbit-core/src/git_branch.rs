//! Acoes do menu de uma branch que nao dependem de ela ser a atual: puxar de outra branch,
//! avancar ate o upstream, enviar, renomear, escolher o upstream e abrir um pull request no
//! site do remoto.

use std::path::Path;

use crate::azure_boards::encode_segment;
use crate::git::{check_branch_name, run, run_checked, GitError};
use crate::git_files::{read_favorites, set_favorite};
use crate::git_history::{
    in_progress, is_safe_ref, run_may_conflict, stash_apply, stash_save, RepoRefs,
};
use crate::i18n::{tr, trf};

fn check(name: &str) -> Result<(), GitError> {
    if is_safe_ref(name) {
        Ok(())
    } else {
        Err(GitError::Failed(trf(
            "Nome inválido: {name}",
            &[("name", &name)],
        )))
    }
}

/// Remoto e branch de `origin/main`. O remoto mais longo vence, porque o nome dele tambem pode
/// ter barra.
pub fn split_remote<'a>(name: &'a str, remotes: &[String]) -> Option<(&'a str, &'a str)> {
    remotes
        .iter()
        .filter_map(|r| {
            let branch = name.strip_prefix(r.as_str())?.strip_prefix('/')?;
            (!branch.is_empty()).then(|| (&name[..r.len()], branch))
        })
        .max_by_key(|(remote, _)| remote.len())
        .or_else(|| name.split_once('/'))
}

/// Para onde vai uma branch local: sempre uma do mesmo nome, no remoto que ela ja acompanha ou
/// no principal. Quem saiu de `origin/main` e ainda a acompanha nao vai parar na main dos outros.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PushTarget {
    pub remote: String,
    pub branch: String,
    /// A branch ja acompanha esse destino.
    pub tracked: bool,
    /// O destino existe no remoto, segundo a ultima busca.
    pub exists: bool,
}

impl PushTarget {
    pub fn full(&self) -> String {
        format!("{}/{}", self.remote, self.branch)
    }
}

/// Destino da branch local `name`, ou `None` sem remoto.
pub fn push_target(refs: &RepoRefs, name: &str) -> Option<PushTarget> {
    let local = refs.locals.iter().find(|b| b.name == name)?;
    // O upstream tambem pode ser outra branch local; ai vale o remoto principal.
    let upstream = local
        .upstream
        .as_deref()
        .filter(|up| !refs.locals.iter().any(|b| b.name == *up))
        .and_then(|up| split_remote(up, &refs.remote_names));
    let remote = match upstream {
        Some((remote, _)) => remote,
        None => refs.default_remote()?,
    };
    let full = format!("{remote}/{name}");
    Some(PushTarget {
        remote: remote.into(),
        branch: name.into(),
        tracked: !local.gone && upstream == Some((remote, name)),
        exists: refs.remotes.iter().any(|b| b.name == full),
    })
}

/// Puxa `branch` do remoto `remote` para a branch atual, por merge ou rebase.
pub fn pull_from(root: &Path, remote: &str, branch: &str, rebase: bool) -> Result<(), GitError> {
    check(remote)?;
    check(branch)?;
    let mode = if rebase { "--rebase" } else { "--no-rebase" };
    run_may_conflict(root, &["pull", "--no-edit", mode, remote, branch])
}

/// Avanca a branch local ate o upstream dela, sem merge. Uma branch que nao e a atual avanca
/// sem checkout; o git recusa se ela tiver commits proprios ou estiver em uso noutra worktree.
pub fn fast_forward(root: &Path, name: &str, is_head: bool) -> Result<(), GitError> {
    check(name)?;
    let output = run_checked(
        root,
        &[
            "rev-parse",
            "--symbolic-full-name",
            &format!("{name}@{{upstream}}"),
        ],
    )?;
    let upstream = String::from_utf8_lossy(&output.stdout).trim().to_string();
    check(&upstream)?;
    if is_head {
        return run_checked(root, &["merge", "--ff-only", "--quiet", &upstream]).map(|_| ());
    }
    let spec = format!("{upstream}:refs/heads/{name}");
    run_checked(root, &["fetch", "--quiet", "--no-tags", ".", &spec]).map(|_| ())
}

/// Envia uma branch local que nao precisa ser a atual. `force` usa `--force-with-lease`.
pub fn push_branch(
    root: &Path,
    name: &str,
    target: &PushTarget,
    force: bool,
) -> Result<(), GitError> {
    check(name)?;
    check(&target.remote)?;
    check(&target.branch)?;
    let mut args = vec!["push", "--quiet"];
    if force {
        args.push("--force-with-lease");
    }
    if !target.tracked {
        args.push("--set-upstream");
    }
    let spec = format!("refs/heads/{name}:refs/heads/{}", target.branch);
    args.extend([target.remote.as_str(), spec.as_str()]);
    run_checked(root, &args).map(|_| ())
}

/// Renomeia uma branch local; a favorita acompanha o nome novo. A do remoto fica como esta.
pub fn rename_branch(root: &Path, name: &str, new_name: &str) -> Result<String, GitError> {
    check(name)?;
    let new_name = check_branch_name(root, new_name)?;
    run_checked(root, &["branch", "-m", name, &new_name])?;
    let (old_ref, new_ref) = (
        format!("refs/heads/{name}"),
        format!("refs/heads/{new_name}"),
    );
    if read_favorites(root).contains(&old_ref) {
        // A branch ja mudou de nome: a estrela nao desfaz isso se falhar.
        let _ = set_favorite(root, &old_ref, false);
        let _ = set_favorite(root, &new_ref, true);
    }
    Ok(new_name)
}

/// Escolhe a branch que `name` acompanha (`origin/main`), ou nenhuma.
pub fn set_upstream(root: &Path, name: &str, upstream: Option<&str>) -> Result<(), GitError> {
    check(name)?;
    let Some(upstream) = upstream else {
        return run_checked(root, &["branch", "--quiet", "--unset-upstream", name]).map(|_| ());
    };
    check(upstream)?;
    let to = format!("--set-upstream-to={upstream}");
    run_checked(root, &["branch", "--quiet", &to, name]).map(|_| ())
}

/// O git recusou `text` porque passaria por cima de alteracoes locais em arquivos que ele ja
/// acompanha. Arquivos novos ficam de fora: guardar e devolver daria no mesmo conflito.
pub fn blocked_by_local_changes(text: &str) -> bool {
    text.contains("Your local changes to the following files would be overwritten")
        || text.contains("You have unstaged changes")
        || text.contains("our index contains uncommitted changes")
}

fn stash_tip(root: &Path) -> Option<String> {
    let output = run(root, &["rev-parse", "--verify", "--quiet", "refs/stash"]).ok()?;
    let oid = String::from_utf8_lossy(&output.stdout).trim().to_string();
    (output.status.success() && !oid.is_empty()).then_some(oid)
}

/// Guarda as alteracoes locais, roda `action` e devolve as alteracoes. Se `action` parar num
/// conflito, ou se a volta conflitar, elas continuam no stash e a mensagem diz isso.
pub fn with_stash<T>(
    root: &Path,
    message: &str,
    action: impl FnOnce() -> Result<T, GitError>,
) -> Result<T, GitError> {
    let before = stash_tip(root);
    stash_save(root, message)?;
    let after = stash_tip(root);
    // Sem nada para guardar o git nao cria stash, e o do topo e de outra hora.
    if after.is_none() || after == before {
        return action();
    }
    let result = action();
    if let Err(err) = &result {
        if in_progress(root).is_some() {
            return Err(GitError::Failed(trf(
                "{err}. Suas alterações estão no stash: aplique-o quando terminar.",
                &[("err", err)],
            )));
        }
    }
    // Com `--index` o que estava preparado volta preparado; se nao der, volta sem preparar.
    let kept = run(root, &["stash", "pop", "--index", "--quiet", "stash@{0}"])
        .is_ok_and(|o| o.status.success());
    if !kept && stash_tip(root) == after && stash_apply(root, "stash@{0}", true).is_err() {
        return Err(GitError::Failed(
            tr("Feito, mas as alterações guardadas conflitam com o que chegou. Elas continuam no stash; resolva os arquivos em Alterações locais.")
                .into(),
        ));
    }
    result
}

/// Endereco configurado de um remoto, ja com as trocas de `insteadOf`.
pub fn remote_url(root: &Path, remote: &str) -> Result<String, GitError> {
    check(remote)?;
    let output = run_checked(root, &["remote", "get-url", remote])?;
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = (bytes[i] == b'%')
            .then(|| text.get(i + 1..i + 3))
            .flatten()
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match hex {
            Some(b) => {
                out.push(b);
                i += 3;
            }
            None => {
                out.push(bytes[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Esquema, servidor (com a porta, em http) e pedacos do caminho de um remoto, sem usuario nem
/// senha.
fn split_url(raw: &str) -> Option<(&'static str, String, Vec<String>)> {
    let raw = raw.trim();
    let (scheme, web, rest) = if let Some(rest) = raw.strip_prefix("https://") {
        ("https", true, rest)
    } else if let Some(rest) = raw.strip_prefix("http://") {
        ("http", true, rest)
    } else if let Some(rest) = raw.strip_prefix("ssh://") {
        ("https", false, rest)
    } else {
        // `git@servidor:dono/repo.git`; um caminho do Windows (`C:\repo`) nao tem usuario.
        let (left, path) = raw.split_once(':')?;
        if left.contains('/') || left.len() < 2 || path.starts_with("//") {
            return None;
        }
        let host = left.rsplit_once('@').map_or(left, |(_, h)| h);
        return finish_url("https", host, path);
    };
    let (authority, path) = rest.split_once('/')?;
    let host = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    let host = if web {
        host
    } else {
        host.split_once(':').map_or(host, |(h, _)| h)
    };
    finish_url(scheme, host, path)
}

fn finish_url(
    scheme: &'static str,
    host: &str,
    path: &str,
) -> Option<(&'static str, String, Vec<String>)> {
    let valid = !host.is_empty()
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':'));
    let path = path.trim_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    let parts: Vec<String> = path
        .split('/')
        .filter(|s| !s.is_empty())
        .map(percent_decode)
        .collect();
    (valid && parts.len() >= 2).then(|| (scheme, host.to_ascii_lowercase(), parts))
}

/// Pagina de novo pull request com `branch` ja escolhida, no servico do remoto: GitHub, Azure
/// DevOps, GitLab ou Bitbucket. `None` quando o endereco nao e de nenhum deles.
pub fn new_pull_request_url(remote: &str, branch: &str) -> Option<String> {
    let (scheme, host, parts) = split_url(remote)?;
    let branch = encode_segment(branch);
    let join = |parts: &[String]| {
        parts
            .iter()
            .map(|p| encode_segment(p))
            .collect::<Vec<_>>()
            .join("/")
    };
    // Azure DevOps por SSH: `v3/organizacao/projeto/repositorio`.
    if let ("ssh.dev.azure.com" | "vs-ssh.visualstudio.com", [_, org, project, repo]) =
        (host.as_str(), parts.as_slice())
    {
        let (org, project, repo) = (
            encode_segment(org),
            encode_segment(project),
            encode_segment(repo),
        );
        let site = if host == "ssh.dev.azure.com" {
            format!("https://dev.azure.com/{org}")
        } else {
            format!("https://{org}.visualstudio.com")
        };
        return Some(format!(
            "{site}/{project}/_git/{repo}/pullrequestcreate?sourceRef={branch}"
        ));
    }
    let path = join(&parts);
    // Todo endereco http do Azure DevOps, na nuvem ou no servidor da empresa, tem `_git`.
    if parts.iter().rev().nth(1).is_some_and(|p| p == "_git") {
        return Some(format!(
            "{scheme}://{host}/{path}/pullrequestcreate?sourceRef={branch}"
        ));
    }
    // `github.com-trabalho` e um apelido comum no ~/.ssh/config para uma segunda conta.
    if host == "github.com" || host.starts_with("github.com-") {
        return Some(format!(
            "https://github.com/{path}/compare/{branch}?expand=1"
        ));
    }
    if host.starts_with("github.") || host.ends_with(".ghe.com") {
        return Some(format!(
            "{scheme}://{host}/{path}/compare/{branch}?expand=1"
        ));
    }
    if host.contains("gitlab") {
        return Some(format!(
            "{scheme}://{host}/{path}/-/merge_requests/new?merge_request%5Bsource_branch%5D={branch}"
        ));
    }
    if host == "bitbucket.org" {
        return Some(format!(
            "https://bitbucket.org/{path}/pull-requests/new?source={branch}"
        ));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::{git_command, read_status, switch_branch};
    use crate::git_history::{merge, read_refs, read_stashes, InProgress};
    use std::path::PathBuf;

    /// Repositorio de verdade com um remoto (outra pasta) e a identidade configurada.
    struct Lab {
        dir: PathBuf,
    }

    impl Lab {
        fn new(name: &str) -> Option<Self> {
            let dir =
                std::env::temp_dir().join(format!("orbit-branch-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(dir.join("remoto.git")).ok()?;
            std::fs::create_dir_all(dir.join("repo")).ok()?;
            let lab = Self { dir };
            let bare = git_command(&lab.dir.join("remoto.git"))
                .args(["init", "-q", "--bare"])
                .output()
                .ok()?;
            if !bare.status.success() {
                return None;
            }
            lab.git(&["init", "-q"]);
            lab.git(&["symbolic-ref", "HEAD", "refs/heads/main"]);
            for (key, value) in [
                ("user.name", "t"),
                ("user.email", "t@example.com"),
                ("commit.gpgsign", "false"),
                ("core.autocrlf", "false"),
            ] {
                lab.git(&["config", key, value]);
            }
            lab.commit("a.txt", "um\n", "um");
            lab.git(&["remote", "add", "origin", "../remoto.git"]);
            lab.git(&["push", "-q", "-u", "origin", "main"]);
            Some(lab)
        }

        fn root(&self) -> PathBuf {
            self.dir.join("repo")
        }

        fn git(&self, args: &[&str]) -> String {
            let output = git_command(&self.root()).args(args).output().unwrap();
            assert!(
                output.status.success(),
                "git {args:?}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            String::from_utf8_lossy(&output.stdout).trim().to_string()
        }

        fn write(&self, file: &str, text: &str) {
            std::fs::write(self.root().join(file), text).unwrap();
        }

        fn read(&self, file: &str) -> String {
            std::fs::read_to_string(self.root().join(file)).unwrap()
        }

        fn commit(&self, file: &str, text: &str, message: &str) {
            self.write(file, text);
            self.git(&["add", file]);
            self.git(&["commit", "-q", "-m", message]);
        }
    }

    impl Drop for Lab {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    #[test]
    fn the_longest_remote_name_wins() {
        let remotes = ["origin".to_string(), "time/a".to_string()];
        assert_eq!(
            split_remote("origin/feat/x", &remotes),
            Some(("origin", "feat/x"))
        );
        assert_eq!(split_remote("time/a/x", &remotes), Some(("time/a", "x")));
        assert_eq!(split_remote("outro/x", &remotes), Some(("outro", "x")));
        assert_eq!(split_remote("solta", &remotes), None);
    }

    #[test]
    fn a_new_pull_request_opens_on_the_site_of_the_remote() {
        let url = |remote: &str| new_pull_request_url(remote, "feat/novo menu");
        let github = "https://github.com/acme/loja/compare/feat%2Fnovo%20menu?expand=1";
        for remote in [
            "https://github.com/acme/loja.git",
            "https://user:senha@github.com/acme/loja",
            "git@github.com:acme/loja.git",
            "git@github.com-trabalho:acme/loja.git",
            "ssh://git@github.com:22/acme/loja.git",
        ] {
            assert_eq!(url(remote).as_deref(), Some(github), "{remote}");
        }
        let azure = "https://dev.azure.com/acme/Meu%20Projeto/_git/loja/pullrequestcreate?sourceRef=feat%2Fnovo%20menu";
        for remote in [
            "https://acme@dev.azure.com/acme/Meu%20Projeto/_git/loja",
            "https://dev.azure.com/acme/Meu%20Projeto/_git/loja/",
            "git@ssh.dev.azure.com:v3/acme/Meu%20Projeto/loja",
        ] {
            assert_eq!(url(remote).as_deref(), Some(azure), "{remote}");
        }
        for (remote, start) in [
            (
                "https://dev.azure.com/acme/_git/loja",
                "https://dev.azure.com/acme/_git/loja/pullrequestcreate?",
            ),
            (
                "https://acme.visualstudio.com/DefaultCollection/Portal/_git/loja",
                "https://acme.visualstudio.com/DefaultCollection/Portal/_git/loja/pullrequestcreate?",
            ),
            (
                "acme@vs-ssh.visualstudio.com:v3/acme/Portal/loja",
                "https://acme.visualstudio.com/Portal/_git/loja/pullrequestcreate?",
            ),
            (
                "http://tfs.example.com:8080/tfs/Time/Portal/_git/loja",
                "http://tfs.example.com:8080/tfs/Time/Portal/_git/loja/pullrequestcreate?",
            ),
            (
                "git@gitlab.example.com:grupo/sub/loja.git",
                "https://gitlab.example.com/grupo/sub/loja/-/merge_requests/new?",
            ),
            (
                "https://bitbucket.org/acme/loja.git",
                "https://bitbucket.org/acme/loja/pull-requests/new?source=",
            ),
            (
                "https://github.example.com/acme/loja.git",
                "https://github.example.com/acme/loja/compare/",
            ),
        ] {
            let got = url(remote).unwrap_or_default();
            assert!(got.starts_with(start), "{remote}: {got}");
        }
        for remote in [
            "",
            "../remoto.git",
            "/srv/git/loja.git",
            "C:\\repos\\loja",
            "C:/repos/loja",
            "https://example.com/acme/loja.git",
            "https://gitlab.com/só-um",
            "https://github.com evil/acme/loja",
        ] {
            assert_eq!(url(remote), None, "{remote}");
        }
    }

    #[test]
    fn pushes_and_fast_forwards_a_branch_without_checkout() {
        let Some(lab) = Lab::new("ff") else { return };
        let root = lab.root();
        lab.git(&["branch", "feat/x"]);
        let target = push_target(&read_refs(&root).unwrap(), "feat/x").unwrap();
        assert_eq!(target.full(), "origin/feat/x");
        assert!(!target.tracked && !target.exists);
        push_branch(&root, "feat/x", &target, false).unwrap();
        let refs = read_refs(&root).unwrap();
        let target = push_target(&refs, "feat/x").unwrap();
        assert!(target.tracked && target.exists);
        // Acompanhar a main do remoto nao faz a branch ser enviada para la.
        set_upstream(&root, "feat/x", Some("origin/main")).unwrap();
        let target = push_target(&read_refs(&root).unwrap(), "feat/x").unwrap();
        assert_eq!(target.full(), "origin/feat/x");
        assert!(!target.tracked && target.exists);
        set_upstream(&root, "feat/x", Some("origin/feat/x")).unwrap();

        // O remoto anda, a local fica para tras e avanca com a main na tela.
        lab.commit("b.txt", "b\n", "dois");
        lab.git(&["push", "-q", "origin", "main:feat/x"]);
        lab.git(&["fetch", "-q"]);
        fast_forward(&root, "feat/x", false).unwrap();
        assert_eq!(
            lab.git(&["rev-parse", "feat/x"]),
            lab.git(&["rev-parse", "main"])
        );
        assert_eq!(
            read_refs(&root).unwrap().head_branch.as_deref(),
            Some("main")
        );

        // Com commits dos dois lados nao ha como so avancar.
        lab.git(&["branch", "-f", "feat/x", "main~1"]);
        lab.git(&["switch", "-q", "feat/x"]);
        lab.commit("c.txt", "c\n", "tres");
        assert!(fast_forward(&root, "feat/x", true).is_err());
        lab.git(&["switch", "-q", "main"]);
        assert!(fast_forward(&root, "feat/x", false).is_err());
        lab.git(&["switch", "-q", "feat/x"]);
        lab.git(&["reset", "-q", "--hard", "HEAD~1"]);
        fast_forward(&root, "feat/x", true).unwrap();
        assert!(root.join("b.txt").exists());
    }

    #[test]
    fn pulls_another_branch_into_the_current_one() {
        let Some(lab) = Lab::new("pull") else { return };
        let root = lab.root();
        lab.git(&["switch", "-q", "-c", "dev"]);
        lab.commit("dev.txt", "d\n", "dev");
        lab.git(&["switch", "-q", "main"]);
        lab.commit("b.txt", "b\n", "dois");
        lab.git(&["push", "-q"]);
        lab.git(&["reset", "-q", "--hard", "HEAD~1"]);
        lab.git(&["switch", "-q", "dev"]);
        pull_from(&root, "origin", "main", true).unwrap();
        assert!(root.join("b.txt").exists() && root.join("dev.txt").exists());
        assert_eq!(lab.git(&["log", "--merges", "--format=%s"]), "");
        assert!(pull_from(&root, "origin", "--upload-pack=x", true).is_err());
    }

    #[test]
    fn renames_with_the_favorite_and_changes_the_upstream() {
        let Some(lab) = Lab::new("rename") else {
            return;
        };
        let root = lab.root();
        lab.git(&["branch", "velha"]);
        set_favorite(&root, "refs/heads/velha", true).unwrap();
        assert!(rename_branch(&root, "velha", "com espaço").is_err());
        assert!(rename_branch(&root, "velha", "main").is_err());
        assert_eq!(
            rename_branch(&root, "velha", " feat/nova ").unwrap(),
            "feat/nova"
        );
        assert_eq!(read_favorites(&root), ["refs/heads/feat/nova"]);

        let upstream = || {
            let refs = read_refs(&root).unwrap();
            let b = refs.locals.into_iter().find(|b| b.name == "feat/nova");
            b.unwrap().upstream
        };
        set_upstream(&root, "feat/nova", Some("origin/main")).unwrap();
        assert_eq!(upstream().as_deref(), Some("origin/main"));
        set_upstream(&root, "feat/nova", None).unwrap();
        assert_eq!(upstream(), None);
        assert!(set_upstream(&root, "feat/nova", Some("origin/nada")).is_err());
    }

    #[test]
    fn local_changes_go_and_come_back_around_a_checkout() {
        let Some(lab) = Lab::new("stash") else { return };
        let root = lab.root();
        lab.git(&["switch", "-q", "-c", "outra"]);
        lab.commit("a.txt", "um\ndois\n", "muda a");
        lab.git(&["switch", "-q", "main"]);
        lab.write("a.txt", "zero\num\n");
        lab.write("novo.txt", "n\n");
        let refused = switch_branch(&root, "outra").unwrap_err().to_string();
        assert!(blocked_by_local_changes(&refused), "{refused}");
        with_stash(&root, "orbit", || switch_branch(&root, "outra")).unwrap();
        assert_eq!(lab.git(&["branch", "--show-current"]), "outra");
        assert_eq!(lab.read("a.txt"), "zero\num\ndois\n");
        assert!(root.join("novo.txt").exists());
        assert!(read_stashes(&root).unwrap().is_empty());

        // Erro no meio: tudo volta como estava.
        let err = with_stash(&root, "orbit", || switch_branch(&root, "nao-existe"));
        assert!(err.is_err());
        assert_eq!(lab.read("a.txt"), "zero\num\ndois\n");
        assert!(read_stashes(&root).unwrap().is_empty());
    }

    #[test]
    fn an_older_stash_stays_when_there_is_nothing_to_keep() {
        let Some(lab) = Lab::new("stash-velho") else {
            return;
        };
        let root = lab.root();
        lab.write("a.txt", "guardado\n");
        stash_save(&root, "antigo").unwrap();
        with_stash(&root, "orbit", || Ok(())).unwrap();
        assert_eq!(lab.read("a.txt"), "um\n");
        assert_eq!(read_stashes(&root).unwrap().len(), 1);
    }

    #[test]
    fn a_conflict_keeps_the_changes_in_the_stash() {
        let Some(lab) = Lab::new("stash-conflito") else {
            return;
        };
        let root = lab.root();
        lab.git(&["switch", "-q", "-c", "outra"]);
        lab.commit("a.txt", "da outra\n", "outra");
        lab.git(&["switch", "-q", "main"]);
        lab.commit("a.txt", "da main\n", "main");
        lab.commit("b.txt", "b\n", "b");
        lab.write("b.txt", "b local\n");
        // O merge para no conflito: as alteracoes nao voltam por cima dele.
        let err = with_stash(&root, "orbit", || merge(&root, "outra")).unwrap_err();
        assert!(err.to_string().contains("stash"), "{err}");
        assert_eq!(in_progress(&root), Some(InProgress::Merge));
        assert_eq!(read_stashes(&root).unwrap().len(), 1);
        lab.git(&["merge", "--abort"]);
        lab.git(&["stash", "pop", "-q"]);

        // A acao termina, mas a volta conflita: nada se perde.
        lab.git(&["checkout", "-q", "b.txt"]);
        lab.write("a.txt", "local\n");
        let err = with_stash(&root, "orbit", || switch_branch(&root, "outra")).unwrap_err();
        assert!(err.to_string().contains("stash"), "{err}");
        assert_eq!(read_stashes(&root).unwrap().len(), 1);
        let status = read_status(&root).unwrap();
        assert!(status.find("a.txt").is_some_and(|e| e.is_conflicted()));
    }
}
