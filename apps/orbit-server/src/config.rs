//! Configuracao do `orbit-server` (`config.toml`) e resolucao de diretorios de estado/runtime.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use directories::BaseDirs;
use serde::{Deserialize, Serialize};

/// Variavel de ambiente que aponta para o arquivo `config.toml` do servidor.
pub const CONFIG_ENV: &str = "ORBIT_SERVER_CONFIG";
/// Variavel de ambiente para o diretorio de estado (ou `$STATE_DIRECTORY` do systemd).
pub const STATE_DIR_ENV: &str = "ORBIT_SERVER_STATE_DIR";

/// Um projeto declarado em `[[workspace]]` no `config.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceConfig {
    pub name: String,
    pub path: PathBuf,
    #[serde(default)]
    pub linked_vaults: Vec<PathBuf>,
}

/// Configuracao principal carregada de `$ORBIT_SERVER_CONFIG` ou `~/.config/orbit-server/config.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ServerConfig {
    /// Endereco do `orbit-relay` (ex.: `https://orbit-relay.exemplo.com`).
    pub relay_url: String,
    /// Nome anunciado no `Hello` para celular e app desktop.
    pub server_name: String,
    /// Pastas raiz permitidas para criar novos workspaces remotamente (`CreateWorkspace`).
    pub allowed_roots: Vec<PathBuf>,
    /// Limite opcional de sessoes simultaneas (`None` ou `Some(0)` = sem limite artificial).
    pub max_sessions: Option<usize>,
    /// Shell padrao para novos terminais (`None` usa `$SHELL` / `/bin/bash` / `/bin/sh`).
    pub default_shell: Option<String>,
    /// Cofres Obsidian globais expostos na aba Notas.
    pub vaults: Vec<PathBuf>,
    /// A fila de pedidos segue sozinha depois que o servidor reinicia. Desligado, ela volta
    /// pausada. O que a pessoa pausou, ou parou no meio, espera por ela de qualquer jeito.
    pub resume_queue_after_restart: bool,
    /// Projetos abertos inicialmente pelo servidor.
    #[serde(default, rename = "workspace")]
    pub workspaces: Vec<WorkspaceConfig>,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            relay_url: String::new(),
            server_name: default_server_name(),
            allowed_roots: Vec::new(),
            max_sessions: None,
            default_shell: None,
            vaults: Vec::new(),
            resume_queue_after_restart: false,
            workspaces: Vec::new(),
        }
    }
}

impl ServerConfig {
    /// Carrega a configuracao de `path` (erro se o arquivo nao existir ou estiver invalido).
    pub fn load(path: &Path) -> Result<Self, String> {
        let raw = fs::read_to_string(path)
            .map_err(|e| format!("Falha ao ler configuracao {}: {e}", path.display()))?;
        Self::parse(&raw).map_err(|e| format!("Erro no TOML {}: {e}", path.display()))
    }

    /// Parser unico do `config.toml` (usado por `load` e por `check_config`),
    /// ja com as normalizacoes que o servidor aplica ao subir.
    fn parse(raw: &str) -> Result<Self, toml::de::Error> {
        let mut cfg: Self = toml::from_str(raw)?;
        cfg.relay_url = cfg.relay_url.trim().trim_end_matches('/').to_string();
        if cfg.server_name.trim().is_empty() {
            cfg.server_name = default_server_name();
        }
        Ok(cfg)
    }

    /// Valida campos obrigatorios antes de subir o servidor.
    pub fn validate(&self) -> Result<(), String> {
        if self.relay_url.is_empty() {
            return Err("Defina `relay_url` no config.toml do orbit-server.".to_string());
        }
        let ok_scheme = self.relay_url.starts_with("https://")
            || self.relay_url.starts_with("wss://")
            || self.relay_url.starts_with("http://127.0.0.1")
            || self.relay_url.starts_with("http://localhost")
            || self.relay_url.starts_with("ws://127.0.0.1")
            || self.relay_url.starts_with("ws://localhost");
        if !ok_scheme {
            return Err(
                "relay_url deve usar https:// ou wss:// (http:// apenas em localhost).".to_string(),
            );
        }
        Ok(())
    }

