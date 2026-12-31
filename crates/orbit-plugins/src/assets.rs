//! The files behind `orbit-plugin://<plugin id>/<path>`.
//!
//! Only an approved plugin with `ui:tab` is served, only from its version
//! folder, and only the bytes that folder had when it was checked against the
//! approval. This module never creates a WebView.

use std::collections::BTreeMap;

use semver::Version;
use sha2::{Digest, Sha256};

use crate::companion::read_asset;
use crate::grants::GrantStore;
use crate::manifest::{is_safe_path, Capability, Tab};
use crate::scan::{inspect, list_files, Plugin};
use crate::sidebar::Node;

/// The URI scheme of plugin assets.
pub const SCHEME: &str = "orbit-plugin";
/// Sent with every asset.
pub const CSP: &str = "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; \
                       connect-src 'self'; frame-src 'none'; form-action 'none'";
/// Largest file served, in bytes.
pub const MAX_ASSET_BYTES: u64 = 8 * 1024 * 1024;
/// Longest URL accepted, in bytes.
const MAX_URL_BYTES: usize = 2048;

/// Why a request was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum AssetError {
    #[error("the plugin is not approved to show tabs")]
    NotApproved,
    #[error("the plugin files differ from the approved ones")]
    Changed,
    #[error("not an asset of this plugin")]
    BadUrl,
    #[error("unsafe path")]
    UnsafePath,
    #[error("unsupported file type")]
    UnknownType,
    #[error("the file is too large")]
    TooLarge,
    #[error("not found")]
    NotFound,
}

/// A file ready to be answered to the WebView.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asset {
    pub mime: &'static str,
    pub bytes: Vec<u8>,
}

impl Asset {
    /// The response headers. They must all be sent.
    pub fn headers(&self) -> [(&'static str, &'static str); 3] {
        [
            ("Content-Type", self.mime),
            ("Content-Security-Policy", CSP),
            ("X-Content-Type-Options", "nosniff"),
        ]
    }
}

/// The servable files of one approved plugin version.
#[derive(Debug)]
pub struct AssetRoot {
    plugin: Plugin,
    /// SHA-256 of each file, so that a later edit is never served.
    files: BTreeMap<String, [u8; 32]>,
}

impl AssetRoot {
    /// Checks the folder of `plugin` against its approval.
    pub fn open(plugin: &Plugin, grants: &GrantStore, orbit: &Version) -> Result<Self, AssetError> {
        if !grants.allows(plugin, Capability::UiTab) {
            return Err(AssetError::NotApproved);
        }
        let mut listed = Vec::new();
        list_files(&plugin.dir, "", 0, &mut 0, &mut listed).map_err(|_| AssetError::Changed)?;
        let mut files = BTreeMap::new();
        for (relative, _) in listed {
            // Larger files stay out of the map and are reported when asked for.
            if let Ok(bytes) = read_asset(&plugin.dir, &relative, MAX_ASSET_BYTES) {
                files.insert(relative, Sha256::digest(&bytes).into());
            }
        }
        // Verified after the files were recorded, so both describe one content.
        let now = inspect(&plugin.dir, orbit).map_err(|_| AssetError::Changed)?;
        if now.sha256 != plugin.sha256 {
            return Err(AssetError::Changed);
        }
        Ok(Self {
            plugin: plugin.clone(),
            files,
        })
    }

    /// The URL of a tab's document.
    pub fn url(&self, tab: &Tab) -> String {
        let entry: String = tab.entry.bytes().map(encode).collect();
        format!("{SCHEME}://{}/{entry}", self.plugin.manifest.id)
    }

