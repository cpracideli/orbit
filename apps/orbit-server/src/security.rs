//! Controles de seguranca obrigatorios do `orbit-server`:
//! - recusa iniciar como root (UID 0);
//! - exige permissao 0600 no arquivo de identidade e demais arquivos sensiveis;
//! - log de acessos em `access.log` (sem nunca registrar conteudo do terminal).

use std::fs::{self, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use chrono::Utc;

/// Descobre o UID efetivo atual no Linux/Unix sem depender de FFI externo.
pub fn current_uid() -> Option<u32> {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::MetadataExt;
        if let Ok(meta) = fs::metadata("/proc/self") {
            return Some(meta.uid());
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        // Fallback portavel em outros Unix: le `/proc/self/status` ou pasta temporaria.
        if let Ok(status) = fs::read_to_string("/proc/self/status") {
            for line in status.lines() {
                if let Some(rest) = line.strip_prefix("Uid:") {
                    if let Some(euid) = rest.split_whitespace().nth(1) {
                        if let Ok(uid) = euid.parse::<u32>() {
                            return Some(uid);
                        }
                    }
                }
            }
        }
        let probe = std::env::temp_dir().join(format!(".orbit-uid-probe-{}", std::process::id()));
        if fs::write(&probe, b"").is_ok() {
            let uid = fs::metadata(&probe).ok().map(|m| m.uid());
            let _ = fs::remove_file(&probe);
            return uid;
        }
    }
    None
}

/// Recusa iniciar o servidor como root (`UID == 0`).
pub fn ensure_not_root() -> Result<(), String> {
    if current_uid() == Some(0) {
        return Err(
            "Recusado: orbit-server nao pode rodar como root (UID 0). Use um usuario dedicado (ex.: `orbit`) fora do grupo docker."
                .to_string(),
        );
    }
    Ok(())
}

/// Verifica se um arquivo sensivel existente tem permissao 0600 (sem acesso para grupo/outros).
pub fn verify_secret_file_mode(path: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let meta = fs::metadata(path)
            .map_err(|e| format!("Falha ao inspecionar {}: {e}", path.display()))?;
        let mode = meta.permissions().mode() & 0o777;
        if mode & 0o077 != 0 {
            return Err(format!(
                "Permissao insegura ({mode:04o}) em {}. Exigido 0600 (`chmod 600 {}`).",
                path.display(),
                path.display()
            ));
        }
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

/// Grava um arquivo sensivel de forma atomica com permissao 0600 no Unix.
pub fn write_secret_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        crate::config::ensure_private_dir(parent)?;
    }
    let tmp = path.with_extension(format!("tmp.{}", std::process::id()));
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let mut file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600))?;
    }
    #[cfg(not(unix))]
    {
        fs::write(&tmp, bytes)?;
    }
    fs::rename(&tmp, path)?;
    Ok(())
}

/// Registro append-only de eventos de acesso em `$STATE_DIRECTORY/access.log`.
/// Nunca grava bytes ou texto de saida/entrada de terminal.
#[derive(Debug, Clone)]
pub struct AccessLog {
    path: PathBuf,
}

impl AccessLog {
    pub fn new(state_dir: &Path) -> Self {
        Self {
            path: state_dir.join("access.log"),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Registra um evento (ex.: `pair`, `revoke`, `connect`, `open_shell`, `start_agent`).
    pub fn record(&self, event: &str, detail: &str) {
        let clean_detail: String = detail
            .chars()
            .map(|c| if c == '\n' || c == '\r' { ' ' } else { c })
            .take(200)
            .collect();
        let line = format!("{} {} {}\n", Utc::now().to_rfc3339(), event, clean_detail);
        if let Some(parent) = self.path.parent() {
            let _ = crate::config::ensure_private_dir(parent);
        }
        #[cfg(unix)]
        let file = {
            use std::os::unix::fs::OpenOptionsExt;
            OpenOptions::new()
                .create(true)
                .append(true)
                .mode(0o600)
                .open(&self.path)
        };
        #[cfg(not(unix))]
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path);
        if let Ok(mut f) = file {
            let _ = f.write_all(line.as_bytes());
        }
    }

    /// Le as ultimas `limit` linhas do log de acesso (mais recentes por ultimo).
    pub fn tail(&self, limit: usize) -> Vec<String> {
        let Ok(raw) = fs::read_to_string(&self.path) else {
            return Vec::new();
        };
        let lines: Vec<String> = raw
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(str::to_string)
            .collect();
        let start = lines.len().saturating_sub(limit);
        lines[start..].to_vec()
    }
}

/// Leitura incremental do `access.log` para o `log --follow`: guarda o
/// deslocamento ja lido e so devolve linhas novas a cada `poll`, sem reler
/// o arquivo inteiro. Rotacao (arquivo substituido, outro inode) e
/// truncamento (arquivo menor que o deslocamento, ex.: copytruncate)
/// recomecam do inicio do arquivo novo; arquivo ausente (janela entre
/// renomear e recriar) espera a recriacao. Linha ainda sem `\n` final fica
/// guardada ate completar, para nao sair partida nem duplicada.
#[derive(Debug)]
pub struct AccessLogTail {
    path: PathBuf,
    offset: u64,
    /// `(dev, inode)` do arquivo aberto na ultima leitura (Unix).
    file_id: Option<(u64, u64)>,
    partial: Vec<u8>,
}

fn file_id(meta: &fs::Metadata) -> Option<(u64, u64)> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Some((meta.dev(), meta.ino()))
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        None
    }
}

