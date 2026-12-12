//! Monta o texto Markdown de um bloco do terminal (para colar em Azure DevOps, Teams etc.)
//! e mascara segredos comuns antes de ele chegar à área de transferência.

use regex::{Captures, Regex};
use std::sync::OnceLock;

/// Substituto usado no lugar de cada segredo encontrado.
pub const MASK: &str = "••••";

/// Padrões de segredo: tipo de padrão => regex. Cada regex tem teste próprio.
struct Patterns {
    alnum_run: Regex,
    github_token: Regex,
    sk_key: Regex,
    google_key: Regex,
    bearer: Regex,
    password: Regex,
    url_credentials: Regex,
    url_userinfo_token: Regex,
}

fn patterns() -> &'static Patterns {
    static P: OnceLock<Patterns> = OnceLock::new();
    P.get_or_init(|| Patterns {
        // Sequências alfanuméricas; `mask_ado_pats` decide se são PAT do Azure DevOps.
        alnum_run: Regex::new(r"[A-Za-z0-9]+").expect("alnum_run"),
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
        // postgres://user:senha@host, mysql://, mongodb://, mongodb+srv://, redis://, amqp://, http(s)://.
        url_credentials: Regex::new(
            r"(?i)\b((?:postgres(?:ql)?|mysql|mongodb(?:\+srv)?|redis|amqp|https?)://[^\s:/@]+:)([^\s@/]+)(@)",
        )
        .expect("url_credentials"),
        // esquema://<token>@host (sem ":"): ex. PAT do Azure DevOps no lugar do usuário.
        url_userinfo_token: Regex::new(
            r"(?i)\b((?:postgres(?:ql)?|mysql|mongodb(?:\+srv)?|redis|amqp|https?)://)([^\s:/@]+)(@)",
        )
        .expect("url_userinfo_token"),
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
    // `esquema://token@host`: só mascara se o valor parecer credencial (ver `looks_like_credential`).
    out = p
        .url_userinfo_token
        .replace_all(&out, |c: &Captures| {
            if !looks_like_credential(&c[2]) {
                return c[0].to_string();
            }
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
    for re in [&p.github_token, &p.sk_key, &p.google_key] {
        out = re
            .replace_all(&out, |_: &Captures| {
                count += 1;
                MASK.to_string()
            })
            .into_owned();
    }
    let (out, n) = mask_ado_pats(&out);
    (out, count + n)
}

/// Regra para o valor antes do `@` em `esquema://valor@host`: é credencial se tiver 20+ caracteres
/// alfanuméricos, ou misturar maiúscula, minúscula e dígito. Assim `docs@host` e `user@host` ficam
/// intactos, e `MASK` já aplicado não é contado de novo.
fn looks_like_credential(v: &str) -> bool {
    if v == MASK {
        return false;
    }
    let alnum = v.bytes().filter(u8::is_ascii_alphanumeric).count();
    alnum >= 20
        || (v.bytes().any(|b| b.is_ascii_uppercase())
            && v.bytes().any(|b| b.is_ascii_lowercase())
            && v.bytes().any(|b| b.is_ascii_digit()))
}

/// Fronteira de token: início/fim do texto, espaço, aspas, `=`, `:`, `,`, `;`, `(`, `)`, `@` ou `/`
/// (os dois últimos cobrem PAT em URL: `https://user:PAT@host` e `https://host/org/PAT`).
fn is_token_boundary(c: Option<char>) -> bool {
    match c {
        None => true,
        Some(c) => {
            c.is_whitespace()
                || matches!(
                    c,
                    '"' | '\'' | '=' | ':' | ',' | ';' | '(' | ')' | '@' | '/'
                )
        }
    }
}

/// PAT do Azure DevOps: token autônomo [A-Za-z0-9] de 52 ou 84 caracteres, com ao menos uma
/// maiúscula, uma minúscula e um dígito (parece aleatório). Hash hex, base32 minúsculo e prosa
/// não casam.
fn mask_ado_pats(text: &str) -> (String, usize) {
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    let mut count = 0;
    for m in patterns().alnum_run.find_iter(text) {
        let s = m.as_str();
        if !matches!(s.len(), 52 | 84)
            || !s.bytes().any(|b| b.is_ascii_uppercase())
            || !s.bytes().any(|b| b.is_ascii_lowercase())
            || !s.bytes().any(|b| b.is_ascii_digit())
            || !is_token_boundary(text[..m.start()].chars().next_back())
            || !is_token_boundary(text[m.end()..].chars().next())
        {
            continue;
        }
        out.push_str(&text[last..m.start()]);
        out.push_str(MASK);
        last = m.end();
        count += 1;
    }
    out.push_str(&text[last..]);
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

    fn pat(len: usize) -> String {
        let base = "Ab3dEf9hIj0LmN1pQr8TuV5xYz2CgKoSwB7DeFhJkMnPqRtUvXyZ";
        base.chars().cycle().take(len).collect()
    }

    #[test]
    fn url_userinfo_token_without_colon_is_masked() {
        let t = pat(52);
        // (a) PAT no lugar do usuário, host preservado.
        let (a, n) = mask_secrets(&format!(
            "git clone https://{t}@dev.azure.com/org/proj/_git/repo"
        ));
        assert_eq!(
            a,
            format!("git clone https://{MASK}@dev.azure.com/org/proj/_git/repo")
        );
        assert_eq!(n, 1);
        // (e) outros esquemas.
        let e = masked(&format!(
            "postgres://{}@db.example.com/x",
            "Ab3dEf9hIj0LmN1pQr8T"
        ));
        assert_eq!(e, format!("postgres://{MASK}@db.example.com/x"));
        let lower = masked("redis://abcdefghijklmnopqrstuvwxyz@cache/0");
        assert_eq!(lower, format!("redis://{MASK}@cache/0"));
    }

    #[test]
    fn url_userinfo_plain_user_and_ports_untouched() {
        // (b) usuário:senha mascara só a senha.
        let (b, n) = mask_secrets("https://user:pass@host/x");
        assert_eq!(b, format!("https://user:{MASK}@host/x"));
        assert_eq!(n, 1);
        // (c) sem cara de token.
        for s in [
            "https://docs@example.com",
            "https://user@host/x",
            "write to me@example.com",
        ] {
            assert_eq!(masked(s), s);
        }
        // (d) host:porta.
        for s in [
            "host:5432",
            "localhost:8080",
            "https://example.com:8080/path",
        ] {
            assert_eq!(masked(s), s);
        }
    }

    #[test]
    fn url_secret_count_with_two_urls() {
        let t = pat(52);
        let text = format!(
            "git clone https://{t}@dev.azure.com/a\ncurl https://u:senha@h/x https://docs@h"
        );
        let (o, n) = mask_secrets(&text);
        assert_eq!(n, 2);
        assert!(!o.contains(&t) && !o.contains("senha"));
        assert!(o.contains("https://docs@h"));
    }

    #[test]
    fn ado_pat_masks_52_and_84_char_mixed_tokens() {
        for len in [52, 84] {
            let t = pat(len);
            assert_eq!(t.len(), len);
            assert_eq!(masked(&format!("pat={t}")), format!("pat={MASK}"));
            assert_eq!(masked(&t), MASK);
            assert_eq!(
                masked(&format!("(\"{t}\", {t})")),
                format!("(\"{MASK}\", {MASK})")
            );
            assert_eq!(mask_secrets(&format!("a:{t};b")).1, 1);
        }
    }

    #[test]
    fn ado_pat_requires_exact_length_and_boundaries() {
        let t = pat(52);
        assert_eq!(masked(&pat(51)), pat(51));
        assert_eq!(masked(&pat(53)), pat(53));
        assert_eq!(masked(&pat(83)), pat(83));
        assert_eq!(masked(&pat(85)), pat(85));
        assert_eq!(masked(&format!("x{t}")), format!("x{t}"));
        assert_eq!(masked(&format!("{t}x")), format!("{t}x"));
        assert_eq!(masked(&format!("a_{t}")), format!("a_{t}"));
    }

    #[test]
    fn ado_pat_ignores_non_random_strings() {
        let hex40 = "a94a8fe5ccb19ba61c4c0873d391e987982fbbd3";
        let base32 = "abcdefghijklmnopqrstuvwxyzabcdefghijklmnopqrstuvwxyz";
        let upper = "ABCDEFGHIJKLMNOPQRSTUVWXYZABCDEFGHIJKLMNOPQRSTUVWXYZ";
        let nodigit = "AbCdEfGhIjKlMnOpQrStUvWxYzAbCdEfGhIjKlMnOpQrStUvWxYz";
        assert_eq!(base32.len(), 52);
        for s in [
            hex40,
            base32,
            upper,
            nodigit,
            "hello world and other plain words",
        ] {
            assert_eq!(masked(s), s);
        }
    }

    #[test]
    fn ado_pat_masked_in_urls() {
        let t52 = pat(52);
        let t84 = pat(84);
        let a = masked(&format!("git clone https://user:{t52}@dev.azure.com/x"));
        assert!(!a.contains(&t52));
        assert!(a.contains("dev.azure.com/x"));
        let b = masked(&format!("https://dev.azure.com/org/{t84}"));
        assert!(!b.contains(&t84));
        assert_eq!(b, format!("https://dev.azure.com/org/{MASK}"));
        let c = masked(&format!("https://host/a/{t52}/b"));
        assert_eq!(c, format!("https://host/a/{MASK}/b"));
        // Segmento só minúsculo/dígitos não parece aleatório.
        let low: String = "abc123def456ghi789jkl012mno345pqr678stu901vwx234yz56".into();
        assert_eq!(low.len(), 52);
        let u = format!("https://host/a/{low}");
        assert_eq!(masked(&u), u);
    }

    #[test]
    fn https_url_password_is_masked() {
        assert_eq!(
            masked("https://user:s3cret@example.com/repo"),
            format!("https://user:{MASK}@example.com/repo")
        );
        let plain = "https://example.com:8080/path";
        assert_eq!(masked(plain), plain);
    }

    #[test]
    fn ado_pat_not_masked_twice() {
        let once = masked(&format!("pat={}", pat(84)));
        assert_eq!(masked(&once), once);
        assert_eq!(mask_secrets(&once).1, 0);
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
