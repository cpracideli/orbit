use super::*;
use std::io::Write;
use std::net::TcpListener;

fn source(raw: &str) -> CloneSource {
    CloneSource::parse(raw).unwrap_or_else(|e| panic!("{raw}: {e:?}"))
}

fn url(raw: &str) -> String {
    source(raw).url
}

// ---- Address ----

#[test]
fn github_addresses_all_lead_to_the_same_repository() {
    for raw in [
        "https://github.com/acme/loja",
        "https://github.com/acme/loja.git",
        "https://www.github.com/acme/loja/tree/main/src?tab=readme#uso",
        "http://github.com/acme/loja/",
        "github.com/acme/loja/pulls",
        "acme/loja",
        "  \"https://github.com/acme/loja\"  ",
        "git clone https://github.com/acme/loja.git",
        "git clone --depth 1 -b main https://github.com/acme/loja.git pasta",
    ] {
        let s = source(raw);
        assert_eq!(s.url, "https://github.com/acme/loja.git", "{raw}");
        assert_eq!(s.host, Host::GitHub, "{raw}");
        assert_eq!(s.name, "loja", "{raw}");
        assert_eq!(s.key(), "github.com/acme/loja", "{raw}");
    }
    let ssh = source("git@github.com:Acme/Loja.git");
    assert_eq!(ssh.url, "git@github.com:Acme/Loja.git");
    assert_eq!(ssh.key(), "github.com/acme/loja");
    assert!(ssh.uses_ssh());
    assert_eq!(
        url("ssh://git@github.com/acme/loja.git"),
        "ssh://git@github.com/acme/loja.git"
    );
}

#[test]
fn azure_addresses_in_every_shape() {
    let org = Host::AzureDevOps { org: "acme".into() };
    for (raw, expected) in [
        (
            "https://dev.azure.com/acme/Meu%20Projeto/_git/loja",
            "https://dev.azure.com/acme/Meu%20Projeto/_git/loja",
        ),
        (
            // The address of the Clone button brings the organization as the user.
            "https://acme@dev.azure.com/acme/Meu%20Projeto/_git/loja",
            "https://dev.azure.com/acme/Meu%20Projeto/_git/loja",
        ),
        (
            "https://dev.azure.com/acme/Meu%20Projeto/_git/loja?path=/src/a.cs&version=GBmain",
            "https://dev.azure.com/acme/Meu%20Projeto/_git/loja",
        ),
        (
            "https://dev.azure.com/acme/Meu%20Projeto/_git/loja/pullrequest/42",
            "https://dev.azure.com/acme/Meu%20Projeto/_git/loja",
        ),
        (
            "https://acme.visualstudio.com/DefaultCollection/Meu%20Projeto/_git/loja",
            "https://acme.visualstudio.com/DefaultCollection/Meu%20Projeto/_git/loja",
        ),
        (
            "git@ssh.dev.azure.com:v3/acme/Meu%20Projeto/loja",
            "git@ssh.dev.azure.com:v3/acme/Meu%20Projeto/loja",
        ),
    ] {
        let s = source(raw);
        assert_eq!(s.url, expected, "{raw}");
        assert_eq!(s.host, org, "{raw}");
        assert_eq!(s.name, "loja", "{raw}");
        assert_eq!(s.key(), "dev.azure.com/acme/meu projeto/loja", "{raw}");
    }
    // The repository with the name of the project loses the project in the address.
    let short = source("https://dev.azure.com/acme/_git/loja");
    assert_eq!(short.key(), "dev.azure.com/acme/loja/loja");
    // A page of the project is not a repository.
    for raw in [
        "https://dev.azure.com/acme/loja/_boards/board",
        "https://dev.azure.com/acme",
        "git@ssh.dev.azure.com:acme/loja",
    ] {
        assert_eq!(CloneSource::parse(raw), Err(SourceError::Unknown), "{raw}");
    }
    // What Orbit reads from `origin` finds the same repository again.
    let remote =
        crate::links::parse_git_remote_url("git@ssh.dev.azure.com:v3/acme/Meu%20Projeto/loja")
            .unwrap();
    assert_eq!(
        source(&remote.web_url).key(),
        "dev.azure.com/acme/meu projeto/loja"
    );
}