/// Linhas completas de `bytes` (sem linhas vazias, como em `AccessLog::tail`)
/// e o resto ainda sem `\n`, que fica para a proxima leitura.
fn split_complete_lines(bytes: &[u8]) -> (Vec<String>, Vec<u8>) {
    let Some(last_newline) = bytes.iter().rposition(|b| *b == b'\n') else {
        return (Vec::new(), bytes.to_vec());
    };
    let (complete, rest) = bytes.split_at(last_newline + 1);
    let lines = String::from_utf8_lossy(complete)
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(str::to_string)
        .collect();
    (lines, rest.to_vec())
}

impl AccessLogTail {
    /// Abre o acompanhamento: devolve as ultimas `initial_lines` linhas
    /// completas e posiciona a leitura no fim do arquivo. Arquivo ausente
    /// devolve vazio e o `poll` passa a entregar quando ele for criado.
    pub fn open(path: &Path, initial_lines: usize) -> (Vec<String>, Self) {
        let mut tail = Self {
            path: path.to_path_buf(),
            offset: 0,
            file_id: None,
            partial: Vec::new(),
        };
        let Ok(mut file) = fs::File::open(path) else {
            return (Vec::new(), tail);
        };
        let mut bytes = Vec::new();
        if file.read_to_end(&mut bytes).is_err() {
            return (Vec::new(), tail);
        }
        tail.file_id = file.metadata().ok().as_ref().and_then(file_id);
        tail.offset = bytes.len() as u64;
        let (lines, partial) = split_complete_lines(&bytes);
        tail.partial = partial;
        let start = lines.len().saturating_sub(initial_lines);
        (lines[start..].to_vec(), tail)
    }

