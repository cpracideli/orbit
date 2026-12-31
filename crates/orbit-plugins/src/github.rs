//! Downloads a plugin zip file from a GitHub release or commit.
//!
//! The source is always pinned: `github:<owner>/<repo>@<tag>` takes a zip asset of that release
//! and `@<commit>` takes the source of that full commit. Requests are HTTPS only and every hop,
//! redirects included, must be one of a few GitHub hosts. This module decides what to request;
//! the caller brings the HTTP client through [`Http`], which must not follow redirects.
//! What is downloaded is still untrusted and goes through [`crate::archive::unpack`].

use std::fmt;
use std::io::Read;

use semver::Version;
use serde::Deserialize;

use crate::archive::{parse_sha256, read_capped, refuse_in_safe_mode, MAX_ARCHIVE_BYTES};
use crate::safe_mode::SafeModeReason;

/// What a GitHub source starts with.
pub const PREFIX: &str = "github:";
const MAX_API_BYTES: u64 = 4 * 1024 * 1024;
const MAX_REDIRECTS: usize = 5;
/// Only the most recent releases are searched for an update.
const RECENT_RELEASES: usize = 50;
const API_HOST: &str = "api.github.com";
/// Where releases and source archives are served from.
const DOWNLOAD_HOSTS: &[&str] = &[
    "github.com",
    "codeload.github.com",
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
];

/// One HTTP answer. `body` is read only up to a limit.
pub struct Response {
    pub status: u16,
    /// The `Location` header, if any.
    pub location: Option<String>,
    pub body: Box<dyn Read>,
}

/// A blocking HTTP client that sends one GET, without credentials, and never follows redirects.
pub trait Http {
    fn get(&self, url: &str) -> Result<Response, String>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Pin {
    /// A full commit id, in lowercase.
    Commit(String),
    Release {
        tag: String,
        asset: Option<String>,
    },
}

/// A pinned plugin source on GitHub.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    owner: String,
    repo: String,
    pin: Pin,
}

/// A downloaded zip file, not verified yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Download {
    pub bytes: Vec<u8>,
    /// The SHA-256 GitHub published for a release asset.
    pub published_sha256: Option<String>,
    /// Where it came from, for the person who reviews it.
    pub origin: String,
}

/// A release with a higher version than the installed one. Nothing of it was downloaded yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Newer {
    /// The version in the release tag.
    pub version: Version,
    pub source: Source,
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    #[serde(default)]
    size: u64,
    #[serde(default)]
    digest: Option<String>,
}

#[derive(Deserialize)]
struct Comparison {
    status: String,
}

fn is_name(text: &str, max: usize) -> bool {
    !text.is_empty()
        && text.len() <= max
        && text != "."
        && text != ".."
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
}

fn is_tag(text: &str) -> bool {
    text.len() <= 128
        && !text.starts_with('-')
        && text
            .split('/')
            .all(|part| is_name(&part.replace('+', "_"), 128))
}

/// Splits a tag such as `v1.2.0`, `name-v1.2.0` or `name/1.2.0` into what comes before the
/// version, without the `v`, and the version.
fn split_tag(tag: &str) -> Option<(&str, Version)> {
    let starts = std::iter::once(0).chain(
        tag.char_indices()
            .filter(|(_, c)| matches!(c, '/' | '-' | '_'))
            .map(|(i, _)| i + 1),
    );
    starts.into_iter().find_map(|start| {
        let (prefix, rest) = tag.split_at(start);
        let version = rest.strip_prefix('v').unwrap_or(rest);
        Some((prefix, Version::parse(version).ok()?))
    })
}

impl fmt::Display for Source {
    /// The text [`Source::parse`] takes.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{PREFIX}{}/{}@", self.owner, self.repo)?;
        match &self.pin {
            Pin::Commit(commit) => f.write_str(commit),
            Pin::Release { tag, asset } => {
                f.write_str(tag)?;
                asset.iter().try_for_each(|asset| write!(f, "#{asset}"))
            }
        }
    }
}