    /// Answers one request. The approval is checked every time.
    pub fn resolve(&self, url: &str, grants: &GrantStore) -> Result<Asset, AssetError> {
        if !grants.allows(&self.plugin, Capability::UiTab) {
            return Err(AssetError::NotApproved);
        }
        let path = self.path_of(url)?;
        let mime = mime_of(&path).ok_or(AssetError::UnknownType)?;
        // Re-checks links and size on every read.
        let bytes = read_asset(&self.plugin.dir, &path, MAX_ASSET_BYTES).map_err(|e| {
            use crate::companion::CompanionError as E;
            match e {
                E::TooLarge { .. } => AssetError::TooLarge,
                E::Symlink(_) | E::UnsafePath(_) => AssetError::UnsafePath,
                _ => AssetError::NotFound,
            }
        })?;
        match self.files.get(&path) {
            Some(hash) if Sha256::digest(&bytes).as_slice() == hash => Ok(Asset { mime, bytes }),
            _ => Err(AssetError::Changed),
        }
    }

    fn path_of(&self, url: &str) -> Result<String, AssetError> {
        if url.len() > MAX_URL_BYTES {
            return Err(AssetError::BadUrl);
        }
        let rest = url
            .strip_prefix(SCHEME)
            .and_then(|r| r.strip_prefix("://"))
            .and_then(|r| r.strip_prefix(&self.plugin.manifest.id))
            .and_then(|r| r.strip_prefix('/'))
            .ok_or(AssetError::BadUrl)?;
        let raw = rest.split(['?', '#']).next().unwrap_or_default();
        let path = decode(raw).ok_or(AssetError::UnsafePath)?;
        if is_safe_path(&path) {
            Ok(path)
        } else {
            Err(AssetError::UnsafePath)
        }
    }
}

fn encode(byte: u8) -> String {
    if byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'.' | b'-' | b'_') {
        char::from(byte).to_string()
    } else {
        format!("%{byte:02X}")
    }
}

/// Decodes percent escapes once. An escaped separator, NUL or `%` is refused.
fn decode(path: &str) -> Option<String> {
    let mut out = Vec::with_capacity(path.len());
    let mut bytes = path.bytes();
    while let Some(byte) = bytes.next() {
        if byte != b'%' {
            out.push(byte);
            continue;
        }
        let mut digit = || char::from(bytes.next()?).to_digit(16);
        let value = u8::try_from(digit()? * 16 + digit()?).ok()?;
        if matches!(value, b'/' | b'\\' | b'%' | 0) {
            return None;
        }
        out.push(value);
    }
    String::from_utf8(out).ok()
}

/// The type of a file, from its extension. Anything else is not served.
pub fn mime_of(path: &str) -> Option<&'static str> {
    let extension = path.rsplit('/').next()?.rsplit_once('.')?.1;
    Some(match extension.to_ascii_lowercase().as_str() {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json",
        "txt" => "text/plain; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "wasm" => "application/wasm",
        _ => return None,
    })
}

/// What this build can do with a WebView.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WebViewSupport {
    /// Inside the Orbit window.
    Embedded,
    /// Only in a window of its own.
    SeparateWindow,
    Unavailable,
}

/// What a plugin tab shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TabSurface<'a> {
    WebView,
    /// A button that opens the WebView window, above the fallback.
    OpenInWindow(&'a [Node]),
    /// The plugin's own native content.
    Fallback(&'a [Node]),
    Notice(&'static str),
}

/// Shown for a tab without fallback where there is no WebView.
pub const NO_WEBVIEW_NOTICE: &str =
    "This tab needs a WebView, which is not available on this system. \
     The plugin's hooks and commands keep working.";

impl Tab {
    pub fn surface(&self, support: WebViewSupport) -> TabSurface<'_> {
        match support {
            WebViewSupport::Embedded => TabSurface::WebView,
            WebViewSupport::SeparateWindow => TabSurface::OpenInWindow(&self.fallback),
            WebViewSupport::Unavailable if self.fallback.is_empty() => {
                TabSurface::Notice(NO_WEBVIEW_NOTICE)
            }
            WebViewSupport::Unavailable => TabSurface::Fallback(&self.fallback),
        }
    }
}
