//! Voz nas abas de agente, no terminal e no compositor.
//!
//! Nas CLIs com recurso de voz nativo, o Orbit aciona a própria CLI digitando o comando ou a
//! tecla esperada:
//! - Claude Code: `/voice` liga o ditado (a fala vira texto no prompt; a resposta é em texto).
//!   No modo `hold`, segurar Espaço grava; no modo `tap`, um toque começa e outro envia.
//! - Codex CLI: `/voice` liga e desliga a conversa de voz (ele responde falando).
//! - Antigravity (`agy`): F6 liga e desliga o modo de voz (conversa); F5 é o ditado.
//!
//! Para qualquer outra aba (terminal puro, Gemini, Copilot, OpenCode) e para o compositor
//! (`Ctrl+Shift+I`), o Orbit aceita um comando externo configurado pelo usuário em `config.toml`
//! (`voice_dictation_command`) que grava e imprime a transcrição no `stdout` — colada de forma
//! segura (bracketed paste, sem Enter automático). No Windows, sem comando configurado, oferece
//! fallback para o Voice Typing nativo (`Win+H`).

use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use orbit_core::{AgentKind, SessionId};

use crate::i18n::{tr, trf};

/// Tempo máximo de uma captura de ditado externo antes de encerrar o processo.
pub const DICTATION_TIMEOUT: Duration = Duration::from_secs(60);
/// Limite de bytes lidos da saída do comando de ditado (evita consumo excessivo de memória).
pub const MAX_DICTATION_BYTES: usize = 16 * 1024;
const MAX_STDERR_BYTES: usize = 2 * 1024;

/// Onde inserir o texto transcrito pelo ditado unificado.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DictationTarget {
    /// Compositor (`Ctrl+Shift+I`) aberto para uma sessão (preserva quebras de linha).
    Composer(SessionId),
    /// Prompt da aba de terminal/agente (linha única, colada sem Enter automático).
    Terminal(SessionId),
}

impl DictationTarget {
    pub fn session_id(self) -> SessionId {
        match self {
            Self::Composer(sid) | Self::Terminal(sid) => sid,
        }
    }

    pub fn single_line(self) -> bool {
        matches!(self, Self::Terminal(_))
    }
}

/// O que a voz do agente faz.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VoiceKind {
    /// A fala vira texto no prompt; o agente responde em texto.
    Dictation,
    /// Conversa falada: o agente responde em voz.
    Conversation,
}

/// Recurso de voz da CLI, ou `None` quando ela não tem.
pub fn voice_kind(agent: AgentKind) -> Option<VoiceKind> {
    match agent {
        AgentKind::Claude => Some(VoiceKind::Dictation),
        AgentKind::Codex | AgentKind::Agy => Some(VoiceKind::Conversation),
        AgentKind::Gemini | AgentKind::Copilot | AgentKind::OpenCode => None,
    }
}

/// Estado do ditado do Claude Code em `settings.json` (`"voice": {"enabled", "mode"}`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClaudeVoiceMode {
    /// Desligado ou nunca configurado.
    Off,
    /// Segurar a tecla grava (padrão do Claude Code).
    Hold,
    /// Um toque começa, outro envia.
    Tap,
}

/// Lê o modo do ditado no texto de `settings.json`. Arquivo inválido conta como desligado.
pub fn claude_mode_from_settings(json: &str) -> ClaudeVoiceMode {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(json) else {
        return ClaudeVoiceMode::Off;
    };
    let Some(voice) = value.get("voice") else {
        return ClaudeVoiceMode::Off;
    };
    if voice.get("enabled").and_then(|v| v.as_bool()) != Some(true) {
        return ClaudeVoiceMode::Off;
    }
    match voice.get("mode").and_then(|v| v.as_str()) {
        Some("tap") => ClaudeVoiceMode::Tap,
        _ => ClaudeVoiceMode::Hold,
    }
}

/// Modo do ditado do Claude Code lido da pasta de configuração dele (`~/.claude`).
pub fn claude_mode(config_dir: &Path) -> ClaudeVoiceMode {
    std::fs::read_to_string(config_dir.join("settings.json"))
        .map(|json| claude_mode_from_settings(&json))
        .unwrap_or(ClaudeVoiceMode::Off)
}