#[test]
fn other_servers_keep_their_address() {
    for (raw, expected, label) in [
        (
            "https://gitlab.com/grupo/time/loja/-/tree/main",
            "https://gitlab.com/grupo/time/loja",
            "gitlab.com/grupo/time/loja",
        ),
        (
            "https://bitbucket.org/acme/loja/src/main/",
            "https://bitbucket.org/acme/loja",
            "bitbucket.org/acme/loja",
        ),
        (
            "https://caio@git.acme.com:8443/loja.git",
            "https://caio@git.acme.com:8443/loja.git",
            "git.acme.com:8443/loja",
        ),
        (
            "ssh://git@git.acme.com:2222/time/loja.git",
            "ssh://git@git.acme.com:2222/time/loja.git",
            "git.acme.com/time/loja",
        ),
        (
            "servidor:repos/loja.git",
            "servidor:repos/loja.git",
            "servidor/repos/loja",
        ),
    ] {
        let s = source(raw);
        assert_eq!(
            (s.url.as_str(), s.label.as_str()),
            (expected, label),
            "{raw}"
        );
        assert_eq!(s.name, "loja", "{raw}");
    }
}

#[test]
fn a_password_in_the_address_leaves_it_and_becomes_the_login() {
    let s = source("https://caio:s%40nha-secreta@git.acme.com/time/loja.git");
    assert_eq!(s.url, "https://git.acme.com/time/loja.git");
    let logins = s.logins(true, None);
    assert_eq!(
        logins,
        [
            Login::Password {
                user: "caio".into(),
                password: Secret::new("s@nha-secreta"),
            },
            Login::System,
        ]
    );
    let shown = format!("{s:?} {logins:?}");
    assert!(!shown.contains("nha-secreta"), "{shown}");

    for raw in [
        "https://ghp_abcdef123456@github.com/acme/loja",
        "https://x-access-token:ghp_abcdef123456@github.com/acme/loja.git",
        "https://pat:abcdef123456@dev.azure.com/acme/loja/_git/loja",
    ] {
        let s = source(raw);
        assert!(!s.url.contains("abcdef") && !s.url.contains('@'), "{raw}");
        assert!(matches!(s.logins(false, None)[0], Login::Password { .. }));
    }
    let ssh = source("ssh://git:segredo123@git.acme.com/loja.git");
    assert_eq!(ssh.url, "ssh://git@git.acme.com/loja.git");
}

#[test]
fn what_is_not_an_address_is_refused() {
    for raw in ["", "   ", "\"\""] {
        assert_eq!(CloneSource::parse(raw), Err(SourceError::Empty), "{raw:?}");
    }
    for raw in ["ext::sh -c touch% /tmp/x", "ext::sh", "fd::17"] {
        let error = CloneSource::parse(raw).unwrap_err();
        assert!(
            matches!(error, SourceError::Refused | SourceError::Unknown),
            "{raw}"
        );
    }
    for raw in [
        "loja",
        "minha loja",
        "--upload-pack=touch /tmp/x",
        "-oProxyCommand=x:loja",
        "git@-oProxyCommand=x:loja",
        "ssh://-oProxyCommand=x/loja",
        "https://github.com/acme",
        "https://git.acme.com/",
        "https://git.acme.com/../x",
        "C:\\projetos\\loja",
        "./acme/loja",
        "../loja",
        "ftp://acme.com/loja.git",
        "git clone",
    ] {
        assert_eq!(CloneSource::parse(raw), Err(SourceError::Unknown), "{raw}");
    }
}

#[test]
fn each_host_gets_the_logins_that_make_sense() {
    let github = source("acme/loja");
    assert_eq!(
        github.logins(true, Some("t".into())),
        [Login::GitHubCli, Login::System]
    );
    assert_eq!(github.logins(false, None), [Login::System]);
    let azure = source("https://dev.azure.com/acme/p/_git/loja");
    assert!(matches!(
        &azure.logins(true, Some(" token \n".into()))[..],
        [Login::Password { password, .. }, Login::System] if password.0 == "token"
    ));
    assert_eq!(azure.logins(true, Some("  ".into())), [Login::System]);
    // SSH uses the key, never the token.
    let ssh = source("git@ssh.dev.azure.com:v3/acme/p/loja");
    assert_eq!(ssh.logins(true, Some("t".into())), [Login::System]);
    // Nor does a token go to a server without encryption.
    let plain = source("http://dev.azure.com/acme/p/_git/loja");
    assert_eq!(plain.logins(true, Some("t".into())), [Login::System]);
}

// ---- Folder ----

