//! Fotos e arquivos que chegam do celular para mostrar a um agente.
//!
//! O arquivo vem em pedacos pelo canal cifrado e so pode cair na pasta que o host escolheu para
//! isso: o nome do celular vira parte do nome final, sem separadores de pasta. Cada resposta diz
//! quanto o host ja tem, entao o celular retoma do ponto certo depois de uma queda.

use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use base64::Engine as _;
use orbit_core::remote::{upload_errors, RemoteMessage};

/// Nome da pasta dos arquivos recebidos, dentro da pasta de dados do host.
pub const UPLOADS_DIR: &str = "uploads";
/// Maior arquivo aceito do celular.
pub const MAX_UPLOAD_BYTES: u64 = 20 * 1024 * 1024;
/// Arquivos pela metade de um mesmo aparelho.
const MAX_PARTIAL: usize = 8;
/// Um envio parado por este tempo e esquecido.
const PARTIAL_IDLE: Duration = Duration::from_secs(30 * 60);
/// Um arquivo recebido fica na pasta por este tempo.
const KEEP: Duration = Duration::from_secs(7 * 24 * 60 * 60);
/// Acima disto os mais antigos saem antes da hora.
const MAX_FOLDER_BYTES: u64 = 500 * 1024 * 1024;
/// Envios lembrados por aparelho; os arquivos dos mais antigos continuam na pasta.
const MAX_REMEMBERED: usize = 64;
const PART_SUFFIX: &str = ".part";

/// Um pedaco de arquivo, como veio em [`RemoteMessage::UploadChunk`].
#[derive(Debug, Clone, Copy)]
pub struct Chunk<'a> {
    pub upload_id: &'a str,
    pub name: &'a str,
    pub size: u64,
    pub offset: u64,
    pub data: &'a str,
}

#[derive(Debug)]
struct Upload {
    path: PathBuf,
    size: u64,
    received: u64,
    /// Aberto enquanto faltam pedacos.
    file: Option<File>,
    /// Ja foi numa mensagem: cancelar nao apaga mais.
    used: bool,
    touched: Instant,
}

impl Upload {
    fn part(&self) -> PathBuf {
        part_path(&self.path)
    }

    fn done(&self) -> bool {
        self.file.is_none()
    }
}

/// Arquivos recebidos, por aparelho e id do envio. Sobrevive a quedas da conexao.
#[derive(Debug, Default)]
pub struct Uploads {
    items: HashMap<(String, String), Upload>,
}

impl Uploads {
    /// Guarda um pedaco em `dir` e devolve a resposta para o aparelho.
    pub fn receive(&mut self, dir: Option<&Path>, device: &str, chunk: Chunk) -> RemoteMessage {
        let id = chunk.upload_id.to_string();
        match self.store(dir, device, chunk) {
            Ok((received, done)) => RemoteMessage::UploadProgress {
                upload_id: id,
                received,
                done,
            },
            Err(code) => {
                self.cancel(device, &id);
                RemoteMessage::UploadFailed {
                    upload_id: id,
                    code: code.to_string(),
                }
            }
        }
    }