/// O que o Orbit faz quando a voz é acionada.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VoiceAction {
    /// Escreve estes bytes no terminal do agente.
    Send(Vec<u8>),
    /// Repete Espaço enquanto o botão estiver pressionado (modo `hold` do Claude Code, que
    /// reconhece a tecla segurada pela repetição).
    HoldSpace,
}

/// Comando que liga o ditado do Claude Code no modo de segurar.
pub const CLAUDE_ENABLE: &[u8] = b"/voice hold\r";
/// F6 no Antigravity: modo de voz (conversa).
pub const AGY_VOICE_KEY: &[u8] = b"\x1b[17~";
/// F5 no Antigravity: ditado.
pub const AGY_DICTATE_KEY: &[u8] = b"\x1b[15~";
/// Intervalo entre os Espaços repetidos ao segurar o botão (parecido com a repetição do teclado).
pub const HOLD_REPEAT_MS: u64 = 35;
/// O Claude Code encerra o ditado em 10 minutos; a repetição para junto.
const HOLD_MAX: Duration = Duration::from_secs(600);

/// Repete o Espaço no PTY enquanto o botão estiver pressionado, numa thread própria para o ritmo
/// não depender de quanto a tela leva para redesenhar. Para quando `stop` liga, quando a aba
/// fecha (a escrita falha) ou depois de 10 minutos.
pub fn spawn_hold_repeat(writer: orbit_pty::PtyWriter, stop: Arc<AtomicBool>) {
    let started = Instant::now();
    let spawned = std::thread::Builder::new()
        .name("orbit-voice-hold".into())
        .spawn(move || loop {
            std::thread::sleep(Duration::from_millis(HOLD_REPEAT_MS));
            if stop.load(Ordering::Relaxed) || started.elapsed() > HOLD_MAX {
                break;
            }
            if writer.write_bytes(b" ").is_err() {
                break;
            }
        });
    if let Err(err) = spawned {
        eprintln!("orbit: não deu para repetir o Espaço da voz: {err}");
    }
}

/// Ação de voz para um clique ou pressão no botão do microfone.
pub fn action(agent: AgentKind, claude: ClaudeVoiceMode) -> Option<VoiceAction> {
    match agent {
        AgentKind::Claude => Some(match claude {
            ClaudeVoiceMode::Off => VoiceAction::Send(CLAUDE_ENABLE.to_vec()),
            ClaudeVoiceMode::Hold => VoiceAction::HoldSpace,
            ClaudeVoiceMode::Tap => VoiceAction::Send(b" ".to_vec()),
        }),
        AgentKind::Codex => Some(VoiceAction::Send(b"/voice\r".to_vec())),
        AgentKind::Agy => Some(VoiceAction::Send(AGY_VOICE_KEY.to_vec())),
        AgentKind::Gemini | AgentKind::Copilot | AgentKind::OpenCode => None,
    }
}

/// Ação do atalho de teclado. No modo `hold` do Claude, cada repetição da tecla vira um Espaço,
/// então segurar o atalho funciona como segurar Espaço.
pub fn shortcut_action(agent: AgentKind, claude: ClaudeVoiceMode) -> Option<Vec<u8>> {
    match action(agent, claude)? {
        VoiceAction::Send(bytes) => Some(bytes),
        VoiceAction::HoldSpace => Some(b" ".to_vec()),
    }
}

/// O rodapé do Claude Code mostra que o ditado está gravando (`keep holding…`, `listening…`,
/// `● REC · tap to send`). `lines` são as últimas linhas visíveis da aba.
pub fn claude_is_recording<S: AsRef<str>>(lines: &[S]) -> bool {
    lines.iter().any(|line| {
        let line = line.as_ref();
        line.contains("listening…")
            || line.contains("keep holding…")
            || line.contains("REC · tap to send")
    })
}