#[test]
fn folder_names_work_in_the_three_systems() {
    for (repo, name) in [
        ("loja", "loja"),
        ("Loja do João", "Loja do João"),
        ("a:b?c", "a-b-c"),
        ("loja.", "loja"),
        ("..", "repo"),
        ("con", "repo-con"),
        ("COM1.net", "repo-COM1.net"),
        ("console", "console"),
    ] {
        assert_eq!(folder_name(repo), name, "{repo}");
        assert_eq!(folder_name_problem(name), None, "{name}");
    }
    for bad in ["", "  ", "a/b", "a\\b", ".", "..", "a?b", "nul", "loja."] {
        assert!(folder_name_problem(bad).is_some(), "{bad:?}");
    }
    assert_eq!(
        source("https://dev.azure.com/acme/p/_git/Meu%20Repo").name,
        "Meu Repo"
    );
}

// ---- Progress and causes ----

#[test]
fn reads_the_progress_of_git() {
    let p = Progress::parse(
        "Receiving objects:  45% (1234/2742), 12.40 MiB | 3.10 MiB/s\u{0}".trim_end_matches('\0'),
    )
    .unwrap();
    assert_eq!((p.stage, p.percent), (Stage::Receiving, 45));
    assert_eq!(p.detail, "12.40 MiB | 3.10 MiB/s");
    let done =
        Progress::parse("Receiving objects: 100% (9/9), 2.00 KiB | 2.00 MiB/s, done.").unwrap();
    assert_eq!(done.detail, "2.00 KiB | 2.00 MiB/s");
    let remote = Progress::parse("remote: Compressing objects:  50% (1/2)").unwrap();
    assert_eq!((remote.stage, remote.percent), (Stage::Preparing, 50));
    assert_eq!(Progress::parse("Cloning into 'loja'..."), None);
    assert_eq!(Progress::parse("fatal: repository 'x' not found"), None);

    // The bar only goes forward along the stages.
    let steps = [
        (Stage::Connecting, 0),
        (Stage::Preparing, 100),
        (Stage::Receiving, 0),
        (Stage::Receiving, 100),
        (Stage::Resolving, 50),
        (Stage::Files, 100),
    ]
    .map(|(stage, percent)| {
        Progress {
            stage,
            percent,
            detail: String::new(),
        }
        .fraction()
    });
    assert!(steps.windows(2).all(|w| w[0] <= w[1]), "{steps:?}");
    assert_eq!(steps[5], 1.0);
}

#[test]
fn finds_the_cause_in_what_git_says() {
    for (said, kind) in [
        ("fatal: could not read Username for 'https://github.com': terminal prompts disabled", Failure::Login),
        ("fatal: Authentication failed for 'https://dev.azure.com/acme/p/_git/loja/'", Failure::Login),
        ("git@github.com: Permission denied (publickey).\nfatal: Could not read from remote repository.", Failure::Login),
        ("fatal: unable to access 'https://x/': The requested URL returned error: 403", Failure::Login),
        ("ERROR: Repository not found.\nfatal: Could not read from remote repository.", Failure::NotFound),
        ("remote: Repository not found.\nfatal: repository 'https://github.com/a/b.git/' not found", Failure::NotFound),
        ("remote: TF401019: The Git repository with name or identifier loja does not exist or you do not have permissions for the operation you are attempting.", Failure::NotFound),
        ("No ED25519 host key is known for git.acme.com and you have requested strict checking.\nHost key verification failed.\nfatal: Could not read from remote repository.", Failure::UnknownServer),
        ("fatal: unable to access 'https://github.com/a/b.git/': Could not resolve host: github.com", Failure::Network),
        ("error: RPC failed; curl 56 Recv failure: Connection reset by peer\nfatal: early EOF", Failure::Network),
        ("fatal: unable to access 'https://x/': Operation too slow. Less than 1 bytes/sec transferred the last 60 seconds", Failure::Network),
        ("fatal: write error: No space left on device\nfatal: early EOF", Failure::DiskFull),
        ("fatal: something nobody expected", Failure::Other),
    ] {
        let lines: Vec<String> = said.lines().map(str::to_string).collect();
        assert_eq!(classify(&lines), kind, "{said}");
    }
}

#[test]
fn messages_never_carry_a_password() {
    assert_eq!(
        redact(
            "fatal: unable to access 'https://caio:segredo@git.acme.com/loja.git/': segredo2",
            &["segredo2"]
        ),
        "fatal: unable to access 'https://git.acme.com/loja.git/': ***"
    );
    assert_eq!(
        redact("see https://a/b@c and x://y", &[]),
        "see https://a/b@c and x://y"
    );
    // Every cause has a text, whatever the host.
    let hosts = [
        source("acme/loja"),
        source("https://dev.azure.com/acme/p/_git/loja"),
        source("https://git.acme.com/loja"),
        source("git@git.acme.com:loja"),
    ];
    for source in &hosts {
        for kind in [Failure::Login, Failure::NotFound, Failure::Other] {
            assert!(!CloneError::new(kind, "").message(source).is_empty());
        }
    }
}