impl Source {
    /// Parses `github:<owner>/<repo>@<tag or commit>`, with `#<asset>.zip` after a tag to pick
    /// one of several assets.
    pub fn parse(text: &str) -> Result<Self, String> {
        let usage = || {
            format!("expected {PREFIX}<owner>/<repo>@<release tag or full commit id>[#<asset>.zip]")
        };
        let rest = text.strip_prefix(PREFIX).ok_or_else(usage)?;
        let (repository, pin) = rest.split_once('@').ok_or_else(usage)?;
        let (owner, repo) = repository.split_once('/').ok_or_else(usage)?;
        let (reference, asset) = match pin.split_once('#') {
            Some((reference, asset)) => (reference, Some(asset)),
            None => (pin, None),
        };
        if !is_name(owner, 64) || !is_name(repo, 100) || !is_tag(reference) {
            return Err(usage());
        }
        let is_commit = reference.len() == 40 && reference.bytes().all(|b| b.is_ascii_hexdigit());
        let pin = match asset {
            None if is_commit => Pin::Commit(reference.to_ascii_lowercase()),
            Some(asset) if is_commit || !is_name(asset, 200) || !is_zip(asset) => {
                return Err(usage())
            }
            asset => Pin::Release {
                tag: reference.to_string(),
                asset: asset.map(str::to_string),
            },
        };
        Ok(Self {
            owner: owner.to_string(),
            repo: repo.to_string(),
            pin,
        })
    }

    /// Whether this is an asset of a release, and not the source of a commit.
    pub fn is_release(&self) -> bool {
        matches!(self.pin, Pin::Release { .. })
    }

    /// Looks for the release of the same repository with the highest version above `installed`.
    /// Blocking.
    ///
    /// The version is read from the tag. Text before it, as in `name-v1.2.0`, must be the same
    /// as in the installed tag, since one repository may release several plugins.
    /// Prereleases count only when the installed version is one.
    pub fn newer(
        &self,
        installed: &Version,
        http: &dyn Http,
        safe_mode: Option<SafeModeReason>,
    ) -> Result<Option<Newer>, String> {
        refuse_in_safe_mode(safe_mode)?;
        let Self { owner, repo, pin } = self;
        let (prefix, asset) = match pin {
            Pin::Commit(_) => ("", None),
            Pin::Release { tag, asset } => {
                (split_tag(tag).map_or("", |(p, _)| p), asset.as_deref())
            }
        };
        let url =
            format!("https://{API_HOST}/repos/{owner}/{repo}/releases?per_page={RECENT_RELEASES}");
        let releases: Vec<Release> = get_json(http, &url)?;
        let newest = releases
            .iter()
            .filter(|r| !r.draft && is_tag(&r.tag_name))
            .filter_map(|r| {
                let (found, version) = split_tag(&r.tag_name)?;
                let stable = !r.prerelease && version.pre.is_empty();
                (found == prefix
                    && (stable || !installed.pre.is_empty())
                    && version.cmp_precedence(installed).is_gt())
                .then_some((version, r))
            })
            .max_by(|(a, _), (b, _)| a.cmp(b));
        let Some((version, release)) = newest else {
            return Ok(None);
        };
        // Asset names often carry the version.
        let asset = asset.map(|a| a.replace(&installed.to_string(), &version.to_string()));
        pick(&release.assets, asset.as_deref())
            .map_err(|e| format!("release {}: {e}", release.tag_name))?;
        let source = Self {
            owner: owner.clone(),
            repo: repo.clone(),
            pin: Pin::Release {
                tag: release.tag_name.clone(),
                asset,
            },
        };
        Ok(Some(Newer { version, source }))
    }