    /// Limite efetivo de sessoes (`None` quando ilimitado).
    pub fn effective_max_sessions(&self) -> Option<usize> {
        self.max_sessions.filter(|&n| n > 0)
    }
}

/// Chaves de topo aceitas no `config.toml` (espelha os campos de `ServerConfig`).
const KNOWN_CONFIG_KEYS: &[&str] = &[
    "relay_url",
    "server_name",
    "allowed_roots",
    "max_sessions",
    "default_shell",
    "vaults",
    "resume_queue_after_restart",
    "workspace",
];

/// Chaves aceitas em cada `[[workspace]]` (espelha `WorkspaceConfig`).
const KNOWN_WORKSPACE_KEYS: &[&str] = &["name", "path", "linked_vaults"];

/// Resumo de um `check-config` aprovado, para o CLI imprimir. Nao carrega
/// segredo: `relay_url` vai como configurada e quem imprime sanitiza (ver
/// `control::sanitize_relay_url`), porque um token pode ter sido embutido
/// nela por engano.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigCheckReport {
    pub config_path: PathBuf,
    pub server_name: String,
    pub relay_url: String,
    pub allowed_roots: Vec<PathBuf>,
    pub workspaces: usize,
    pub vaults: usize,
    /// Problemas que nao impedem o servidor de subir (exit code continua 0).
    pub warnings: Vec<String>,
}

/// Argumentos aceitos depois de `orbit-server check-config`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckConfigArgs {
    pub config_path: Option<PathBuf>,
}

/// Le os argumentos depois de `check-config`: so `--config PATH`. Argumento
/// desconhecido ou `--config` sem valor e erro de uso, para um typo nao
/// validar silenciosamente outro arquivo (o padrao).
pub fn parse_check_config_args(args: &[String]) -> Result<CheckConfigArgs, String> {
    let mut parsed = CheckConfigArgs { config_path: None };
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--config" => {
                let value = iter
                    .next()
                    .filter(|v| !v.starts_with("--"))
                    .ok_or_else(|| "Uso: orbit-server check-config [--config PATH]".to_string())?;
                parsed.config_path = Some(PathBuf::from(value));
            }
            other => {
                return Err(format!(
                    "Argumento desconhecido para check-config: {other}. \
                     Uso: orbit-server check-config [--config PATH]"
                ));
            }
        }
    }
    Ok(parsed)
}

