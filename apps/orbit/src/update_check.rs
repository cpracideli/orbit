//! Checagem de nova versao via GitHub Releases (somente deteccao; nao baixa nada).
//!
//! Qualquer falha (rede, rate limit, JSON invalido, tag fora do formato) vira
//! `UpdateStatus::Failed` e e tratada em silencio pela UI.

use std::cmp::Ordering;
use std::time::Duration;

use serde::Deserialize;

const LATEST_RELEASE_API: &str = "https://api.github.com/repos/cpracideli/orbit/releases/latest";
/// Pagina que o aviso abre no navegador integrado.
pub const RELEASES_URL: &str = "https://github.com/cpracideli/orbit/releases/latest";
/// Variavel de ambiente para simular uma versao disponivel sem rede (verificacao visual).
pub const FAKE_LATEST_ENV: &str = "ORBIT_FAKE_LATEST_VERSION";
/// Desliga a checagem automatica ao abrir.
pub const DISABLE_ENV: &str = "ORBIT_NO_UPDATE_CHECK";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateStatus {
    UpToDate,
    Available { version: String, url: String },
    Failed,
}

#[derive(Debug, Deserialize)]
struct ReleaseInfo {
    tag_name: String,
    #[serde(default)]
    html_url: String,
}

/// Versao numerica `major.minor.patch` com marcador de pre-release.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Version {
    parts: [u64; 3],
    pre: bool,
}

impl Version {
    fn parse(raw: &str) -> Option<Self> {
        let raw = raw.trim();
        let raw = raw.strip_prefix(['v', 'V']).unwrap_or(raw);
        let raw = raw.split('+').next().unwrap_or(raw);
        let (core, pre) = match raw.split_once('-') {
            Some((core, rest)) if !rest.is_empty() => (core, true),
            Some(_) => return None,
            None => (raw, false),
        };
        let mut parts = [0u64; 3];
        let mut count = 0;
        for piece in core.split('.') {
            if count == 3 {
                return None;
            }
            parts[count] = piece.parse().ok()?;
            count += 1;
        }
        (count == 3).then_some(Self { parts, pre })
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        self.parts
            .cmp(&other.parts)
            // Pre-release e menor que a release final de mesmo numero.
            .then_with(|| other.pre.cmp(&self.pre))
    }
}

/// Interpreta o JSON de `releases/latest` e compara com `current`.
pub fn evaluate_release_json(body: &str, current: &str) -> UpdateStatus {
    match serde_json::from_str::<ReleaseInfo>(body) {
        Ok(info) => evaluate_tag(&info.tag_name, &info.html_url, current),
        Err(_) => UpdateStatus::Failed,
    }
}

fn evaluate_tag(tag: &str, html_url: &str, current: &str) -> UpdateStatus {
    let (Some(latest), Some(cur)) = (Version::parse(tag), Version::parse(current)) else {
        return UpdateStatus::Failed;
    };
    // Tag de pre-release nunca gera aviso.
    if latest.pre || latest <= cur {
        return UpdateStatus::UpToDate;
    }
    let _ = html_url;
    UpdateStatus::Available {
        version: tag.trim().trim_start_matches(['v', 'V']).to_string(),
        url: RELEASES_URL.to_string(),
    }
}

/// Consulta a API (bloqueante; chame em thread propria).
pub fn check_blocking() -> UpdateStatus {
    let current = env!("CARGO_PKG_VERSION");
    if let Some(fake) = std::env::var(FAKE_LATEST_ENV)
        .ok()
        .filter(|v| !v.trim().is_empty())
    {
        return evaluate_tag(&fake, "", current);
    }
    fetch_latest()
        .map(|body| evaluate_release_json(&body, current))
        .unwrap_or(UpdateStatus::Failed)
}

fn fetch_latest() -> Option<String> {
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(5))
        .user_agent(concat!("orbit/", env!("CARGO_PKG_VERSION")))
        .build()
        .ok()?;
    let resp = client
        .get(LATEST_RELEASE_API)
        .header("Accept", "application/vnd.github+json")
        .send()
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    resp.text().ok()
}

/// Roda a checagem numa thread propria sem bloquear a UI.
pub async fn check_async() -> UpdateStatus {
    let (tx, rx) = iced::futures::channel::oneshot::channel();
    std::thread::spawn(move || {
        let _ = tx.send(check_blocking());
    });
    rx.await.unwrap_or(UpdateStatus::Failed)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"{
        "url": "https://api.github.com/repos/cpracideli/orbit/releases/1",
        "html_url": "https://github.com/cpracideli/orbit/releases/tag/v0.25.0",
        "tag_name": "v0.25.0",
        "name": "Orbit 0.25.0",
        "draft": false,
        "prerelease": false,
        "published_at": "2026-12-12T10:00:00Z",
        "assets": [{"name": "orbit-windows-x86_64.exe"}]
    }"#;

    #[test]
    fn parses_sample_release_json() {
        assert_eq!(
            evaluate_release_json(SAMPLE, "0.24.0"),
            UpdateStatus::Available {
                version: "0.25.0".into(),
                url: RELEASES_URL.into()
            }
        );
    }

    #[test]
    fn equal_version_gives_no_notice() {
        assert_eq!(
            evaluate_release_json(SAMPLE, "0.25.0"),
            UpdateStatus::UpToDate
        );
    }

    #[test]
    fn older_latest_gives_no_notice() {
        assert_eq!(
            evaluate_release_json(SAMPLE, "0.26.1"),
            UpdateStatus::UpToDate
        );
    }

    #[test]
    fn compares_numerically_not_lexically() {
        assert!(matches!(
            evaluate_tag("v0.10.0", "", "0.9.9"),
            UpdateStatus::Available { .. }
        ));
        assert!(matches!(
            evaluate_tag("v1.0.0", "", "0.99.99"),
            UpdateStatus::Available { .. }
        ));
    }

    #[test]
    fn prerelease_is_not_superior_to_final() {
        assert_eq!(
            evaluate_tag("v1.0.0-rc1", "", "1.0.0"),
            UpdateStatus::UpToDate
        );
        // Mesmo mais novo em numero, pre-release nao avisa.
        assert_eq!(
            evaluate_tag("v1.1.0-rc1", "", "1.0.0"),
            UpdateStatus::UpToDate
        );
        // Versao atual em pre-release e menor que a final.
        assert!(matches!(
            evaluate_tag("v1.0.0", "", "1.0.0-rc1"),
            UpdateStatus::Available { .. }
        ));
    }

    #[test]
    fn invalid_tag_or_json_fails_silently() {
        assert_eq!(evaluate_tag("latest", "", "0.24.0"), UpdateStatus::Failed);
        assert_eq!(evaluate_tag("v1.2", "", "0.24.0"), UpdateStatus::Failed);
        assert_eq!(evaluate_tag("v1.2.x", "", "0.24.0"), UpdateStatus::Failed);
        assert_eq!(evaluate_tag("v1.2.3.4", "", "0.24.0"), UpdateStatus::Failed);
        assert_eq!(
            evaluate_release_json("not json", "0.24.0"),
            UpdateStatus::Failed
        );
        assert_eq!(
            evaluate_release_json(r#"{"message":"rate limit exceeded"}"#, "0.24.0"),
            UpdateStatus::Failed
        );
    }
}