    /// Downloads the zip file. Blocking.
    pub fn download(
        &self,
        http: &dyn Http,
        safe_mode: Option<SafeModeReason>,
    ) -> Result<Download, String> {
        refuse_in_safe_mode(safe_mode)?;
        let Self { owner, repo, pin } = self;
        let api = format!("https://{API_HOST}/repos/{owner}/{repo}");
        match pin {
            Pin::Commit(commit) => {
                // GitHub also serves commits of any fork under the address of the original.
                let url = format!("{api}/compare/HEAD...{commit}?per_page=1");
                let found: Comparison = get_json(http, &url)?;
                if !matches!(found.status.as_str(), "behind" | "identical") {
                    return Err(format!(
                        "{commit} is not in the default branch of {owner}/{repo}; it may come from a fork"
                    ));
                }
                let url = format!("https://github.com/{owner}/{repo}/archive/{commit}.zip");
                Ok(Download {
                    bytes: fetch(http, &url, DOWNLOAD_HOSTS, MAX_ARCHIVE_BYTES)?,
                    published_sha256: None,
                    origin: format!("{owner}/{repo}, commit {commit}"),
                })
            }
            Pin::Release { tag, asset } => {
                let encoded = tag.replace('+', "%2B");
                let release: Release = get_json(http, &format!("{api}/releases/tags/{encoded}"))?;
                if release.draft || release.tag_name != *tag {
                    return Err(format!("{tag} is not a published release"));
                }
                let asset = pick(&release.assets, asset.as_deref())?;
                if asset.size > MAX_ARCHIVE_BYTES {
                    return Err("the archive is too large".into());
                }
                let published_sha256 = asset.digest.as_deref().map(parse_sha256).transpose()?;
                // Built here instead of trusting an address in the answer.
                let url = format!(
                    "https://github.com/{owner}/{repo}/releases/download/{encoded}/{}",
                    asset.name
                );
                Ok(Download {
                    bytes: fetch(http, &url, DOWNLOAD_HOSTS, MAX_ARCHIVE_BYTES)?,
                    published_sha256,
                    origin: format!("{owner}/{repo}, release {tag}, {}", asset.name),
                })
            }
        }
    }
}

fn is_zip(name: &str) -> bool {
    name.to_ascii_lowercase().ends_with(".zip")
}

fn pick<'a>(assets: &'a [Asset], wanted: Option<&str>) -> Result<&'a Asset, String> {
    let zips: Vec<_> = assets
        .iter()
        .filter(|a| is_zip(&a.name) && is_name(&a.name, 200))
        .filter(|a| wanted.is_none_or(|w| w == a.name))
        .collect();
    match zips[..] {
        [asset] => Ok(asset),
        [] => Err("the release has no such zip asset".into()),
        _ => {
            let names: Vec<_> = zips.iter().map(|a| a.name.as_str()).collect();
            Err(format!(
                "the release has several zip assets; add #<asset> to choose one of: {}",
                names.join(", ")
            ))
        }
    }
}

fn get_json<T: for<'a> Deserialize<'a>>(http: &dyn Http, url: &str) -> Result<T, String> {
    let bytes = fetch(http, url, &[API_HOST], MAX_API_BYTES)?;
    serde_json::from_slice(&bytes).map_err(|e| format!("unexpected answer from GitHub: {e}"))
}

/// Whether `url` is HTTPS, on the default port of one of `hosts`, without credentials.
fn is_allowed(url: &str, hosts: &[&str]) -> bool {
    // URL parsers drop tabs and line breaks and read `\` as `/`, so those never get to one.
    url.bytes().all(|b| b.is_ascii_graphic() && b != b'\\')
        && url.strip_prefix("https://").is_some_and(|rest| {
            let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
            hosts.contains(&host)
        })
}

/// The error of [`fetch`] for an address that answers 404.
pub(crate) const NOT_FOUND: &str = "not found on GitHub (private repositories are not supported)";