// ---- Real clones ----

struct Lab(PathBuf);

impl Drop for Lab {
    fn drop(&mut self) {
        remove(&self.0);
    }
}

impl Lab {
    /// `None` when there is no git in the environment.
    fn new() -> Option<Self> {
        let dir = std::env::temp_dir().join(format!("orbit clone {}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("origem/src")).unwrap();
        let lab = Self(dunce::canonicalize(dir).unwrap());
        std::fs::write(lab.0.join("origem/README.md"), "# Loja\n").unwrap();
        std::fs::write(lab.0.join("origem/src/ação.txt"), "x\n").unwrap();
        for args in [
            &["init", "-q", "-b", "main"][..],
            &["add", "."],
            &["commit", "-qm", "Primeiro"],
        ] {
            let mut cmd = git_command_with_magic(&lab.0.join("origem"));
            let output = cmd
                .args(["-c", "user.name=t", "-c", "user.email=t@x"])
                .args(args)
                .output()
                .ok()?;
            assert!(output.status.success(), "{output:?}");
        }
        Some(lab)
    }

    fn address(&self) -> String {
        let path = self.0.join("origem").display().to_string();
        let path = path.replace('\\', "/").replace(' ', "%20");
        format!("file:///{}", path.trim_start_matches('/'))
    }

    fn request(&self, dest: &str) -> CloneRequest {
        CloneRequest {
            source: source(&self.address()),
            dest: self.0.join(dest),
            logins: vec![Login::System],
        }
    }
}

fn run(request: &CloneRequest) -> (Result<(), CloneError>, Vec<Progress>) {
    let mut seen = Vec::new();
    let result = clone_repository(request, &AtomicBool::new(false), &mut |p| seen.push(p));
    (result, seen)
}

#[test]
fn clones_into_a_folder_whose_parents_do_not_exist_yet() {
    let Some(lab) = Lab::new() else { return };
    let request = lab.request("novos/projetos/loja nova");
    let (result, progress) = run(&request);
    assert_eq!(result, Ok(()));
    assert!(request.dest.join(".git").is_dir());
    assert!(request.dest.join("src/ação.txt").is_file());
    assert!(
        progress.iter().any(|p| p.stage == Stage::Receiving),
        "{progress:?}"
    );
    assert_eq!(look_at(&request.dest, &source("acme/loja")), Place::Taken);
    assert_eq!(
        look_at(&lab.0.join("nada"), &source("acme/loja")),
        Place::Free
    );
}

#[test]
fn an_empty_folder_is_used_and_a_full_one_is_left_alone() {
    let Some(lab) = Lab::new() else { return };
    let empty = lab.0.join("vazia");
    std::fs::create_dir(&empty).unwrap();
    assert_eq!(run(&lab.request("vazia")).0, Ok(()));

    let full = lab.0.join("cheia");
    std::fs::create_dir(&full).unwrap();
    std::fs::write(full.join("importante.txt"), "meu").unwrap();
    let error = run(&lab.request("cheia")).0.unwrap_err();
    assert_eq!(error.kind, Failure::PlaceTaken);
    std::fs::write(lab.0.join("arquivo"), "meu").unwrap();
    let error = run(&lab.request("arquivo")).0.unwrap_err();
    assert_eq!(error.kind, Failure::PlaceTaken);
    assert_eq!(
        std::fs::read_to_string(full.join("importante.txt")).unwrap(),
        "meu"
    );
    assert!(lab.0.join("arquivo").is_file());
}

#[test]
fn a_failure_deletes_only_what_the_clone_created() {
    let Some(lab) = Lab::new() else { return };
    let missing = |dest: &str| CloneRequest {
        source: source(&format!("{}-nao-existe", lab.address())),
        ..lab.request(dest)
    };
    let error = run(&missing("novos/projetos/loja")).0.unwrap_err();
    assert_eq!(error.kind, Failure::NotFound, "{error:?}");
    assert!(!error.left_behind);
    assert!(!lab.0.join("novos").exists());

    std::fs::create_dir(lab.0.join("minha")).unwrap();
    std::fs::write(lab.0.join("minha/nota.txt"), "x").unwrap();
    assert!(run(&missing("minha/loja")).0.is_err());
    assert!(lab.0.join("minha/nota.txt").is_file());
    assert!(!lab.0.join("minha/loja").exists());

    std::fs::create_dir(lab.0.join("vazia")).unwrap();
    assert!(run(&missing("vazia")).0.is_err());
    assert!(lab.0.join("vazia").is_dir());
}

#[test]
fn finds_the_same_repository_already_cloned() {
    let Some(lab) = Lab::new() else { return };
    let dest = lab.0.join("loja");
    assert_eq!(run(&lab.request("loja")).0, Ok(()));
    let origin = |url: &str| {
        let output = git_command_with_magic(&dest)
            .args(["remote", "set-url", "origin", url])
            .output()
            .unwrap();
        assert!(output.status.success());
    };
    origin("git@github.com:acme/loja.git");
    assert_eq!(look_at(&dest, &source("acme/loja")), Place::SameRepo);
    assert_eq!(look_at(&dest, &source("acme/outra")), Place::Taken);
}

/// A server that accepts the connection and never answers, as a network that went away.
fn silent_server() -> (u16, TcpListener) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    (listener.local_addr().unwrap().port(), listener)
}

#[test]
fn cancelling_stops_git_and_cleans_up() {
    let Some(lab) = Lab::new() else { return };
    let (port, _listener) = silent_server();
    let request = CloneRequest {
        source: source(&format!("http://127.0.0.1:{port}/loja.git")),
        ..lab.request("novos/loja")
    };
    let cancel = std::sync::Arc::new(AtomicBool::new(false));
    let later = cancel.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(700));
        later.store(true, Ordering::SeqCst);
    });
    let started = Instant::now();
    let error = clone_repository(&request, &cancel, &mut |_| {}).unwrap_err();
    assert_eq!(error.kind, Failure::Cancelled);
    assert!(started.elapsed() < Duration::from_secs(20));
    assert!(!error.left_behind);
    assert!(!lab.0.join("novos").exists());
}