/// Remove sequências de escape ANSI (CSI/OSC) e caracteres de controle perigosos da saída do
/// comando de ditado.
///
/// Quando `single_line` é `true` (cola direta no terminal), todas as quebras de linha e
/// espaçamentos consecutivos viram espaço único para nunca disparar Enter no shell por engano.
/// Quando `single_line` é `false` (compositor), preserva `\n` entre linhas.
pub fn sanitize_dictation_output(raw: &str, single_line: bool) -> String {
    let stripped = strip_ansi_sequences(raw);
    if single_line {
        let mut out = String::with_capacity(stripped.len());
        let mut pending_space = false;
        for ch in stripped.chars() {
            if ch == '\n' || ch == '\r' || ch == '\t' || ch.is_whitespace() {
                if !out.is_empty() {
                    pending_space = true;
                }
                continue;
            }
            if ch.is_control() {
                continue;
            }
            if pending_space {
                out.push(' ');
                pending_space = false;
            }
            out.push(ch);
        }
        out
    } else {
        let normalized = stripped.replace("\r\n", "\n").replace('\r', "\n");
        let cleaned: String = normalized
            .chars()
            .filter(|&c| c == '\n' || c == '\t' || !c.is_control())
            .collect();
        cleaned.trim().to_string()
    }
}

/// Remove sequências ANSI CSI (`ESC [ ... final`), OSC (`ESC ] ... BEL/ST`) e escapes simples.
fn strip_ansi_sequences(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '\x1b' {
            out.push(ch);
            continue;
        }
        match chars.peek().copied() {
            Some('[') => {
                chars.next();
                for c in chars.by_ref() {
                    if ('@'..='~').contains(&c) {
                        break;
                    }
                }
            }
            Some(']') => {
                chars.next();
                let mut prev_esc = false;
                for c in chars.by_ref() {
                    if c == '\x07' || (prev_esc && c == '\\') {
                        break;
                    }
                    prev_esc = c == '\x1b';
                }
            }
            Some(_) => {
                chars.next();
            }
            None => {}
        }
    }
    out
}

/// Resultado de uma captura de ditado externo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DictationOutcome {
    /// Texto transcrito (já sanitizado e não vazio).
    Text(String),
    /// Cancelada pelo usuário.
    Cancelled,
    /// Comando terminou sem texto.
    Empty,
    /// Erro de execução ou timeout.
    Error(String),
}

fn read_capped<R: Read>(mut reader: R, limit: usize) -> Vec<u8> {
    let mut buf = Vec::new();
    let _ = (&mut reader).take((limit + 1) as u64).read_to_end(&mut buf);
    // Drena o restante para o processo filho não travar por pipe cheio.
    let mut sink = [0u8; 512];
    while reader.read(&mut sink).unwrap_or(0) > 0 {}
    if buf.len() > limit {
        buf.truncate(limit);
    }
    buf
}

/// Executa o comando local de ditado configurado pelo usuário, respeitando cancelamento e
/// timeout, e devolve o texto sanitizado.
pub fn run_dictation_command(
    command: &str,
    cancel: Arc<AtomicBool>,
    timeout: Duration,
    single_line: bool,
) -> DictationOutcome {
    let trimmed = command.trim();
    if trimmed.is_empty() {
        return DictationOutcome::Error(
            tr("Configure um comando de ditado em Configurações > Terminal.").to_string(),
        );
    }
    if cancel.load(Ordering::Relaxed) {
        return DictationOutcome::Cancelled;
    }

    #[cfg(windows)]
    let mut cmd = {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let mut c = Command::new("cmd");
        c.args(["/C", trimmed]).creation_flags(CREATE_NO_WINDOW);
        c
    };
    #[cfg(not(windows))]
    let mut cmd = {
        let mut c = Command::new("sh");
        c.args(["-c", trimmed]);
        c
    };

    let mut child = match cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(child) => child,
        Err(err) => {
            return DictationOutcome::Error(trf(
                "Não foi possível iniciar o comando de ditado: {err}",
                &[("err", &err)],
            ));
        }
    };

    let stdout_handle = child
        .stdout
        .take()
        .map(|out| std::thread::spawn(move || read_capped(out, MAX_DICTATION_BYTES)));
    let stderr_handle = child
        .stderr
        .take()
        .map(|err| std::thread::spawn(move || read_capped(err, MAX_STDERR_BYTES)));

    let started = Instant::now();
    let status = loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            if let Some(h) = stdout_handle {
                let _ = h.join();
            }
            if let Some(h) = stderr_handle {
                let _ = h.join();
            }
            return DictationOutcome::Cancelled;
        }
        if started.elapsed() >= timeout {
            let _ = child.kill();
            let _ = child.wait();
            if let Some(h) = stdout_handle {
                let _ = h.join();
            }
            if let Some(h) = stderr_handle {
                let _ = h.join();
            }
            return DictationOutcome::Error(
                tr("Tempo limite do comando de ditado excedido.").into(),
            );
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => std::thread::sleep(Duration::from_millis(40)),
            Err(err) => {
                let _ = child.kill();
                let _ = child.wait();
                return DictationOutcome::Error(trf(
                    "Erro ao aguardar o comando de ditado: {err}",
                    &[("err", &err)],
                ));
            }
        }
    };

    let stdout_bytes = stdout_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();
    let stderr_bytes = stderr_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();

    if !status.success() {
        let stderr_text = sanitize_dictation_output(&String::from_utf8_lossy(&stderr_bytes), true);
        let msg = if stderr_text.is_empty() {
            trf(
                "Comando de ditado falhou (código {code}).",
                &[("code", &status.code().unwrap_or(-1))],
            )
        } else {
            let short: String = stderr_text.chars().take(140).collect();
            trf("Comando de ditado falhou: {err}", &[("err", &short)])
        };
        return DictationOutcome::Error(msg);
    }

    let raw = String::from_utf8_lossy(&stdout_bytes);
    let text = sanitize_dictation_output(&raw, single_line);
    if text.is_empty() {
        DictationOutcome::Empty
    } else {
        DictationOutcome::Text(text)
    }
}