pub(crate) fn fetch(
    http: &dyn Http,
    url: &str,
    hosts: &[&str],
    limit: u64,
) -> Result<Vec<u8>, String> {
    let mut url = url.to_string();
    for _ in 0..=MAX_REDIRECTS {
        if !is_allowed(&url, hosts) {
            return Err("refused an address outside GitHub".into());
        }
        let response = http.get(&url)?;
        match response.status {
            200 => return read_capped(response.body, limit),
            301 | 302 | 303 | 307 | 308 => {
                url = response.location.ok_or("GitHub sent an empty redirect")?;
            }
            404 => return Err(NOT_FOUND.into()),
            403 | 429 => return Err("GitHub refused the request, maybe a rate limit".into()),
            status => return Err(format!("GitHub answered with status {status}")),
        }
    }
    Err("too many redirects".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::HashMap;

    const COMMIT: &str = "e018d14b14ea1f54acb1354f4be4a6e12921397c";
    const RELEASE_API: &str = "https://api.github.com/repos/o/r/releases/tags/v1";
    const ASSET_URL: &str = "https://github.com/o/r/releases/download/v1/p.zip";

    /// Answers by address: a body, or a redirect when the text starts with `->`.
    #[derive(Default)]
    struct Fake {
        answers: HashMap<String, String>,
        asked: RefCell<Vec<String>>,
    }

    impl Fake {
        fn new(answers: &[(&str, &str)]) -> Self {
            let own = |(url, answer): &(&str, &str)| (url.to_string(), answer.to_string());
            Self {
                answers: answers.iter().map(own).collect(),
                asked: RefCell::default(),
            }
        }
    }

    impl Http for Fake {
        fn get(&self, url: &str) -> Result<Response, String> {
            self.asked.borrow_mut().push(url.to_string());
            let answer = self.answers.get(url).cloned();
            let location = answer
                .as_deref()
                .and_then(|a| a.strip_prefix("->"))
                .map(str::to_string);
            Ok(Response {
                status: match (&answer, &location) {
                    (None, _) => 404,
                    (_, Some(_)) => 302,
                    _ => 200,
                },
                location,
                body: Box::new(std::io::Cursor::new(answer.unwrap_or_default())),
            })
        }
    }

    fn download(source: &str, http: &Fake) -> Result<Download, String> {
        Source::parse(source).unwrap().download(http, None)
    }

    fn release(assets: &str) -> String {
        format!(r#"{{"tag_name":"v1","assets":[{assets}]}}"#)
    }

    #[test]
    fn sources_must_be_pinned_and_plain() {
        for good in [
            "github:o/r@v1.0.0",
            "github:o/r@plugin/v1+build",
            "github:o/r.js@v1#p.zip",
            &format!("github:o/r@{COMMIT}"),
        ] {
            assert!(Source::parse(good).is_ok(), "{good}");
        }
        for bad in [
            "github:o/r",
            "github:o/r@",
            "github:o@v1",
            "github:o/r/x@v1",
            "github:../r@v1",
            "github:o/..@v1",
            "github:o/r@../../x",
            "github:o/r@a//b",
            "github:o/r@-v1",
            "github:o/r@v1?x",
            "github:o/r@v1%2f",
            "github:o/r@v 1",
            "github:o/r@v1#",
            "github:o/r@v1#p.exe",
            "github:o/r@v1#../p.zip",
            "https://github.com/o/r",
            &format!("github:o/r@{COMMIT}#p.zip"),
        ] {
            assert!(Source::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn sources_print_as_they_are_parsed() {
        let commit = format!("github:o/r@{COMMIT}");
        for text in ["github:o/r@v1", "github:o/r@a/v1+b#p.zip", &commit] {
            assert_eq!(Source::parse(text).unwrap().to_string(), text);
        }
    }

    const RELEASES_API: &str = "https://api.github.com/repos/o/r/releases?per_page=50";

    /// Each release is a tag, extra JSON fields and the name of its zip file.
    fn newer(
        source: &str,
        installed: &str,
        releases: &[(&str, &str, &str)],
    ) -> Result<Option<String>, String> {
        let releases: Vec<_> = releases
            .iter()
            .map(|(tag, extra, zip)| {
                format!(r#"{{"tag_name":"{tag}",{extra}"assets":[{{"name":"{zip}"}}]}}"#)
            })
            .collect();
        let http = Fake::new(&[(RELEASES_API, &format!("[{}]", releases.join(",")))]);
        let installed = Version::parse(installed).unwrap();
        let found = Source::parse(source)
            .unwrap()
            .newer(&installed, &http, None)?;
        Ok(found.map(|n| format!("{} {}", n.version, n.source)))
    }

    #[test]
    fn the_highest_newer_release_is_found() {
        let releases = [
            ("v1.9.0", "", "p.zip"),
            ("v1.10.0", "", "p.zip"),
            ("v3.0.0", r#""draft":true,"#, "p.zip"),
            ("v2.0.0", r#""prerelease":true,"#, "p.zip"),
            ("v2.0.0-rc.1", "", "p.zip"),
            ("other-v9.0.0", "", "p.zip"),
            ("v9.0.0?x", "", "p.zip"),
            ("nightly", "", "p.zip"),
        ];
        let commit = format!("github:o/r@{COMMIT}");
        for source in ["github:o/r@v1.0.0", "github:o/r@1.0.0", &commit] {
            let found = newer(source, "1.0.0", &releases).unwrap();
            assert_eq!(found.as_deref(), Some("1.10.0 github:o/r@v1.10.0"));
        }
        let found = newer("github:o/r@v2.0.0-beta", "2.0.0-beta", &releases).unwrap();
        assert_eq!(found.as_deref(), Some("2.0.0 github:o/r@v2.0.0"));
        let found = newer("github:o/r@other-v1.0.0", "1.0.0", &releases).unwrap();
        assert_eq!(found.as_deref(), Some("9.0.0 github:o/r@other-v9.0.0"));
        // Neither the same version, with other build data, nor an older one.
        for installed in ["1.10.0", "1.10.0+a", "1.11.0"] {
            let found = newer("github:o/r@v1.0.0", installed, &releases).unwrap();
            assert_eq!(found, None, "{installed}");
        }
    }

    #[test]
    fn a_newer_release_needs_the_same_asset() {
        let source = "github:o/r@v1.0.0#p-1.0.0.zip";
        let found = newer(source, "1.0.0", &[("v1.1.0", "", "p-1.1.0.zip")]).unwrap();
        assert_eq!(
            found.as_deref(),
            Some("1.1.0 github:o/r@v1.1.0#p-1.1.0.zip")
        );
        for zip in ["q.zip", "p.tar.gz"] {
            let error = newer(source, "1.0.0", &[("v1.1.0", "", zip)]).unwrap_err();
            assert!(error.contains("release v1.1.0"), "{error}");
        }
    }

    #[test]
    fn downloads_a_release_asset_with_its_published_hash() {
        let sha256 = "AB".repeat(32);
        let body = release(&format!(
            r#"{{"name":"p.zip","size":3,"digest":"sha256:{sha256}"}},{{"name":"notes.txt"}}"#
        ));
        let cdn = "https://release-assets.githubusercontent.com/x?sig=1";
        let http = Fake::new(&[
            (RELEASE_API, &body),
            (ASSET_URL, &format!("->{cdn}")),
            (cdn, "zip"),
        ]);
        let found = download("github:o/r@v1", &http).unwrap();
        assert_eq!(found.bytes, b"zip");
        assert_eq!(found.published_sha256, Some(sha256.to_lowercase()));
        assert_eq!(found.origin, "o/r, release v1, p.zip");
    }

    #[test]
    fn releases_must_match_and_have_one_chosen_zip() {
        let two = release(r#"{"name":"p.zip"},{"name":"q.zip"}"#);
        let http = Fake::new(&[(RELEASE_API, &two), (ASSET_URL, "zip")]);
        let error = download("github:o/r@v1", &http).unwrap_err();
        assert!(error.contains("p.zip, q.zip"), "{error}");
        let found = download("github:o/r@v1#p.zip", &http).unwrap();
        assert_eq!(found.published_sha256, None);
        assert!(download("github:o/r@v1#z.zip", &http).is_err());

        for body in [
            release(""),
            release(r#"{"name":"p.tar.gz"}"#),
            release(r#"{"name":"../p.zip"}"#),
            release(r#"{"name":"p.zip","size":99999999999}"#),
            release(r#"{"name":"p.zip","digest":"md5:1"}"#),
            r#"{"tag_name":"v2","assets":[{"name":"p.zip"}]}"#.into(),
            r#"{"tag_name":"v1","draft":true,"assets":[{"name":"p.zip"}]}"#.into(),
            "not json".into(),
        ] {
            let http = Fake::new(&[(RELEASE_API, &body), (ASSET_URL, "zip")]);
            assert!(download("github:o/r@v1", &http).is_err(), "{body}");
            assert_eq!(http.asked.borrow().len(), 1, "{body}");
        }
    }

    #[test]
    fn commits_must_belong_to_the_repository() {
        let api = format!("https://api.github.com/repos/o/r/compare/HEAD...{COMMIT}?per_page=1");
        let archive = format!("https://github.com/o/r/archive/{COMMIT}.zip");
        let codeload = format!("https://codeload.github.com/o/r/zip/{COMMIT}");
        let source = format!("github:o/r@{}", COMMIT.to_uppercase());
        for (status, ok) in [
            ("identical", true),
            ("behind", true),
            ("ahead", false),
            ("diverged", false),
        ] {
            let http = Fake::new(&[
                (&api, &format!(r#"{{"status":"{status}"}}"#)),
                (&archive, &format!("->{codeload}")),
                (&codeload, "zip"),
            ]);
            assert_eq!(download(&source, &http).is_ok(), ok, "{status}");
            assert_eq!(http.asked.borrow().len(), if ok { 3 } else { 1 });
        }
    }

    #[test]
    fn redirects_never_leave_the_github_hosts() {
        let body = release(r#"{"name":"p.zip"}"#);
        for location in [
            "http://github.com/x",
            "https://evil.example/x",
            "https://github.com.evil.example/x",
            "https://evil.example\\@github.com/x",
            "https://github.com@evil.example/x",
            "https://user@github.com/x",
            "https://github.com:8443/x",
            "https://raw.githubusercontent.com/o/r/main/p.zip",
            "https://git\thub.com/x",
            "https:///evil.example/x",
            "//evil.example/x",
            "/relative",
            "file:///etc/passwd",
            "",
        ] {
            let http = Fake::new(&[
                (RELEASE_API, &body),
                (ASSET_URL, &format!("->{location}")),
                (location, "zip"),
            ]);
            let error = download("github:o/r@v1", &http).unwrap_err();
            assert!(error.contains("outside GitHub"), "{location}: {error}");
            assert_eq!(http.asked.borrow().len(), 2, "{location}");
        }
        // The API may not send the metadata request to a download host either.
        let http = Fake::new(&[(RELEASE_API, "->https://github.com/x")]);
        assert!(download("github:o/r@v1", &http).is_err());

        let http = Fake::new(&[(RELEASE_API, &body), (ASSET_URL, &format!("->{ASSET_URL}"))]);
        let error = download("github:o/r@v1", &http).unwrap_err();
        assert!(error.contains("too many redirects"), "{error}");
    }

    #[test]
    fn safe_mode_sends_nothing() {
        let http = Fake::default();
        let source = Source::parse("github:o/r@v1").unwrap();
        let safe = Some(SafeModeReason::Flag);
        assert!(source.download(&http, safe).is_err());
        assert!(source.newer(&Version::new(1, 0, 0), &http, safe).is_err());
        assert!(http.asked.borrow().is_empty());
    }
}
