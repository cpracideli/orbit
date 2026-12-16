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
/// URL do asset simulado junto com `ORBIT_FAKE_LATEST_VERSION` (somente testes visuais).
pub const FAKE_ASSET_ENV: &str = "ORBIT_FAKE_LATEST_ASSET_URL";
/// Desliga a checagem automatica ao abrir.
pub const DISABLE_ENV: &str = "ORBIT_NO_UPDATE_CHECK";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateStatus {
    UpToDate,
    Available {
        version: String,
        url: String,
        download: Option<DownloadInfo>,
    },
    Failed,
}

/// Asset do executavel Windows publicado na release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadInfo {
    pub url: String,
    pub size: Option<u64>,
}

/// Nome do asset que o auto-update procura na release (Windows).
pub const WINDOWS_ASSET_NAME: &str = "orbit-windows-x86_64.exe";
/// Asset do pacote RPM (Linux).
pub const LINUX_RPM_ASSET_NAME: &str = "orbit-linux-x86_64.rpm";

/// Asset que esta instalacao sabe aplicar sozinha. No Linux so quando o Orbit foi
/// instalado por RPM (`/usr/bin/orbit`); AppImage e binario solto seguem so com o aviso.
fn wanted_asset_name() -> Option<&'static str> {
    if cfg!(windows) {
        return Some(WINDOWS_ASSET_NAME);
    }
    if cfg!(target_os = "linux") {
        let exe = std::env::current_exe().ok()?;
        let rpm_install = exe == std::path::Path::new("/usr/bin/orbit")
            && std::path::Path::new("/usr/bin/rpm").exists();
        return rpm_install.then_some(LINUX_RPM_ASSET_NAME);
    }
    None
}

#[derive(Debug, Deserialize)]
struct ReleaseInfo {
    tag_name: String,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    assets: Option<Vec<AssetInfo>>,
}

#[derive(Debug, Deserialize)]
struct AssetInfo {
    #[serde(default)]
    name: String,
    #[serde(default)]
    browser_download_url: String,
    #[serde(default)]
    size: Option<u64>,
}

fn find_download(assets: &[AssetInfo]) -> Option<DownloadInfo> {
    find_asset(assets, wanted_asset_name()?)
}

fn find_asset(assets: &[AssetInfo], wanted: &str) -> Option<DownloadInfo> {
    assets
        .iter()
        .find(|a| a.name == wanted && a.browser_download_url.starts_with("https://"))
        .map(|a| DownloadInfo {
            url: a.browser_download_url.clone(),
            size: a.size.filter(|s| *s > 0),
        })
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
        Ok(info) => {
            let download = find_download(info.assets.as_deref().unwrap_or_default());
            match evaluate_tag(&info.tag_name, &info.html_url, current) {
                UpdateStatus::Available { version, url, .. } => UpdateStatus::Available {
                    version,
                    url,
                    download,
                },
                other => other,
            }
        }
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
        download: None,
    }
}

/// Consulta a API (bloqueante; chame em thread propria).
pub fn check_blocking() -> UpdateStatus {
    let current = env!("CARGO_PKG_VERSION");
    if let Some(fake) = std::env::var(FAKE_LATEST_ENV)
        .ok()
        .filter(|v| !v.trim().is_empty())
    {
        let mut status = evaluate_tag(&fake, "", current);
        // Simula o asset (verificacao visual do download sem rede).
        if let (UpdateStatus::Available { download, .. }, Ok(url)) =
            (&mut status, std::env::var(FAKE_ASSET_ENV))
        {
            *download = Some(DownloadInfo { url, size: None });
        }
        return status;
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
                url: RELEASES_URL.into(),
                download: None,
            }
        );
    }

    fn release_with_assets(assets: &str) -> String {
        format!(r#"{{"tag_name":"v0.26.0","html_url":"","assets":{assets}}}"#)
    }

    #[test]
    fn extracts_windows_asset() {
        let assets: Vec<AssetInfo> = serde_json::from_str(
            r#"[{"name":"orbit-windows-x86_64.exe","browser_download_url":"https://github.com/cpracideli/orbit/releases/download/v0.26.0/orbit-windows-x86_64.exe","size":5242880}]"#,
        )
        .unwrap();
        let d = find_asset(&assets, WINDOWS_ASSET_NAME).expect("asset");
        assert!(d.url.ends_with("orbit-windows-x86_64.exe"));
        assert_eq!(d.size, Some(5_242_880));
    }

    #[test]
    fn extracts_linux_rpm_asset() {
        let assets: Vec<AssetInfo> = serde_json::from_str(
            r#"[{"name":"orbit-linux-x86_64.deb","browser_download_url":"https://x/a.deb","size":1},{"name":"orbit-linux-x86_64.rpm","browser_download_url":"https://x/a.rpm","size":7}]"#,
        )
        .unwrap();
        let d = find_asset(&assets, LINUX_RPM_ASSET_NAME).expect("rpm");
        assert_eq!(d.url, "https://x/a.rpm");
        assert!(find_asset(&assets, WINDOWS_ASSET_NAME).is_none());
    }

    #[test]
    fn release_without_asset_still_notifies() {
        for assets in ["[]", "null"] {
            let body = release_with_assets(assets);
            let status = evaluate_release_json(&body, "0.25.0");
            assert!(
                matches!(status, UpdateStatus::Available { download: None, .. }),
                "{assets}"
            );
        }
        let body = r#"{"tag_name":"v0.26.0"}"#;
        assert!(matches!(
            evaluate_release_json(body, "0.25.0"),
            UpdateStatus::Available { download: None, .. }
        ));
    }

    #[test]
    fn asset_with_other_name_is_ignored() {
        let body = release_with_assets(
            r#"[{"name":"orbit-linux-x86_64","browser_download_url":"https://x/y","size":10},{"name":"orbit-windows-x86_64.exe.sha256","browser_download_url":"https://x/z","size":10}]"#,
        );
        assert!(matches!(
            evaluate_release_json(&body, "0.25.0"),
            UpdateStatus::Available { download: None, .. }
        ));
    }

    #[test]
    fn asset_with_insecure_url_is_ignored() {
        let body = release_with_assets(
            r#"[{"name":"orbit-windows-x86_64.exe","browser_download_url":"http://x/y.exe","size":10}]"#,
        );
        assert!(matches!(
            evaluate_release_json(&body, "0.25.0"),
            UpdateStatus::Available { download: None, .. }
        ));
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