/// Valida o `config.toml` de `path` sem iniciar o servidor: nao abre socket,
/// nao conecta no relay e nao cria diretorio nem arquivo nenhum.
///
/// Reaproveita o parser de `ServerConfig::load` e o `validate()` que o `run`
/// usa, e soma o que so faz sentido conferir antes de subir: chaves
/// desconhecidas (um typo como `allowed_root` seria ignorado em silencio
/// pelo serde), cada `allowed_roots` existindo como diretorio de caminho
/// absoluto, e os caminhos de `[[workspace]]`/`vaults`. Todos os problemas
/// sao coletados de uma vez; nenhum valor do arquivo e ecoado nas mensagens
/// (so nomes de chave e caminhos), para um segredo embutido na `relay_url`
/// nao vazar nem no erro de sintaxe do TOML, cujo `Display` traz o trecho
/// da linha.
pub fn check_config(path: &Path) -> Result<ConfigCheckReport, Vec<String>> {
    let raw = match fs::read_to_string(path) {
        Ok(raw) => raw,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return Err(vec![format!(
                "Arquivo de configuracao nao encontrado: {}. Crie o config.toml \
                 (exemplo em docs/SERVER.md) ou aponte outro com --config PATH / \
                 $ORBIT_SERVER_CONFIG.",
                path.display()
            )]);
        }
        Err(e) => {
            return Err(vec![format!(
                "Falha ao ler configuracao {}: {e}. Confira as permissoes do \
                 arquivo para o usuario que roda o orbit-server.",
                path.display()
            )]);
        }
    };

    let mut problems: Vec<String> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();

    // Chaves desconhecidas: o parser tipado as ignora, entao conferir na
    // tabela crua. Se o TOML nem parseia como valor, o erro do parser
    // tipado abaixo ja cobre.
    if let Ok(toml::Value::Table(table)) = raw.parse::<toml::Value>() {
        for key in table.keys() {
            if !KNOWN_CONFIG_KEYS.contains(&key.as_str()) {
                problems.push(format!(
                    "Chave desconhecida `{key}` no config.toml (seria ignorada pelo \
                     servidor). Chaves aceitas: {}.",
                    KNOWN_CONFIG_KEYS.join(", ")
                ));
            }
        }
        if let Some(toml::Value::Array(workspaces)) = table.get("workspace") {
            for (index, workspace) in workspaces.iter().enumerate() {
                if let toml::Value::Table(workspace) = workspace {
                    for key in workspace.keys() {
                        if !KNOWN_WORKSPACE_KEYS.contains(&key.as_str()) {
                            problems.push(format!(
                                "Chave desconhecida `{key}` no [[workspace]] numero {} \
                                 (seria ignorada pelo servidor). Chaves aceitas: {}.",
                                index + 1,
                                KNOWN_WORKSPACE_KEYS.join(", ")
                            ));
                        }
                    }
                }
            }
        }
    }

    let cfg = match ServerConfig::parse(&raw) {
        Ok(cfg) => cfg,
        Err(e) => {
            // So a mensagem e a posicao: o Display completo do erro inclui o
            // trecho da linha, que pode conter um segredo embutido.
            let position = e
                .span()
                .and_then(|span| line_col(&raw, span.start))
                .map(|(line, col)| format!(" (linha {line}, coluna {col})"))
                .unwrap_or_default();
            problems.push(format!(
                "Erro no TOML {}{position}: {}",
                path.display(),
                e.message()
            ));
            return Err(problems);
        }
    };

    if let Err(e) = cfg.validate() {
        problems.push(e);
    }

    if cfg.allowed_roots.is_empty() {
        warnings.push(
            "`allowed_roots` esta vazio ou ausente: criar workspace novo pelo \
             celular/navegador fica desativado (os [[workspace]] declarados \
             continuam valendo)."
                .to_string(),
        );
    }
    let mut seen_roots: Vec<PathBuf> = Vec::new();
    for root in &cfg.allowed_roots {
        check_allowed_root(root, &mut problems, &mut warnings);
        let canonical = fs::canonicalize(root).unwrap_or_else(|_| root.clone());
        if seen_roots.contains(&canonical) {
            warnings.push(format!(
                "`allowed_roots` repete {}: a duplicata nao faz mal, mas pode sair.",
                root.display()
            ));
        } else {
            seen_roots.push(canonical);
        }
    }

    let mut seen_names: Vec<&str> = Vec::new();
    for workspace in &cfg.workspaces {
        if workspace.name.trim().is_empty() {
            problems.push(format!(
                "[[workspace]] com `name` vazio (path {}): de um nome ao projeto.",
                workspace.path.display()
            ));
        } else if seen_names.contains(&workspace.name.as_str()) {
            warnings.push(format!(
                "Dois [[workspace]] com o nome `{}`: o celular pode mostrar os \
                 dois iguais; renomeie um deles.",
                workspace.name
            ));
        } else {
            seen_names.push(workspace.name.as_str());
        }
        check_declared_dir(
            &format!("[[workspace]] `{}`", workspace.name),
            &workspace.path,
            &mut problems,
            &mut warnings,
        );
        for vault in &workspace.linked_vaults {
            check_declared_dir("`linked_vaults`", vault, &mut problems, &mut warnings);
        }
    }
    for vault in &cfg.vaults {
        check_declared_dir("`vaults`", vault, &mut problems, &mut warnings);
    }

    if let Some(shell) = cfg
        .default_shell
        .as_deref()
        .filter(|s| !s.trim().is_empty())
    {
        let shell_path = Path::new(shell);
        if shell_path.is_absolute() && !shell_path.exists() {
            warnings.push(format!(
                "`default_shell` aponta para {shell}, que nao existe nesta \
                 maquina: terminais novos vao falhar ao abrir."
            ));
        }
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(metadata) = fs::metadata(path) {
            if metadata.permissions().mode() & 0o007 != 0 {
                warnings.push(format!(
                    "{} esta acessivel por outros usuarios da maquina. Se ele \
                     guardar algo sensivel, aperte com `chmod 0640` e o grupo do \
                     usuario do servidor.",
                    path.display()
                ));
            }
        }
    }

    if problems.is_empty() {
        Ok(ConfigCheckReport {
            config_path: path.to_path_buf(),
            server_name: cfg.server_name,
            relay_url: cfg.relay_url,
            allowed_roots: cfg.allowed_roots,
            workspaces: cfg.workspaces.len(),
            vaults: cfg.vaults.len(),
            warnings,
        })
    } else {
        Err(problems)
    }
}