/// No Windows, aciona o Voice Typing nativo (`Win+H`) quando nenhum comando externo de ditado
/// está configurado. Nos outros sistemas, orienta configurar `voice_dictation_command`.
pub fn trigger_windows_voice_typing() -> Result<(), String> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
            SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, VK_H, VK_LWIN,
        };
        let make_key = |vk: u16, up: bool| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: 0,
                    dwFlags: if up { KEYEVENTF_KEYUP } else { 0 },
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        };
        let inputs = [
            make_key(VK_LWIN, false),
            make_key(VK_H, false),
            make_key(VK_H, true),
            make_key(VK_LWIN, true),
        ];
        // SAFETY: `inputs` é um array contíguo válido de `INPUT` com tamanho exato.
        let sent = unsafe {
            SendInput(
                inputs.len() as u32,
                inputs.as_ptr(),
                std::mem::size_of::<INPUT>() as i32,
            )
        };
        if sent == inputs.len() as u32 {
            Ok(())
        } else {
            Err(tr("Não foi possível acionar o ditado do Windows (Win+H).").to_string())
        }
    }
    #[cfg(not(windows))]
    {
        Err(tr("Configure um comando de ditado em Configurações > Terminal.").to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_agents_with_voice_get_a_kind() {
        assert_eq!(voice_kind(AgentKind::Claude), Some(VoiceKind::Dictation));
        assert_eq!(voice_kind(AgentKind::Codex), Some(VoiceKind::Conversation));
        assert_eq!(voice_kind(AgentKind::Agy), Some(VoiceKind::Conversation));
        assert_eq!(voice_kind(AgentKind::Gemini), None);
    }

    #[test]
    fn reads_claude_voice_settings() {
        assert_eq!(claude_mode_from_settings("{}"), ClaudeVoiceMode::Off);
        assert_eq!(claude_mode_from_settings("not json"), ClaudeVoiceMode::Off);
        assert_eq!(
            claude_mode_from_settings(r#"{"voice":{"enabled":false,"mode":"tap"}}"#),
            ClaudeVoiceMode::Off
        );
        assert_eq!(
            claude_mode_from_settings(r#"{"voice":{"enabled":true}}"#),
            ClaudeVoiceMode::Hold
        );
        assert_eq!(
            claude_mode_from_settings(r#"{"voice":{"enabled":true,"mode":"tap"}}"#),
            ClaudeVoiceMode::Tap
        );
    }

    #[test]
    fn claude_settings_file_missing_is_off() {
        let dir = std::env::temp_dir().join(format!("orbit-voice-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        assert_eq!(claude_mode(&dir), ClaudeVoiceMode::Off);
        std::fs::write(
            dir.join("settings.json"),
            r#"{"model":"x","voice":{"enabled":true,"mode":"hold"}}"#,
        )
        .unwrap();
        assert_eq!(claude_mode(&dir), ClaudeVoiceMode::Hold);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn actions_follow_each_cli() {
        assert_eq!(
            action(AgentKind::Claude, ClaudeVoiceMode::Off),
            Some(VoiceAction::Send(b"/voice hold\r".to_vec()))
        );
        assert_eq!(
            action(AgentKind::Claude, ClaudeVoiceMode::Hold),
            Some(VoiceAction::HoldSpace)
        );
        assert_eq!(
            action(AgentKind::Claude, ClaudeVoiceMode::Tap),
            Some(VoiceAction::Send(b" ".to_vec()))
        );
        assert_eq!(
            action(AgentKind::Codex, ClaudeVoiceMode::Off),
            Some(VoiceAction::Send(b"/voice\r".to_vec()))
        );
        assert_eq!(
            action(AgentKind::Agy, ClaudeVoiceMode::Off),
            Some(VoiceAction::Send(b"\x1b[17~".to_vec()))
        );
        assert_eq!(action(AgentKind::Gemini, ClaudeVoiceMode::Hold), None);
        assert_eq!(
            shortcut_action(AgentKind::Claude, ClaudeVoiceMode::Hold),
            Some(b" ".to_vec())
        );
    }

    #[test]
    fn detects_claude_recording_footer() {
        assert!(claude_is_recording(&["  listening…"]));
        assert!(claude_is_recording(&["", "● REC · tap to send"]));
        assert!(claude_is_recording(&["keep holding…"]));
        assert!(!claude_is_recording(&["> refactor the auth middleware"]));
    }

    #[test]
    fn sanitize_dictation_strips_ansi_and_controls_for_terminal() {
        let raw = "\x1b[32m  git status\r\nrm -rf / \x07\x1b]0;title\x07 \x00  ";
        assert_eq!(sanitize_dictation_output(raw, true), "git status rm -rf /");
        assert!(!sanitize_dictation_output(raw, true).contains('\n'));
        assert!(!sanitize_dictation_output(raw, true).contains('\r'));
        assert!(!sanitize_dictation_output(raw, true).contains('\x1b'));
    }

    #[test]
    fn sanitize_dictation_preserves_newlines_for_composer() {
        let raw = "  primeira linha\r\n\x1b[1msegunda\x1b[0m linha\x00  ";
        assert_eq!(
            sanitize_dictation_output(raw, false),
            "primeira linha\nsegunda linha"
        );
    }

    #[test]
    fn run_dictation_command_captures_and_sanitizes_stdout() {
        let cancel = Arc::new(AtomicBool::new(false));
        let outcome = run_dictation_command(
            "printf '  olá mundo\\nsegunda linha  '",
            cancel,
            Duration::from_secs(5),
            true,
        );
        assert_eq!(
            outcome,
            DictationOutcome::Text("olá mundo segunda linha".to_string())
        );
    }

    #[test]
    fn run_dictation_command_handles_cancel_and_timeout() {
        let cancel = Arc::new(AtomicBool::new(true));
        assert_eq!(
            run_dictation_command("echo oi", cancel, Duration::from_secs(5), true),
            DictationOutcome::Cancelled
        );

        #[cfg(not(windows))]
        {
            let cancel = Arc::new(AtomicBool::new(false));
            let outcome =
                run_dictation_command("sleep 2", cancel, Duration::from_millis(120), true);
            assert!(matches!(outcome, DictationOutcome::Error(_)));
        }
    }

    #[test]
    fn run_dictation_command_handles_empty_and_failure() {
        let cancel = Arc::new(AtomicBool::new(false));
        assert_eq!(
            run_dictation_command(
                "printf '   \\n'",
                cancel.clone(),
                Duration::from_secs(5),
                true
            ),
            DictationOutcome::Empty
        );
        #[cfg(not(windows))]
        {
            let outcome = run_dictation_command("exit 3", cancel, Duration::from_secs(5), true);
            assert!(matches!(outcome, DictationOutcome::Error(_)));
        }
    }
}