    fn store(
        &mut self,
        dir: Option<&Path>,
        device: &str,
        chunk: Chunk,
    ) -> Result<(u64, bool), &'static str> {
        let dir = dir.ok_or(upload_errors::DISK)?;
        let id = chunk.upload_id;
        if id.is_empty()
            || id.len() > 64
            || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        {
            return Err(upload_errors::INVALID);
        }
        self.drop_idle();
        let key = (device.to_string(), id.to_string());
        if !self.items.contains_key(&key) {
            if chunk.size == 0 || chunk.size > MAX_UPLOAD_BYTES {
                return Err(upload_errors::SIZE);
            }
            if chunk.offset != 0 || chunk.data.is_empty() {
                // O host reiniciou ou esqueceu este envio: comeca de novo.
                return Ok((0, false));
            }
            let mine = self.items.iter().filter(|((d, _), _)| d == device);
            if mine.filter(|(_, u)| !u.done()).count() >= MAX_PARTIAL {
                return Err(upload_errors::BUSY);
            }
            self.forget_oldest(device);
            let in_use: Vec<PathBuf> = self.items.values().map(Upload::part).collect();
            prune(dir, SystemTime::now(), chunk.size, &in_use);
            let (path, file) = create_file(dir, chunk.name).map_err(|_| upload_errors::DISK)?;
            self.items.insert(
                key.clone(),
                Upload {
                    path,
                    size: chunk.size,
                    received: 0,
                    file: Some(file),
                    used: false,
                    touched: Instant::now(),
                },
            );
        }
        let upload = self.items.get_mut(&key).ok_or(upload_errors::INVALID)?;
        if upload.size != chunk.size {
            return Err(upload_errors::INVALID);
        }
        upload.touched = Instant::now();
        let part = upload.part();
        let Some(file) = upload.file.as_mut() else {
            return Ok((upload.size, true));
        };
        if chunk.offset != upload.received || chunk.data.is_empty() {
            return Ok((upload.received, false));
        }
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(chunk.data)
            .map_err(|_| upload_errors::INVALID)?;
        if upload.received + bytes.len() as u64 > upload.size {
            return Err(upload_errors::INVALID);
        }
        file.write_all(&bytes).map_err(|_| upload_errors::DISK)?;
        upload.received += bytes.len() as u64;
        if upload.received < upload.size {
            return Ok((upload.received, false));
        }
        // Fechado antes de trocar o nome: o Windows nao renomeia um arquivo aberto.
        upload.file = None;
        fs::rename(part, &upload.path).map_err(|_| upload_errors::DISK)?;
        Ok((upload.size, true))
    }

    /// Esquece um envio; o arquivo sai do disco se nao foi usado numa mensagem.
    pub fn cancel(&mut self, device: &str, id: &str) {
        if let Some(upload) = self.items.remove(&(device.to_string(), id.to_string())) {
            discard(upload);
        }
    }

    /// Caminhos dos arquivos prontos `ids`, na ordem pedida, para ir numa mensagem. `None`
    /// quando falta algum.
    pub fn take(&mut self, device: &str, ids: &[String]) -> Option<Vec<PathBuf>> {
        let key = |id: &String| (device.to_string(), id.clone());
        let paths: Option<Vec<PathBuf>> = ids
            .iter()
            .map(|id| {
                let upload = self.items.get(&key(id))?;
                (upload.done() && upload.path.is_file()).then(|| upload.path.clone())
            })
            .collect();
        let paths = paths.filter(|p| !p.is_empty())?;
        for id in ids {
            if let Some(upload) = self.items.get_mut(&key(id)) {
                upload.used = true;
            }
        }
        Some(paths)
    }

    fn drop_idle(&mut self) {
        let idle: Vec<_> = self
            .items
            .iter()
            .filter(|(_, u)| !u.done() && u.touched.elapsed() > PARTIAL_IDLE)
            .map(|(key, _)| key.clone())
            .collect();
        for (device, id) in idle {
            self.cancel(&device, &id);
        }
    }

    fn forget_oldest(&mut self, device: &str) {
        let mut done: Vec<_> = self
            .items
            .iter()
            .filter(|((d, _), u)| d == device && u.done())
            .map(|(key, u)| (u.touched, key.clone()))
            .collect();
        done.sort();
        let extra = (done.len() + 1).saturating_sub(MAX_REMEMBERED);
        for (_, key) in done.into_iter().take(extra) {
            self.items.remove(&key);
        }
    }
}

fn discard(mut upload: Upload) {
    if upload.file.take().is_some() {
        let _ = fs::remove_file(upload.part());
    } else if !upload.used {
        let _ = fs::remove_file(&upload.path);
    }
}

fn part_path(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(PART_SUFFIX);
    path.with_file_name(name)
}

