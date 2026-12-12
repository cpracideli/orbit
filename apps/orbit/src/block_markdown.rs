//! Monta o texto Markdown de um bloco do terminal (para colar em Azure DevOps, Teams etc.)
//! e mascara segredos comuns antes de ele chegar à área de transferência.

use regex::{Captures, Regex};
use std::sync::OnceLock;

/// Substituto usado no lugar de cada segredo encontrado.
pub const MASK: &str = "••••";

/// Padrões de segredo: tipo de padrão => regex. Cada regex tem teste próprio.
struct Patterns {
    ado_pat: Regex,
    github_token: Regex,
    sk_key: Regex,
    google_key: Regex,
    bearer: Regex,
    password: Regex,
    url_credentials: Regex,
}

fn patterns() -> &'static Patterns {
    static P: OnceLock<Patterns> = OnceLock::new();
    P.get_or_init(|| Patterns {
        // PAT do Azure DevOps: 52 caracteres base32 (a-z, 2-7).
        ado_pat: Regex::new(r"\b[a-z2-7]{52}\b").expect("ado_pat"),
        // ghp_ / gho_ / ghu_ / ghs_ / ghr_ seguidos de 36+ caracteres.
        github_token: Regex::new(r"\bgh[pousr]_[A-Za-z0-9]{36,255}").expect("github_token"),
        // OpenAI / Anthropic: sk-..., sk-proj-..., sk-ant-...
        sk_key: Regex::new(r"\bsk-[A-Za-z0-9_-]{20,}").expect("sk_key"),
        // Chave de API do Google.
        google_key: Regex::new(r"\bAIza[0-9A-Za-z_-]{35}").expect("google_key"),
        bearer: Regex::new(r"(?i)\b(bearer\s+)([A-Za-z0-9._~+/=-]{12,})").expect("bearer"),
        // password=..., --password=..., Password=...; (connection string). Exige "=".
        password: Regex::new(
            r#"(?i)\b(password|passwd|pwd)(\s*=\s*)("[^"]*"|'[^']*'|[^\s"';&|]+)"#,
        )
        .expect("password"),
        // postgres://user:senha@host, mysql://, mongodb://, mongodb+srv://, redis://, amqp://.
        url_credentials: Regex::new(
            r"(?i)\b((?:postgres(?:ql)?|mysql|mongodb(?:\+srv)?|redis|amqp)://[^\s:/@]+:)([^\s@/]+)(@)",
        )
        .expect("url_credentials"),
    })
}

/// Mascara segredos em `text`. Devolve o texto novo e quantos segredos foram trocados.
pub fn mask_secrets(text: &str) -> (String, usize) {
    let p = patterns();
    let mut count = 0usize;
    let mut out = text.to_string();

    // Credenciais em URL e em "password=" primeiro: são mais específicas que os tokens soltos.
    out = p
        .url_credentials
        .replace_all(&out, |c: &Captures| {
            count += 1;
            format!("{}{MASK}{}", &c[1], &c[3])
        })
        .into_owned();
    out = p
        .password
        .replace_all(&out, |c: &Captures| {
            if &c[3] == MASK {
                return c[0].to_string();
            }
            count += 1;
            format!("{}{}{MASK}", &c[1], &c[2])
        })
        .into_owned();
    out = p
        .bearer
        .replace_all(&out, |c: &Captures| {
            let token = &c[2];
            // "Bearer authentication" é prosa, não token: exige dígito ou separador no valor.
            if token.chars().all(|ch| ch.is_ascii_alphabetic()) {
                return c[0].to_string();
            }
            count += 1;
            format!("{}{MASK}", &c[1])
        })
        .into_owned();
    for re in [&p.github_token, &p.sk_key, &p.google_key, &p.ado_pat] {
        out = re
            .replace_all(&out, |_: &Captures| {
                count += 1;
                MASK.to_string()
            })
            .into_owned();
    }
    (out, count)
}

/// Maior sequência de crases consecutivas em `text`.
fn longest_backtick_run(text: &str) -> usize {
    let mut best = 0;
    let mut cur = 0;
    for ch in text.chars() {
        if ch == '`' {
            cur += 1;
            best = best.max(cur);
        } else {
            cur = 0;
        }
    }
    best
}