    /// Linhas novas desde a ultima leitura (vazio se nada mudou, se o
    /// arquivo sumiu ou se a leitura falhou; a proxima chamada tenta de
    /// novo a partir do mesmo ponto).
    pub fn poll(&mut self) -> Vec<String> {
        let Ok(mut file) = fs::File::open(&self.path) else {
            // Rotacao em andamento ou log apagado: recomeca quando voltar.
            self.offset = 0;
            self.file_id = None;
            self.partial.clear();
            return Vec::new();
        };
        let Ok(meta) = file.metadata() else {
            return Vec::new();
        };
        let id = file_id(&meta);
        let rotated = matches!((self.file_id, id), (Some(old), Some(new)) if old != new);
        let truncated = meta.len() < self.offset;
        if rotated || truncated {
            self.offset = 0;
            self.partial.clear();
        }
        if file.seek(SeekFrom::Start(self.offset)).is_err() {
            return Vec::new();
        }
        let mut bytes = Vec::new();
        if file.read_to_end(&mut bytes).is_err() {
            return Vec::new();
        }
        self.file_id = id;
        self.offset += bytes.len() as u64;
        if bytes.is_empty() {
            return Vec::new();
        }
        let mut buffered = std::mem::take(&mut self.partial);
        buffered.extend_from_slice(&bytes);
        let (lines, partial) = split_complete_lines(&buffered);
        self.partial = partial;
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_world_or_group_readable_identity_file() {
        let dir = std::env::temp_dir().join(format!("orbit-srv-sec-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let secret = dir.join("identity.json");
        write_secret_file(&secret, b"{}").unwrap();
        assert!(verify_secret_file_mode(&secret).is_ok());

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&secret, fs::Permissions::from_mode(0o644)).unwrap();
            assert!(verify_secret_file_mode(&secret).is_err());
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn access_log_records_and_tails_entries() {
        let dir = std::env::temp_dir().join(format!("orbit-srv-log-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let log = AccessLog::new(&dir);
        log.record("pair", "device=dev-1 name=iPhone");
        log.record("connect", "device=dev-1");
        log.record("open_shell", "ws=orbit session=s1");
        let last2 = log.tail(2);
        assert_eq!(last2.len(), 2);
        assert!(last2[0].contains("connect device=dev-1"));
        assert!(last2[1].contains("open_shell ws=orbit session=s1"));
        let _ = fs::remove_dir_all(&dir);
    }

    fn tail_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("orbit-srv-tail-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn append(path: &Path, text: &str) {
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .unwrap();
        file.write_all(text.as_bytes()).unwrap();
    }

    #[test]
    fn tail_open_returns_last_lines_and_poll_only_new_ones() {
        let dir = tail_dir("incremental");
        let path = dir.join("access.log");
        fs::write(&path, "um\ndois\ntres\n").unwrap();

        let (initial, mut tail) = AccessLogTail::open(&path, 2);
        assert_eq!(initial, ["dois", "tres"]);
        assert!(tail.poll().is_empty());

        append(&path, "quatro\n");
        assert_eq!(tail.poll(), ["quatro"]);
        assert!(tail.poll().is_empty());

        // Linha ainda sem \n nao sai partida; completa na proxima leitura.
        append(&path, "cin");
        assert!(tail.poll().is_empty());
        append(&path, "co\nseis\n");
        assert_eq!(tail.poll(), ["cinco", "seis"]);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn tail_open_with_zero_lines_starts_at_the_end() {
        let dir = tail_dir("zero");
        let path = dir.join("access.log");
        fs::write(&path, "antiga\n").unwrap();

        let (initial, mut tail) = AccessLogTail::open(&path, 0);
        assert!(initial.is_empty());
        append(&path, "nova\n");
        assert_eq!(tail.poll(), ["nova"]);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn tail_survives_truncation() {
        let dir = tail_dir("truncate");
        let path = dir.join("access.log");
        fs::write(&path, "linha bem longa um\nlinha bem longa dois\n").unwrap();
        let (_, mut tail) = AccessLogTail::open(&path, 50);

        // copytruncate: mesmo arquivo, conteudo menor que o deslocamento.
        fs::write(&path, "depois\n").unwrap();
        assert_eq!(tail.poll(), ["depois"]);
        append(&path, "seguinte\n");
        assert_eq!(tail.poll(), ["seguinte"]);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn tail_survives_rotation_and_missing_file() {
        let dir = tail_dir("rotate");
        let path = dir.join("access.log");
        fs::write(&path, "antes da rotacao\n").unwrap();
        let (_, mut tail) = AccessLogTail::open(&path, 50);

        // Rotacao: renomeia e recria; so as linhas do arquivo novo saem,
        // mesmo ele sendo maior que o deslocamento antigo.
        fs::rename(&path, dir.join("access.log.1")).unwrap();
        fs::write(&path, "arquivo novo um\narquivo novo dois\n").unwrap();
        assert_eq!(tail.poll(), ["arquivo novo um", "arquivo novo dois"]);

        // Janela sem arquivo: poll vazio, e a recriacao e lida do inicio.
        fs::remove_file(&path).unwrap();
        assert!(tail.poll().is_empty());
        fs::write(&path, "recriado\n").unwrap();
        assert_eq!(tail.poll(), ["recriado"]);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn tail_open_missing_file_waits_for_creation() {
        let dir = tail_dir("missing");
        let path = dir.join("access.log");

        let (initial, mut tail) = AccessLogTail::open(&path, 50);
        assert!(initial.is_empty());
        assert!(tail.poll().is_empty());

        fs::write(&path, "primeira\n").unwrap();
        assert_eq!(tail.poll(), ["primeira"]);

        let _ = fs::remove_dir_all(&dir);
    }
}