/// Um `allowed_roots` precisa ser diretorio existente de caminho absoluto:
/// e contra ele (canonicalizado) que `CreateWorkspace` confina os caminhos.
fn check_allowed_root(root: &Path, problems: &mut Vec<String>, warnings: &mut Vec<String>) {
    if root.as_os_str().is_empty() {
        problems.push(
            "`allowed_roots` tem um caminho vazio: remova a entrada ou aponte \
             para a pasta dos projetos."
                .to_string(),
        );
        return;
    }
    if !root.is_absolute() {
        problems.push(format!(
            "`allowed_roots` com caminho relativo {}: use o caminho absoluto \
             (ex.: /home/orbit/projects), senao ele depende da pasta de onde o \
             servidor foi iniciado.",
            root.display()
        ));
        return;
    }
    if root == Path::new("/") {
        warnings.push(
            "`allowed_roots` inclui `/`: isso libera criar workspace em \
             qualquer pasta da maquina. Aponte so para a pasta dos projetos."
                .to_string(),
        );
    }
    match fs::metadata(root) {
        Ok(metadata) if metadata.is_dir() => {}
        Ok(_) => problems.push(format!(
            "`allowed_roots` {} existe mas nao e um diretorio: aponte para a \
             pasta que contem os projetos.",
            root.display()
        )),
        Err(e) if e.kind() == io::ErrorKind::NotFound => problems.push(format!(
            "`allowed_roots` {} nao existe: crie a pasta (com dono sendo o \
             usuario do servidor) ou corrija o caminho no config.toml.",
            root.display()
        )),
        Err(e) => problems.push(format!(
            "Nao deu para conferir `allowed_roots` {}: {e}. Confira as \
             permissoes para o usuario que roda o orbit-server.",
            root.display()
        )),
    }
}

/// Caminho declarado em `[[workspace]]`/`vaults`: relativo e erro (depende do
/// diretorio de trabalho do servico); ausente e aviso, porque o servidor
/// sobe assim mesmo e so registra o workspace que nao existe.
fn check_declared_dir(
    label: &str,
    dir: &Path,
    problems: &mut Vec<String>,
    warnings: &mut Vec<String>,
) {
    if !dir.is_absolute() {
        problems.push(format!(
            "{label} com caminho relativo {}: use o caminho absoluto.",
            dir.display()
        ));
    } else if !dir.is_dir() {
        warnings.push(format!(
            "{label} {} nao existe ou nao e um diretorio: o servidor sobe, \
             mas esse projeto/cofre fica indisponivel ate a pasta existir.",
            dir.display()
        ));
    }
}

/// Linha e coluna (1-based) do byte `offset` em `raw`, para apontar o erro
/// de sintaxe sem ecoar o trecho da linha.
fn line_col(raw: &str, offset: usize) -> Option<(usize, usize)> {
    let prefix = raw.get(..offset.min(raw.len()))?;
    let line = prefix.matches('\n').count() + 1;
    let col = prefix
        .rsplit('\n')
        .next()
        .map_or(1, |tail| tail.chars().count() + 1);
    Some((line, col))
}

fn default_server_name() -> String {
    std::env::var("HOSTNAME")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            fs::read_to_string("/etc/hostname")
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        })
        .unwrap_or_else(|| "Orbit Server".to_string())
}

/// Caminho padrao do arquivo de configuracao: `$ORBIT_SERVER_CONFIG` ou
/// `~/.config/orbit-server/config.toml`.
pub fn default_config_path() -> PathBuf {
    if let Some(env) = std::env::var_os(CONFIG_ENV).filter(|v| !v.is_empty()) {
        return PathBuf::from(env);
    }
    if let Some(base) = BaseDirs::new() {
        return base
            .home_dir()
            .join(".config")
            .join("orbit-server")
            .join("config.toml");
    }
    PathBuf::from("orbit-server.toml")
}