#[test]
fn a_server_that_is_not_there_is_a_network_failure() {
    let Some(lab) = Lab::new() else { return };
    let (port, listener) = silent_server();
    drop(listener);
    let request = CloneRequest {
        source: source(&format!("http://127.0.0.1:{port}/loja.git")),
        ..lab.request("loja")
    };
    let error = run(&request).0.unwrap_err();
    assert_eq!(error.kind, Failure::Network, "{error:?}");
    assert!(!request.dest.exists());
}

/// Answers every request with 401 and keeps the `Authorization` headers it receives.
fn locked_server() -> (u16, mpsc::Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
            let mut seen = Vec::new();
            let mut buffer = [0u8; 2048];
            while !seen.windows(4).any(|w| w == b"\r\n\r\n") {
                match stream.read(&mut buffer) {
                    Ok(n) if n > 0 => seen.extend_from_slice(&buffer[..n]),
                    _ => break,
                }
            }
            for line in String::from_utf8_lossy(&seen).lines() {
                if line.to_lowercase().starts_with("authorization:") {
                    let _ = tx.send(line.to_string());
                }
            }
            let _ = stream.write_all(
                b"HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Basic realm=\"x\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
        }
    });
    (port, rx)
}

#[test]
fn the_token_reaches_the_server_and_shows_up_nowhere_else() {
    let Some(lab) = Lab::new() else { return };
    let (port, headers) = locked_server();
    let request = CloneRequest {
        source: source(&format!("http://127.0.0.1:{port}/loja.git")),
        dest: lab.0.join("loja"),
        logins: vec![Login::Password {
            user: "orbit".into(),
            password: Secret::new("token-%s-'\"$HOME"),
        }],
    };
    let cmd = clone_command(&request, &request.logins[0]);
    let line = format!("{:?}", cmd.get_args().collect::<Vec<_>>());
    assert!(!line.contains("token-"), "{line}");

    let error = run(&request).0.unwrap_err();
    assert_eq!(error.kind, Failure::Login, "{error:?}");
    assert!(!error.detail.contains("token-"), "{error:?}");
    let sent = headers.recv_timeout(Duration::from_secs(5)).unwrap();
    // "orbit:token-%s-'\"$HOME" in base64: nothing in it was read by the shell.
    assert!(
        sent.ends_with("Basic b3JiaXQ6dG9rZW4tJXMtJyIkSE9NRQ=="),
        "{sent}"
    );
    assert!(!request.dest.exists());
}