/// Cria `<data>-<hora>-<nome>` em `dir`, ainda com o sufixo de incompleto.
fn create_file(dir: &Path, name: &str) -> io::Result<(PathBuf, File)> {
    create_private_dir(dir)?;
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
    let name = safe_name(name);
    for n in 1..100 {
        let path = match n {
            1 => dir.join(format!("{stamp}-{name}")),
            _ => dir.join(format!("{stamp}-{n}-{name}")),
        };
        if path.exists() {
            continue;
        }
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        match options.open(part_path(&path)) {
            Ok(file) => return Ok((path, file)),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
            Err(err) => return Err(err),
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

fn create_private_dir(dir: &Path) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// O nome do celular reduzido a letras, numeros, `.`, `-` e `_`: sem pasta, sem espaco, sem nada
/// que um shell interprete.
fn safe_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let mut clean = String::new();
    for c in base.chars() {
        if c.is_alphanumeric() || matches!(c, '.' | '_') {
            clean.push(c);
        } else if !clean.ends_with('-') {
            clean.push('-');
        }
    }
    let clean = clean.trim_matches(['.', '-']);
    let (stem, ext) = match clean.rsplit_once('.') {
        Some((stem, ext)) if ext.chars().count() <= 10 => (stem, Some(ext)),
        _ => (clean, None),
    };
    let stem: String = stem.chars().take(60).collect();
    let stem = if stem.is_empty() { "arquivo" } else { &stem };
    match ext {
        Some(ext) => format!("{stem}.{ext}"),
        None => stem.to_string(),
    }
}

/// `true` para nomes criados por [`create_file`]: nada mais na pasta e apagado sozinho.
fn is_upload_name(name: &str) -> bool {
    let b = name.as_bytes();
    b.len() > 16
        && b[..15].iter().enumerate().all(|(i, c)| match i {
            8 => *c == b'-',
            _ => c.is_ascii_digit(),
        })
        && b[15] == b'-'
}

/// Tira da pasta o que venceu e, se `incoming` nao couber no limite, os mais antigos.
fn prune(dir: &Path, now: SystemTime, incoming: u64, in_use: &[PathBuf]) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(SystemTime, u64, PathBuf)> = entries
        .flatten()
        .filter(|e| e.file_name().to_str().is_some_and(is_upload_name))
        .filter_map(|e| {
            let meta = e.metadata().ok().filter(fs::Metadata::is_file)?;
            Some((meta.modified().ok()?, meta.len(), e.path()))
        })
        .filter(|(_, _, path)| !in_use.contains(path))
        .collect();
    files.sort();
    let mut total: u64 = incoming + files.iter().map(|(_, len, _)| len).sum::<u64>();
    for (modified, len, path) in files {
        let expired = now.duration_since(modified).is_ok_and(|age| age > KEEP);
        if (expired || total > MAX_FOLDER_BYTES) && fs::remove_file(&path).is_ok() {
            total -= len;
        }
    }
}

/// O que digitar na sessao: o texto e os caminhos, ja entre aspas.
///
/// Com `own_lines` cada caminho vai numa linha so dele: o Claude Code so anexa uma imagem colada
/// quando o caminho esta sozinho na linha. Num shell, ou num agente que nao distingue colar de
/// digitar, a quebra de linha enviaria pela metade.
pub fn typed_text(text: &str, quoted_paths: &[String], own_lines: bool) -> String {
    let separator = if own_lines { "\n" } else { " " };
    let text = text.trim_end();
    std::iter::once(text)
        .filter(|t| !t.is_empty())
        .chain(quoted_paths.iter().map(String::as_str))
        .collect::<Vec<_>>()
        .join(separator)
}

/// Troca por LF as quebras de linha de uma colagem, que o terminal manda como CR: o Claude Code
/// so procura caminhos de imagem em linhas separadas por LF.
pub fn keep_line_feeds(paste: &mut [u8]) {
    for byte in paste.iter_mut().filter(|byte| **byte == b'\r') {
        *byte = b'\n';
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            let id = orbit_core::SessionId::new_v4();
            Self(std::env::temp_dir().join(format!("orbit-uploads-{id}")))
        }

        fn names(&self) -> Vec<String> {
            let mut names: Vec<String> = fs::read_dir(&self.0)
                .map(|d| {
                    d.flatten()
                        .map(|e| e.file_name().to_string_lossy().into_owned())
                        .collect()
                })
                .unwrap_or_default();
            names.sort();
            names
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn b64(bytes: &[u8]) -> String {
        base64::engine::general_purpose::STANDARD.encode(bytes)
    }

    fn send(
        up: &mut Uploads,
        dir: &TempDir,
        id: &str,
        name: &str,
        all: &[u8],
        range: std::ops::Range<usize>,
    ) -> RemoteMessage {
        let data = b64(&all[range.clone()]);
        up.receive(
            Some(&dir.0),
            "phone",
            Chunk {
                upload_id: id,
                name,
                size: all.len() as u64,
                offset: range.start as u64,
                data: &data,
            },
        )
    }

    fn progress(id: &str, received: u64, done: bool) -> RemoteMessage {
        RemoteMessage::UploadProgress {
            upload_id: id.into(),
            received,
            done,
        }
    }

    fn failed(id: &str, code: &str) -> RemoteMessage {
        RemoteMessage::UploadFailed {
            upload_id: id.into(),
            code: code.into(),
        }
    }

    #[test]
    fn a_file_arrives_in_pieces_and_resumes_after_a_drop() {
        let (dir, mut up) = (TempDir::new(), Uploads::default());
        let all = b"0123456789";
        assert_eq!(
            send(&mut up, &dir, "a", "Erro 1.png", all, 0..4),
            progress("a", 4, false)
        );
        assert!(up.take("phone", &["a".into()]).is_none(), "ainda falta");
        // A resposta se perdeu: o mesmo pedaco de novo, e um que pula um trecho.
        assert_eq!(
            send(&mut up, &dir, "a", "Erro 1.png", all, 0..4),
            progress("a", 4, false)
        );
        assert_eq!(
            send(&mut up, &dir, "a", "Erro 1.png", all, 8..10),
            progress("a", 4, false)
        );
        // Pergunta de onde retomar.
        assert_eq!(
            send(&mut up, &dir, "a", "Erro 1.png", all, 0..0),
            progress("a", 4, false)
        );
        assert_eq!(
            send(&mut up, &dir, "a", "Erro 1.png", all, 4..10),
            progress("a", 10, true)
        );
        assert_eq!(
            send(&mut up, &dir, "a", "Erro 1.png", all, 4..10),
            progress("a", 10, true)
        );
        let paths = up.take("phone", &["a".into()]).expect("pronto");
        assert_eq!(fs::read(&paths[0]).unwrap(), all);
        assert!(paths[0].starts_with(&dir.0));
        assert!(paths[0].to_string_lossy().ends_with("-Erro-1.png"));
        assert_eq!(dir.names().len(), 1);
        assert!(up.take("other", &["a".into()]).is_none(), "outro aparelho");
        // Depois de usado, cancelar nao apaga.
        up.cancel("phone", "a");
        assert_eq!(dir.names().len(), 1);
    }

    #[test]
    fn a_host_that_forgot_the_file_asks_for_it_from_the_start() {
        let (dir, mut up) = (TempDir::new(), Uploads::default());
        assert_eq!(
            send(&mut up, &dir, "a", "x", b"0123456789", 4..8),
            progress("a", 0, false)
        );
        assert!(dir.names().is_empty());
    }

    #[test]
    fn bad_uploads_leave_nothing_behind() {
        let (dir, mut up) = (TempDir::new(), Uploads::default());
        let chunk = |id: &'static str, size, data: &'static str| Chunk {
            upload_id: id,
            name: "x",
            size,
            offset: 0,
            data,
        };
        for (chunk, code) in [
            (
                chunk("a", MAX_UPLOAD_BYTES + 1, "AAAA"),
                upload_errors::SIZE,
            ),
            (chunk("a", 0, "AAAA"), upload_errors::SIZE),
            (chunk("a", 2, "AAAA"), upload_errors::INVALID),
            (chunk("a", 9, "***"), upload_errors::INVALID),
            (chunk("../a", 9, "AAAA"), upload_errors::INVALID),
            (chunk("", 9, "AAAA"), upload_errors::INVALID),
        ] {
            let id = chunk.upload_id;
            assert_eq!(
                up.receive(Some(&dir.0), "phone", chunk),
                failed(id, code),
                "{chunk:?}"
            );
        }
        assert_eq!(
            up.receive(None, "phone", chunk("a", 3, "AAAA")),
            failed("a", upload_errors::DISK)
        );
        assert!(dir.names().is_empty());

        for n in 0..MAX_PARTIAL {
            send(&mut up, &dir, &n.to_string(), "x", b"0123", 0..1);
        }
        assert_eq!(
            send(&mut up, &dir, "one-more", "x", b"0123", 0..1),
            failed("one-more", upload_errors::BUSY)
        );
        for n in 0..MAX_PARTIAL {
            up.cancel("phone", &n.to_string());
        }
        assert!(dir.names().is_empty());
    }

    #[test]
    fn a_file_removed_before_sending_leaves_the_folder() {
        let (dir, mut up) = (TempDir::new(), Uploads::default());
        send(&mut up, &dir, "a", "x.txt", b"0123", 0..4);
        assert_eq!(dir.names().len(), 1);
        up.cancel("phone", "a");
        assert!(dir.names().is_empty());
    }

    #[test]
    fn names_never_leave_the_folder() {
        for (name, clean) in [
            ("../../etc/passwd", "passwd"),
            ("C:\\Windows\\system32\\a b.dll", "a-b.dll"),
            ("..", "arquivo"),
            ("", "arquivo"),
            (".env", "env"),
            (
                "foto 'da tela'; rm -rf $HOME.png",
                "foto-da-tela-rm-rf-HOME.png",
            ),
            ("Captura de tela à 1.PNG", "Captura-de-tela-à-1.PNG"),
            ("a\nb\u{1b}[31m.log", "a-b-31m.log"),
        ] {
            assert_eq!(safe_name(name), clean, "{name:?}");
        }
        assert_eq!(safe_name(&format!("{}.jpeg", "x".repeat(300))).len(), 65);
        let dir = TempDir::new();
        let (a, _f) = create_file(&dir.0, "../fora.png").unwrap();
        let (b, _g) = create_file(&dir.0, "../fora.png").unwrap();
        assert_ne!(a, b);
        assert_eq!(a.parent(), Some(dir.0.as_path()));
    }

    #[test]
    fn old_files_go_away_and_only_those_orbit_wrote() {
        let dir = TempDir::new();
        fs::create_dir_all(&dir.0).unwrap();
        for name in ["20260101-101010-a.png", "20260101-101010-b.part", "meu.txt"] {
            fs::write(dir.0.join(name), "x").unwrap();
        }
        prune(&dir.0, SystemTime::now(), 0, &[]);
        assert_eq!(dir.names().len(), 3);
        let later = SystemTime::now() + KEEP + Duration::from_secs(60);
        prune(&dir.0, later, 0, &[dir.0.join("20260101-101010-b.part")]);
        assert_eq!(dir.names(), ["20260101-101010-b.part", "meu.txt"]);
        // Sem espaco para o proximo: sai o que houver.
        prune(&dir.0, SystemTime::now(), MAX_FOLDER_BYTES, &[]);
        assert_eq!(dir.names(), ["meu.txt"]);
    }

    #[test]
    fn paths_go_on_their_own_lines_for_an_agent_and_on_one_for_a_shell() {
        let paths = ["'/a/1.png'".to_string(), "'/a/2.log'".to_string()];
        assert_eq!(
            typed_text("veja isto\n", &paths, true),
            "veja isto\n'/a/1.png'\n'/a/2.log'"
        );
        assert_eq!(typed_text("", &paths[..1], true), "'/a/1.png'");
        assert_eq!(
            typed_text("cat", &paths, false),
            "cat '/a/1.png' '/a/2.log'"
        );
        let mut paste = b"\x1b[200~veja\r'/a/1.png'\x1b[201~".to_vec();
        keep_line_feeds(&mut paste);
        assert_eq!(paste, b"\x1b[200~veja\n'/a/1.png'\x1b[201~");
    }
}