/// Diretorio de estado: `$ORBIT_SERVER_STATE_DIR`, `$STATE_DIRECTORY` (systemd) ou
/// `~/.local/state/orbit-server`.
pub fn default_state_dir() -> PathBuf {
    for var in [STATE_DIR_ENV, "STATE_DIRECTORY"] {
        if let Some(val) = std::env::var_os(var).filter(|v| !v.is_empty()) {
            // O systemd pode listar varios caminhos separados por `:`; usamos o primeiro.
            let text = val.to_string_lossy();
            if let Some(first) = text.split(':').find(|s| !s.is_empty()) {
                return PathBuf::from(first);
            }
        }
    }
    if let Some(base) = BaseDirs::new() {
        return base
            .home_dir()
            .join(".local")
            .join("state")
            .join("orbit-server");
    }
    PathBuf::from(".orbit-server-state")
}

/// Caminho do socket Unix local de controle: `$RUNTIME_DIRECTORY/orbit-server.sock`,
/// `$XDG_RUNTIME_DIR/orbit-server.sock` ou `/tmp/orbit-server-<uid>.sock`.
pub fn default_socket_path() -> PathBuf {
    if let Some(val) = std::env::var_os("ORBIT_SERVER_SOCKET").filter(|v| !v.is_empty()) {
        return PathBuf::from(val);
    }
    for var in ["RUNTIME_DIRECTORY", "XDG_RUNTIME_DIR"] {
        if let Some(val) = std::env::var_os(var).filter(|v| !v.is_empty()) {
            let text = val.to_string_lossy();
            if let Some(first) = text.split(':').find(|s| !s.is_empty()) {
                return PathBuf::from(first).join("orbit-server.sock");
            }
        }
    }
    let suffix = crate::security::current_uid().unwrap_or(0);
    std::env::temp_dir().join(format!("orbit-server-{suffix}.sock"))
}