/// Markdown de um bloco: legenda em uma linha (cwd, duração, saída) e cerca ```console
/// com o comando e a saída. A cerca é sempre maior que qualquer sequência de crases no conteúdo.
/// Com `mask`, segredos são mascarados; devolve também quantos foram trocados.
pub fn block_markdown(
    command: &str,
    cwd: Option<&str>,
    duration: &str,
    exit_code: Option<i32>,
    output: &str,
    mask: bool,
) -> (String, usize) {
    let (mut command, mut output, mut cwd) = (
        command.trim_end().to_string(),
        output.trim_end().to_string(),
        cwd.map(|c| c.replace(['\r', '\n'], " ")),
    );
    let mut masked = 0;
    if mask {
        let (c, n1) = mask_secrets(&command);
        let (o, n2) = mask_secrets(&output);
        command = c;
        output = o;
        masked = n1 + n2;
        if let Some(dir) = cwd.as_mut() {
            let (d, n3) = mask_secrets(dir);
            *dir = d;
            masked += n3;
        }
    }

    let mut caption: Vec<String> = Vec::new();
    if let Some(dir) = cwd.filter(|d| !d.trim().is_empty()) {
        caption.push(format!("cwd: {}", dir.trim()));
    }
    if !duration.trim().is_empty() {
        caption.push(format!("duração: {}", duration.trim()));
    }
    if let Some(code) = exit_code {
        caption.push(format!("saída: {code}"));
    }

    let mut body = format!("$ {command}");
    if !output.is_empty() {
        body.push('\n');
        body.push_str(&output);
    }
    let fence = "`".repeat((longest_backtick_run(&body) + 1).max(3));

    let mut md = String::new();
    if !caption.is_empty() {
        md.push_str(&caption.join(" | "));
        md.push_str("\n\n");
    }
    md.push_str(&format!("{fence}console\n{body}\n{fence}\n"));
    (md, masked)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn masked(s: &str) -> String {
        mask_secrets(s).0
    }

    #[test]
    fn ado_pat_masks_52_char_base32() {
        let pat = "a2b3c4d5e6f7a2b3c4d5e6f7a2b3c4d5e6f7a2b3c4d5e6f7a2b3";
        assert_eq!(pat.len(), 52);
        assert_eq!(masked(&format!("pat={pat}")), format!("pat={MASK}"));
        // 51 e 53 caracteres não casam; palavra longa de prosa também não.
        assert_eq!(masked(&pat[..51]), pat[..51]);
        assert_eq!(masked(&format!("{pat}a")), format!("{pat}a"));
        assert_eq!(
            masked("hello world and other plain words"),
            "hello world and other plain words"
        );
    }

    #[test]
    fn github_tokens_all_prefixes() {
        for prefix in ["ghp", "gho", "ghu", "ghs", "ghr"] {
            let t = format!("{prefix}_abcdefghijklmnopqrstuvwxyz0123456789");
            assert_eq!(masked(&format!("token={t}")), format!("token={MASK}"));
        }
        // Curto demais ou prefixo desconhecido: fica como está.
        assert_eq!(masked("ghp_curto"), "ghp_curto");
        assert_eq!(
            masked("ghx_abcdefghijklmnopqrstuvwxyz0123456789"),
            "ghx_abcdefghijklmnopqrstuvwxyz0123456789"
        );
    }

    #[test]
    fn sk_keys_match_but_not_inside_words() {
        assert_eq!(
            masked("key sk-abcdefghijklmnopqrstuvwx"),
            format!("key {MASK}")
        );
        assert_eq!(masked("sk-ant-api03-abcdefghijklmnop_qrstuv"), MASK);
        assert_eq!(masked("sk-proj-abcdefghijklmnopqrstuvwxyz"), MASK);
        // Meio de palavra e valores curtos.
        assert_eq!(
            masked("disk-abcdefghijklmnopqrstuvwxyz"),
            "disk-abcdefghijklmnopqrstuvwxyz"
        );
        assert_eq!(
            masked("task-abcdefghijklmnopqrstuvwxyz"),
            "task-abcdefghijklmnopqrstuvwxyz"
        );
        assert_eq!(masked("sk-short"), "sk-short");
    }

    #[test]
    fn google_keys() {
        let key = "AIzaSyA-1234567890abcdefghijklmnopqrstu";
        assert_eq!(key.len(), 39);
        assert_eq!(masked(&format!("key={key}")), format!("key={MASK}"));
        assert_eq!(masked("AIzaShort"), "AIzaShort");
        assert_eq!(
            masked("xAIzaSyA-1234567890abcdefghijklmnopqrstu"),
            "xAIzaSyA-1234567890abcdefghijklmnopqrstu"
        );
    }

    #[test]
    fn bearer_tokens() {
        assert_eq!(
            masked("Authorization: Bearer eyJhbGciOi.abc123.def456"),
            format!("Authorization: Bearer {MASK}")
        );
        assert_eq!(
            masked("curl -H 'bearer abcd1234efgh5678'"),
            format!("curl -H 'bearer {MASK}'")
        );
        // Prosa e valores curtos.
        assert_eq!(
            masked("Bearer authentication is used"),
            "Bearer authentication is used"
        );
        assert_eq!(masked("Bearer abc"), "Bearer abc");
    }

    #[test]
    fn password_assignments() {
        assert_eq!(masked("password=hunter2"), format!("password={MASK}"));
        assert_eq!(
            masked("mysql --password=hunter2 -u root"),
            format!("mysql --password={MASK} -u root")
        );
        assert_eq!(masked("PASSWORD = \"a b c\""), format!("PASSWORD = {MASK}"));
        assert_eq!(masked("pwd='x y'"), format!("pwd={MASK}"));
        // Sem "=": prosa, prompt ou nome de campo.
        assert_eq!(masked("password"), "password");
        assert_eq!(masked("Enter password: "), "Enter password: ");
        assert_eq!(masked("passwordless login"), "passwordless login");
    }

    #[test]
    fn connection_strings() {
        assert_eq!(
            masked("Server=db;Database=app;User Id=sa;Password=S3cret!;Encrypt=true"),
            format!("Server=db;Database=app;User Id=sa;Password={MASK};Encrypt=true")
        );
        assert_eq!(
            masked("postgres://admin:s3cr3t@db.local:5432/app"),
            format!("postgres://admin:{MASK}@db.local:5432/app")
        );
        for scheme in [
            "postgresql",
            "mysql",
            "mongodb",
            "mongodb+srv",
            "redis",
            "amqp",
        ] {
            assert_eq!(
                masked(&format!("{scheme}://u:pw@h/db")),
                format!("{scheme}://u:{MASK}@h/db")
            );
        }
        // Sem credenciais: não muda.
        assert_eq!(
            masked("postgres://db.local:5432/app"),
            "postgres://db.local:5432/app"
        );
        assert_eq!(masked("mongodb://user@host/db"), "mongodb://user@host/db");
    }

    #[test]
    fn mask_counts_replacements() {
        let (text, n) = mask_secrets("a ghp_abcdefghijklmnopqrstuvwxyz0123456789 b password=x");
        assert_eq!(n, 2);
        assert!(!text.contains("ghp_") && !text.contains("=x"));
    }

    #[test]
    fn markdown_with_caption_and_fence() {
        let (md, n) = block_markdown(
            "echo token=ghp_abcdefghijklmnopqrstuvwxyz0123456789",
            Some("/home/u/proj"),
            "12ms",
            Some(0),
            "token=ghp_abcdefghijklmnopqrstuvwxyz0123456789\n",
            true,
        );
        assert_eq!(n, 2);
        assert_eq!(
            md,
            "cwd: /home/u/proj | duração: 12ms | saída: 0\n\n```console\n$ echo token=••••\ntoken=••••\n```\n"
        );
    }

    #[test]
    fn markdown_without_masking_keeps_secret() {
        let (md, n) = block_markdown(
            "echo ghp_abcdefghijklmnopqrstuvwxyz0123456789",
            None,
            "",
            None,
            "",
            false,
        );
        assert_eq!(n, 0);
        assert!(md.contains("ghp_abcdefghijklmnopqrstuvwxyz0123456789"));
    }

    #[test]
    fn markdown_with_empty_output_is_valid() {
        let (md, _) = block_markdown("true", Some("/tmp"), "1ms", Some(0), "", true);
        assert_eq!(
            md,
            "cwd: /tmp | duração: 1ms | saída: 0\n\n```console\n$ true\n```\n"
        );
        let (md, _) = block_markdown("true", None, "", None, "", true);
        assert_eq!(md, "```console\n$ true\n```\n");
    }

    #[test]
    fn markdown_fence_outgrows_backticks_in_output() {
        let (md, _) = block_markdown(
            "cat README.md",
            None,
            "",
            None,
            "```rust\nfn main() {}\n```\n",
            true,
        );
        assert!(md.starts_with("````console\n"));
        assert!(md.ends_with("\n````\n"));
        let (md, _) = block_markdown("x", None, "", None, "`````` six", true);
        assert!(md.starts_with("```````console\n"));
    }

    #[test]
    fn markdown_cwd_newlines_do_not_break_caption() {
        let (md, _) = block_markdown("ls", Some("/a\n/b"), "", Some(1), "", true);
        assert_eq!(md.lines().next(), Some("cwd: /a /b | saída: 1"));
    }
}