/// Garante que o diretorio exista com permissao 0700 no Unix.
pub fn ensure_private_dir(dir: &Path) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_toml_config_with_workspaces_and_unlimited_default() {
        let dir = std::env::temp_dir().join(format!("orbit-srv-cfg-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("config.toml");
        fs::write(
            &file,
            r#"
relay_url = "https://relay.example.com/"
server_name = "Oracle ARM"
allowed_roots = ["/srv/projects"]

[[workspace]]
name = "orbit"
path = "/srv/projects/orbit"
"#,
        )
        .unwrap();

        let cfg = ServerConfig::load(&file).unwrap();
        assert_eq!(cfg.relay_url, "https://relay.example.com");
        assert_eq!(cfg.server_name, "Oracle ARM");
        assert_eq!(cfg.effective_max_sessions(), None);
        assert_eq!(cfg.workspaces.len(), 1);
        assert_eq!(cfg.workspaces[0].name, "orbit");
        assert!(cfg.validate().is_ok());

        let _ = fs::remove_dir_all(&dir);
    }

    fn temp_config(name: &str, contents: &str) -> (PathBuf, PathBuf) {
        let dir =
            std::env::temp_dir().join(format!("orbit-srv-check-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("config.toml");
        fs::write(&file, contents).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
        }
        (dir, file)
    }

    #[test]
    fn parses_check_config_args() {
        assert_eq!(
            parse_check_config_args(&[]).unwrap(),
            CheckConfigArgs { config_path: None }
        );
        assert_eq!(
            parse_check_config_args(&["--config".to_string(), "/tmp/c.toml".to_string()]).unwrap(),
            CheckConfigArgs {
                config_path: Some(PathBuf::from("/tmp/c.toml"))
            }
        );
        assert!(parse_check_config_args(&["--confg".to_string()]).is_err());
        assert!(parse_check_config_args(&["--config".to_string()]).is_err());
        assert!(parse_check_config_args(&["--config".to_string(), "--json".to_string()]).is_err());
    }

    #[test]
    fn check_config_accepts_valid_temp_config() {
        let (dir, file) = temp_config("valid", "");
        let projects = dir.join("projects");
        let workspace = projects.join("orbit");
        fs::create_dir_all(&workspace).unwrap();
        fs::write(
            &file,
            format!(
                "relay_url = \"https://relay.example.com/\"\n\
                 server_name = \"Teste\"\n\
                 allowed_roots = [{:?}]\n\n\
                 [[workspace]]\nname = \"orbit\"\npath = {:?}\n",
                projects.to_string_lossy(),
                workspace.to_string_lossy()
            ),
        )
        .unwrap();

        let report = check_config(&file).unwrap();
        assert_eq!(report.config_path, file);
        assert_eq!(report.server_name, "Teste");
        assert_eq!(report.relay_url, "https://relay.example.com");
        assert_eq!(report.allowed_roots, [projects]);
        assert_eq!(report.workspaces, 1);
        assert_eq!(report.vaults, 0);
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn check_config_rejects_invalid_toml_without_echoing_secret() {
        // Mesmo com credencial embutida na relay_url, o erro de sintaxe nao
        // pode ecoar o trecho da linha (o Display do toml traz o snippet).
        let (dir, file) = temp_config(
            "invalid",
            "relay_url = \"https://usuario:segredo-teste@relay.example.com\"\n\
             allowed_roots = [\n",
        );
        let problems = check_config(&file).unwrap_err();
        let joined = problems.join("\n");
        assert!(joined.contains("Erro no TOML"), "{joined}");
        assert!(joined.contains("linha"), "{joined}");
        assert!(!joined.contains("segredo-teste"), "{joined}");
        assert!(!joined.contains("usuario"), "{joined}");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn check_config_rejects_missing_allowed_root_and_collects_problems() {
        let (dir, file) = temp_config("missing-root", "");
        let missing = dir.join("nao-existe");
        fs::write(
            &file,
            format!(
                "relay_url = \"http://relay.example.com\"\n\
                 allowed_root = [{:?}]\n\
                 allowed_roots = [{:?}, \"relativo/projects\"]\n",
                missing.to_string_lossy(),
                missing.to_string_lossy()
            ),
        )
        .unwrap();

        let problems = check_config(&file).unwrap_err();
        let joined = problems.join("\n");
        // Todos de uma vez: relay sem https, chave com typo, root ausente e
        // root relativo, cada um dizendo o que corrigir.
        assert!(problems.len() >= 4, "{joined}");
        assert!(joined.contains("https://"), "{joined}");
        assert!(joined.contains("`allowed_root`"), "{joined}");
        assert!(joined.contains(&missing.display().to_string()), "{joined}");
        assert!(joined.contains("nao existe"), "{joined}");
        assert!(joined.contains("relativo"), "{joined}");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn check_config_rejects_missing_file_and_root_that_is_file() {
        let (dir, file) = temp_config("root-file", "");
        let problems = check_config(&dir.join("sem-config.toml")).unwrap_err();
        assert!(problems[0].contains("nao encontrado"), "{problems:?}");
        assert!(problems[0].contains("--config"), "{problems:?}");

        fs::write(
            &file,
            format!(
                "relay_url = \"https://relay.example.com\"\nallowed_roots = [{:?}]\n",
                file.to_string_lossy()
            ),
        )
        .unwrap();
        let problems = check_config(&file).unwrap_err();
        assert!(
            problems.iter().any(|p| p.contains("nao e um diretorio")),
            "{problems:?}"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn check_config_warns_when_allowed_roots_absent() {
        // Sem allowed_roots o servidor sobe (so nao cria workspace remoto):
        // e aviso, nao erro.
        let (dir, file) = temp_config("no-roots", "relay_url = \"https://relay.example.com\"\n");
        let report = check_config(&file).unwrap();
        assert!(report.allowed_roots.is_empty());
        assert!(
            report.warnings.iter().any(|w| w.contains("allowed_roots")),
            "{:?}",
            report.warnings
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rejects_non_https_remote_relay_url() {
        let cfg = ServerConfig {
            relay_url: "http://relay.example.com".into(),
            ..Default::default()
        };
        assert!(cfg.validate().is_err());

        let local = ServerConfig {
            relay_url: "http://127.0.0.1:8787".into(),
            ..Default::default()
        };
        assert!(local.validate().is_ok());
    }
}
