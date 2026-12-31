//! Native companions: what the character shows, and the assets it is drawn from.
//!
//! Nothing here draws. [`CompanionReducer`] is pure and does no I/O. [`load_companion`] reads a
//! `sprite` atlas or `svg` files from a plugin folder and keeps their bytes, so that the renderer
//! uses exactly what was checked.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::manifest::Companion;

/// Largest atlas or state-map JSON file.
pub const MAX_COMPANION_JSON_BYTES: u64 = 256 * 1024;
/// Largest sprite sheet.
pub const MAX_SPRITE_IMAGE_BYTES: u64 = 8 * 1024 * 1024;
/// Largest SVG file.
pub const MAX_SVG_BYTES: u64 = 512 * 1024;
/// Deepest nesting of an SVG, following its references. The parser and the renderer recurse, and a
/// stack overflow would end the whole app.
const MAX_SVG_DEPTH: usize = 64;
/// Elements an SVG may draw, counting what a reference repeats.
const MAX_SVG_COST: u64 = 5_000;
/// Bytes of an attribute, such as path data, that count as one more element.
const SVG_BYTES_PER_COST: u64 = 64;
/// What one filter step or one use of a clip path, mask or filter counts for: each one is a pass
/// over the whole picture.
const SVG_PASS_COST: u64 = 25;
/// Largest width or height of a frame, in pixels.
pub const MAX_FRAME_SIZE: u32 = 2048;
/// Frame rate limit while the companion is idle.
pub const MAX_IDLE_FPS: u32 = 12;
/// Frame rate limit in every other state.
pub const MAX_ACTIVE_FPS: u32 = 30;
/// Longest time one frame may stay.
const MAX_FRAME_MS: u64 = 60_000;

/// What the companion shows. The order of the variants is the order of urgency.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompanionState {
    Idle,
    Thinking,
    Working,
    Finished,
    Error,
    NeedsApproval,
}

/// Why an agent waits for the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WaitReason {
    Permission,
    Question,
    Input,
    PlanApproval,
    Other,
}

impl WaitReason {
    /// Says nothing beyond "the agent stopped".
    fn is_generic(self) -> bool {
        matches!(self, Self::Input | Self::Other)
    }
}

/// What the companion should show now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CompanionSnapshot {
    pub session: Option<String>,
    pub state: CompanionState,
    pub reason: Option<WaitReason>,
    /// `false` when the state was read from the screen instead of reported by a hook.
    pub precise: bool,
}

/// Something that happened in a session. Events are changes, not levels: send one when a hook
/// runs or when the look of the agent changes, not on every frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompanionEvent {
    UserPromptSubmit,
    PreToolUse,
    PostToolUse,
    PermissionRequest,
    Stop,
    StopFailure,
    ToolDenied,
    ScreenIdle,
    ScreenWorking,
    ScreenWaiting(WaitReason),
    ScreenFinished,
    ScreenError,
    SessionClosed,
    /// The user has seen a result or an error.
    Acknowledge,
}

#[derive(Debug, Clone, Copy)]
struct Session {
    state: CompanionState,
    reason: Option<WaitReason>,
    precise: bool,
    updated: u64,
}

/// Follows every session and picks the one that matters most.
#[derive(Debug, Default)]
pub struct CompanionReducer {
    sessions: BTreeMap<String, Session>,
    clock: u64,
}

impl CompanionReducer {
    pub fn apply(&mut self, session: &str, event: CompanionEvent) {
        use CompanionEvent as E;
        use CompanionState as S;

        if event == E::SessionClosed {
            self.sessions.remove(session);
            return;
        }
        let current = self.sessions.get(session).copied();
        let state = current.map(|s| s.state);
        // A result or a failure stays on screen while the agent merely sits at its prompt.
        let has_result = matches!(state, Some(S::Finished | S::Error));
        let failed = state == Some(S::Error);
        let (next, reason, precise) = match event {
            E::UserPromptSubmit => (S::Thinking, None, true),
            E::PreToolUse => (S::Working, None, true),
            E::PostToolUse | E::ToolDenied if !failed => (S::Thinking, None, true),
            E::PermissionRequest => (S::NeedsApproval, Some(WaitReason::Permission), true),
            E::Stop if !failed => (S::Finished, None, true),
            E::StopFailure => (S::Error, None, true),
            E::ScreenIdle if !has_result => (S::Idle, None, false),
            // The screen cannot tell thinking from working: keep what the hooks said.
            E::ScreenWorking if !matches!(state, Some(S::Thinking | S::Working)) => {
                (S::Working, None, false)
            }
            E::ScreenWaiting(why)
                if !(why.is_generic() && (has_result || state == Some(S::NeedsApproval))) =>
            {
                (S::NeedsApproval, Some(why), false)
            }
            E::ScreenFinished if !has_result => (S::Finished, None, false),
            E::ScreenError if !failed => (S::Error, None, false),
            E::Acknowledge if has_result => (S::Idle, None, current.is_some_and(|s| s.precise)),
            _ => return,
        };
        // Hearing the same thing again from the screen is not news.
        if current.is_some_and(|s| !precise && s.state == next && s.reason == reason) {
            return;
        }
        self.clock += 1;
        self.sessions.insert(
            session.to_string(),
            Session {
                state: next,
                reason,
                precise,
                updated: self.clock,
            },
        );
    }

    /// Forgets the sessions that `keep` refuses.
    pub fn retain(&mut self, keep: impl Fn(&str) -> bool) {
        self.sessions.retain(|id, _| keep(id));
    }

    /// The most urgent session; among equals, the one updated last.
    pub fn snapshot(&self) -> CompanionSnapshot {
        self.sessions
            .iter()
            .max_by_key(|(id, s)| (s.state, s.updated, std::cmp::Reverse(id.as_str())))
            .map_or(
                CompanionSnapshot {
                    session: None,
                    state: CompanionState::Idle,
                    reason: None,
                    precise: true,
                },
                |(id, s)| CompanionSnapshot {
                    session: Some(id.clone()),
                    state: s.state,
                    reason: s.reason,
                    precise: s.precise,
                },
            )
    }
}

/// Why a companion could not be loaded.
#[derive(Debug, Error)]
pub enum CompanionError {
    #[error("the {0:?} renderer is not supported")]
    UnsupportedRenderer(String),
    #[error("{0:?} is not a plain relative path inside the plugin")]
    UnsafePath(String),
    #[error("{0:?} is a symbolic link")]
    Symlink(String),
    #[error("{path:?} cannot be read: {source}")]
    Io {
        path: String,
        source: std::io::Error,
    },
    #[error("{path:?} is larger than {limit} bytes")]
    TooLarge { path: String, limit: u64 },
    #[error("{path:?} is not valid: {reason}")]
    Invalid { path: String, reason: String },
}

fn invalid(path: &str, reason: impl ToString) -> CompanionError {
    CompanionError::Invalid {
        path: path.to_string(),
        reason: reason.to_string(),
    }
}

/// Where a frame is in the sprite sheet, in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameRect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

#[derive(Debug, Clone, Copy)]
struct Frame {
    rect: FrameRect,
    duration_ms: u64,
}

/// The frame to draw and when to draw again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameSelection {
    pub frame: FrameRect,
    /// `None`: nothing will change, so set no timer.
    pub next_tick_ms: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageFormat {
    Png,
    WebP,
}

/// A loaded sprite sheet and its animations.
#[derive(Debug, Clone)]
pub struct SpriteAtlas {
    pub image: Vec<u8>,
    pub format: ImageFormat,
    /// Always has `idle`, and no state has an empty list.
    states: BTreeMap<CompanionState, Vec<Frame>>,
}

impl SpriteAtlas {
    /// The rectangle of every frame of every state, so a renderer can check them against the
    /// decoded image.
    pub fn rects(&self) -> impl Iterator<Item = FrameRect> + '_ {
        self.states.values().flatten().map(|f| f.rect)
    }

    /// The frame of `state`, `elapsed_ms` after it began. A state without an animation uses the
    /// idle one. The first frame stays, with no timer, when hidden, with reduced motion or on
    /// the software renderer.
    pub fn select_frame(
        &self,
        state: CompanionState,
        elapsed_ms: u64,
        visible: bool,
        reduced_motion: bool,
        software_renderer: bool,
    ) -> FrameSelection {
        let frames = self
            .states
            .get(&state)
            .unwrap_or_else(|| &self.states[&CompanionState::Idle]);
        if !visible || reduced_motion || software_renderer || frames.len() == 1 {
            return FrameSelection {
                frame: frames[0].rect,
                next_tick_ms: None,
            };
        }
        let total: u64 = frames.iter().map(|f| f.duration_ms).sum();
        let mut at = elapsed_ms % total;
        let mut index = 0;
        while at >= frames[index].duration_ms {
            at -= frames[index].duration_ms;
            index += 1;
        }
        FrameSelection {
            frame: frames[index].rect,
            next_tick_ms: Some(frames[index].duration_ms - at),
        }
    }
}

/// One SVG document per state.
#[derive(Debug, Clone)]
pub struct SvgSet {
    states: BTreeMap<CompanionState, String>,
}

impl SvgSet {
    /// The document of `state`, or the idle one.
    pub fn document(&self, state: CompanionState) -> &str {
        self.states
            .get(&state)
            .unwrap_or_else(|| &self.states[&CompanionState::Idle])
    }
}

/// A companion that Iced can draw.
#[derive(Debug, Clone)]
pub enum CompanionAsset {
    Sprite(SpriteAtlas),
    Svg(SvgSet),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct AtlasFile {
    schema_version: u32,
    image: String,
    frame_width: u32,
    frame_height: u32,
    fps_idle: Option<u32>,
    fps_active: Option<u32>,
    states: BTreeMap<CompanionState, Vec<FrameFile>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct FrameFile {
    x: u32,
    y: u32,
    w: Option<u32>,
    h: Option<u32>,
    duration_ms: Option<u64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct SvgMapFile {
    schema_version: u32,
    states: BTreeMap<CompanionState, String>,
}

/// Loads a `sprite` or `svg` companion. Paths inside a JSON file are relative to its folder.
/// The plugin must already be approved: this checks the assets, not the grant.
pub fn load_companion(
    plugin_root: &Path,
    companion: &Companion,
) -> Result<CompanionAsset, CompanionError> {
    let entry = companion.entry.as_str();
    if matches!(companion.renderer.as_str(), "sprite" | "svg") {
        check_relative(entry)?;
    }
    match companion.renderer.as_str() {
        "sprite" => load_sprite(plugin_root, entry).map(CompanionAsset::Sprite),
        "svg" => load_svg_set(plugin_root, entry).map(CompanionAsset::Svg),
        other => Err(CompanionError::UnsupportedRenderer(other.to_string())),
    }
}

/// Joins `relative` to the folder of `base`, both inside the plugin.
fn sibling(base: &str, relative: &str) -> Result<String, CompanionError> {
    check_relative(relative)?;
    Ok(match base.rsplit_once('/') {
        Some((folder, _)) => format!("{folder}/{relative}"),
        None => relative.to_string(),
    })
}

fn check_relative(path: &str) -> Result<(), CompanionError> {
    // A colon covers Windows drives and alternate data streams.
    let plain = !path.contains(['\\', ':', '\0'])
        && path.split('/').all(|part| !matches!(part, "" | "." | ".."));
    if plain {
        Ok(())
    } else {
        Err(CompanionError::UnsafePath(path.to_string()))
    }
}

/// Reads a regular file of the plugin, following no links.
pub(crate) fn read_asset(
    root: &Path,
    relative: &str,
    limit: u64,
) -> Result<Vec<u8>, CompanionError> {
    check_relative(relative)?;
    let io = |source| CompanionError::Io {
        path: relative.to_string(),
        source,
    };
    let canonical_root = fs::canonicalize(root).map_err(io)?;
    let mut path: PathBuf = canonical_root.clone();
    let mut is_file = false;
    for part in relative.split('/') {
        path.push(part);
        let kind = fs::symlink_metadata(&path).map_err(io)?.file_type();
        if kind.is_symlink() {
            return Err(CompanionError::Symlink(relative.to_string()));
        }
        is_file = kind.is_file();
    }
    // Also keeps a pipe or a device from being opened.
    if !is_file {
        return Err(invalid(relative, "not a regular file"));
    }
    if !fs::canonicalize(&path)
        .map_err(io)?
        .starts_with(&canonical_root)
    {
        return Err(CompanionError::UnsafePath(relative.to_string()));
    }
    let mut bytes = Vec::new();
    fs::File::open(&path)
        .and_then(|f| f.take(limit + 1).read_to_end(&mut bytes))
        .map_err(io)?;
    if bytes.len() as u64 > limit {
        return Err(CompanionError::TooLarge {
            path: relative.to_string(),
            limit,
        });
    }
    Ok(bytes)
}

fn check_schema(path: &str, version: u32) -> Result<(), CompanionError> {
    if version == 1 {
        Ok(())
    } else {
        Err(invalid(path, "schemaVersion must be 1"))
    }
}

fn load_sprite(root: &Path, entry: &str) -> Result<SpriteAtlas, CompanionError> {
    let bytes = read_asset(root, entry, MAX_COMPANION_JSON_BYTES)?;
    let file: AtlasFile = serde_json::from_slice(&bytes).map_err(|e| invalid(entry, e))?;
    check_schema(entry, file.schema_version)?;
    let size = |value: u32| {
        if (1..=MAX_FRAME_SIZE).contains(&value) {
            Ok(value)
        } else {
            Err(invalid(entry, "frame sizes must be 1 to 2048"))
        }
    };
    let (width, height) = (size(file.frame_width)?, size(file.frame_height)?);
    let fps_idle = file.fps_idle.unwrap_or(MAX_IDLE_FPS).clamp(1, MAX_IDLE_FPS);
    let fps_active = file
        .fps_active
        .unwrap_or(MAX_ACTIVE_FPS)
        .clamp(1, MAX_ACTIVE_FPS);
    if !file.states.contains_key(&CompanionState::Idle) {
        return Err(invalid(entry, "the idle state is required"));
    }
    let mut states = BTreeMap::new();
    for (state, frames) in file.states {
        let (fps, cap) = if state == CompanionState::Idle {
            (fps_idle, MAX_IDLE_FPS)
        } else {
            (fps_active, MAX_ACTIVE_FPS)
        };
        let default_ms = u64::from(1000_u32.div_ceil(fps));
        let min_ms = u64::from(1000_u32.div_ceil(cap));
        if frames.is_empty() {
            return Err(invalid(entry, "a state has no frames"));
        }
        let frames = frames
            .into_iter()
            .map(|f| {
                let (w, h) = (size(f.w.unwrap_or(width))?, size(f.h.unwrap_or(height))?);
                if f.x.checked_add(w).is_none() || f.y.checked_add(h).is_none() {
                    return Err(invalid(entry, "a frame is out of range"));
                }
                Ok(Frame {
                    rect: FrameRect {
                        x: f.x,
                        y: f.y,
                        w,
                        h,
                    },
                    duration_ms: f
                        .duration_ms
                        .unwrap_or(default_ms)
                        .clamp(min_ms, MAX_FRAME_MS),
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        states.insert(state, frames);
    }
    let image_path = sibling(entry, &file.image)?;
    let image = read_asset(root, &image_path, MAX_SPRITE_IMAGE_BYTES)?;
    let format = if image.starts_with(b"\x89PNG\r\n\x1a\n") {
        ImageFormat::Png
    } else if image.len() >= 12 && &image[..4] == b"RIFF" && &image[8..12] == b"WEBP" {
        ImageFormat::WebP
    } else {
        return Err(invalid(&image_path, "not a PNG or WebP image"));
    };
    Ok(SpriteAtlas {
        image,
        format,
        states,
    })
}

fn load_svg_set(root: &Path, entry: &str) -> Result<SvgSet, CompanionError> {
    let lower = entry.to_ascii_lowercase();
    let mut states = BTreeMap::new();
    if lower.ends_with(".svg") {
        states.insert(CompanionState::Idle, load_svg(root, entry)?);
    } else if lower.ends_with(".json") {
        let bytes = read_asset(root, entry, MAX_COMPANION_JSON_BYTES)?;
        let file: SvgMapFile = serde_json::from_slice(&bytes).map_err(|e| invalid(entry, e))?;
        check_schema(entry, file.schema_version)?;
        if !file.states.contains_key(&CompanionState::Idle) {
            return Err(invalid(entry, "the idle state is required"));
        }
        for (state, path) in file.states {
            states.insert(state, load_svg(root, &sibling(entry, &path)?)?);
        }
    } else {
        return Err(invalid(entry, "expected a .svg or .json file"));
    }
    Ok(SvgSet { states })
}

fn load_svg(root: &Path, path: &str) -> Result<String, CompanionError> {
    let bytes = read_asset(root, path, MAX_SVG_BYTES)?;
    let text = String::from_utf8(bytes).map_err(|_| invalid(path, "not UTF-8"))?;
    check_svg(&text)
        .and_then(|()| check_svg_cost(&text))
        .map_err(|reason| invalid(path, reason))?;
    Ok(text)
}

/// Accepts a self-contained, static SVG. Anything it cannot read is refused.
fn check_svg(text: &str) -> Result<(), &'static str> {
    let mut rest = text.trim_start_matches('\u{feff}').trim_start();
    loop {
        let end = if rest.starts_with("<?xml ") {
            "?>"
        } else if rest.starts_with("<!--") {
            "-->"
        } else {
            break;
        };
        let at = rest.find(end).ok_or("unfinished prolog")?;
        rest = rest[at + end.len()..].trim_start();
    }
    if !rest
        .strip_prefix("<svg")
        .is_some_and(|r| r.starts_with(|c: char| c.is_whitespace() || c == '>' || c == '/'))
    {
        return Err("the document does not start with <svg");
    }
    if text.to_ascii_lowercase().contains("<script") {
        return Err("scripts are not allowed");
    }

    let mut depth = 0usize;
    while let Some(at) = rest.find('<') {
        if decode(&rest[..at].to_ascii_lowercase())?.contains("javascript:") {
            return Err("scripts are not allowed");
        }
        rest = &rest[at..];
        if let Some(body) = rest.strip_prefix("<!--") {
            rest = &body[body.find("-->").ok_or("unfinished comment")? + 3..];
        } else if let Some(body) = rest.strip_prefix("<![CDATA[") {
            let end = body.find("]]>").ok_or("unfinished CDATA")?;
            if body[..end].to_ascii_lowercase().contains("javascript:") {
                return Err("scripts are not allowed");
            }
            rest = &body[end + 3..];
        } else if rest.starts_with("<!") || rest.starts_with("<?") {
            return Err("declarations and processing instructions are not allowed");
        } else if let Some(body) = rest.strip_prefix("</") {
            rest = &body[body.find('>').ok_or("unfinished tag")? + 1..];
            depth = depth.saturating_sub(1);
        } else {
            let after = check_tag(&rest[1..])?;
            let tag = &rest[..rest.len() - after.len()];
            // A style is consumed together with its closing tag.
            if !tag.ends_with("/>") && !tag[1..].contains('<') {
                depth += 1;
            }
            if depth > MAX_SVG_DEPTH {
                return Err("elements are nested too deeply");
            }
            rest = after;
        }
    }
    if decode(&rest.to_ascii_lowercase())?.contains("javascript:") {
        return Err("scripts are not allowed");
    }
    Ok(())
}

/// Checks a start tag, given what follows `<`, and returns what follows it.
fn check_tag(tag: &str) -> Result<&str, &'static str> {
    let name_end = tag
        .find(|c: char| c.is_whitespace() || c == '/' || c == '>')
        .ok_or("unfinished tag")?;
    let element = local_name(&tag[..name_end]);
    if element == "script" || element == "foreignobject" {
        return Err("scripts and foreign content are not allowed");
    }
    let mut rest = &tag[name_end..];
    loop {
        rest = rest.trim_start();
        if let Some(after) = rest.strip_prefix("/>") {
            return Ok(after);
        }
        if let Some(after) = rest.strip_prefix('>') {
            if element == "style" {
                return check_style(after);
            }
            return Ok(after);
        }
        let equals = rest.find('=').ok_or("malformed tag")?;
        let name = rest[..equals].trim_end();
        if name.is_empty() || name.contains(|c: char| c.is_whitespace() || "/<>\"'".contains(c)) {
            return Err("malformed attribute");
        }
        let quoted = rest[equals + 1..].trim_start();
        let quote = quoted
            .chars()
            .next()
            .filter(|&c| c == '"' || c == '\'')
            .ok_or("attribute values must be quoted")?;
        let value = &quoted[1..];
        let end = value.find(quote).ok_or("unfinished attribute")?;
        let value_raw = &value[..end];
        if value_raw.contains('<') {
            return Err("malformed attribute");
        }
        let decoded = decode(&value_raw.to_ascii_lowercase())?;
        let decoded = decoded.trim();
        if decoded.contains("javascript:") {
            return Err("scripts are not allowed");
        }
        let name = local_name(name);
        if name.starts_with("on") {
            return Err("event handlers are not allowed");
        }
        // Only references inside the same document.
        if (name == "href" || name == "src") && !(decoded.is_empty() || decoded.starts_with('#')) {
            return Err("external references are not allowed");
        }
        if name == "attributename" {
            let target = local_name(decoded);
            if target == "href" || target == "src" || target.starts_with("on") {
                return Err("animating links or handlers is not allowed");
            }
        }
        check_css(decoded)?;
        rest = &value[end + 1..];
    }
}

/// Checks a `<style>` body up to its matching closing tag outside CDATA and returns what follows.
fn check_style(mut rest: &str) -> Result<&str, &'static str> {
    let mut css = String::new();
    while let Some(at) = rest.find('<') {
        css.push_str(&decode(&rest[..at].to_ascii_lowercase())?);
        rest = &rest[at..];
        if let Some(body) = rest.strip_prefix("<![CDATA[") {
            let end = body.find("]]>").ok_or("unfinished CDATA")?;
            css.push_str(&body[..end].to_ascii_lowercase());
            rest = &body[end + 3..];
        } else if let Some(body) = rest.strip_prefix("</") {
            let end = body.find('>').ok_or("unfinished style")?;
            let close = body[..end].trim_end();
            if local_name(close) != "style" || close.contains(char::is_whitespace) {
                return Err("malformed style");
            }
            if css.contains("javascript:") {
                return Err("scripts are not allowed");
            }
            check_css(&css)?;
            return Ok(&body[end + 1..]);
        } else {
            return Err("nested tags and comments are not allowed in styles");
        }
    }
    Err("unfinished style")
}

/// Refuses a small file that would keep the renderer busy. The thread that draws it also answers
/// the hooks of every plugin.
fn check_svg_cost(text: &str) -> Result<(), &'static str> {
    let document = roxmltree::Document::parse(text).map_err(|_| "not well-formed XML")?;
    let mut ids = HashMap::new();
    for node in document.descendants().filter(|n| n.is_element()) {
        match node.tag_name().name() {
            // Their cost depends on numbers in the file, not on how many elements it has.
            "pattern" | "marker" | "feTurbulence" | "feMorphology" | "feConvolveMatrix"
            | "feImage" => {
                return Err("patterns, markers and heavy filters are not allowed");
            }
            "style" => {
                // A rule may apply to any element, so it may only name what is cheap to repeat.
                let css: String = node.children().filter_map(|n| n.text()).collect();
                let costly = ["filter", "mask", "clip-path", "marker"];
                let css = css.to_ascii_lowercase();
                check_dashes(&css)?;
                if css.contains("url(") && costly.iter().any(|name| css.contains(name)) {
                    return Err("styles may only refer to gradients");
                }
            }
            _ => {}
        }
        for attribute in node.attributes() {
            let value = attribute.value();
            match attribute.name() {
                "id" => {
                    if value.contains(|c: char| c.is_whitespace() || "()'\"#".contains(c)) {
                        return Err("malformed id");
                    }
                    // Which of two equal ids wins is up to the parser.
                    if ids.insert(value, node).is_some() {
                        return Err("two elements have the same id");
                    }
                }
                "style" => check_dashes(&value.to_ascii_lowercase())?,
                "stroke-dasharray" if value.trim() != "none" => return Err(DASHES),
                _ => {}
            }
        }
    }
    let mut known = HashMap::new();
    let (cost, _) = svg_cost(document.root_element(), &ids, &mut known, 1)?;
    if cost > MAX_SVG_COST {
        return Err("the drawing is too complex");
    }
    Ok(())
}

const DASHES: &str = "dashed strokes are not allowed";

/// A short path may have a million dashes. `css` is lower case.
fn check_dashes(css: &str) -> Result<(), &'static str> {
    let none = css.split("stroke-dasharray").skip(1).all(|rest| {
        rest.trim_start()
            .strip_prefix(':')
            .is_some_and(|value| value.trim_start().starts_with("none"))
    });
    if none {
        Ok(())
    } else {
        Err(DASHES)
    }
}

type SvgNode<'a, 'input> = roxmltree::Node<'a, 'input>;

/// The cost and the height of `node`, `depth` levels below the root. `known` keeps each result,
/// so that nested references are not followed again and again.
fn svg_cost<'a, 'input>(
    node: SvgNode<'a, 'input>,
    ids: &HashMap<&'a str, SvgNode<'a, 'input>>,
    known: &mut HashMap<roxmltree::NodeId, (u64, usize)>,
    depth: usize,
) -> Result<(u64, usize), &'static str> {
    const DEEP: &str = "elements and references are nested too deeply";
    // Also ends a reference that leads back to itself.
    if depth > MAX_SVG_DEPTH {
        return Err(DEEP);
    }
    if let Some(&(cost, height)) = known.get(&node.id()) {
        return if depth + height > MAX_SVG_DEPTH + 1 {
            Err(DEEP)
        } else {
            Ok((cost, height))
        };
    }
    let name = node.tag_name().name();
    let mut cost = if name.starts_with("fe") {
        SVG_PASS_COST
    } else {
        1
    };
    if !matches!(name, "style" | "title" | "desc" | "metadata") {
        // Each letter is a shape.
        let text = node.children().filter(|n| n.is_text());
        let letters = text
            .filter_map(|n| n.text())
            .flat_map(str::chars)
            .filter(|c| !c.is_whitespace())
            .count();
        cost = cost.saturating_add(letters as u64);
    }
    let mut below = 0;
    for child in node.children().filter(|n| n.is_element()) {
        let (more, height) = svg_cost(child, ids, known, depth + 1)?;
        cost = cost.saturating_add(more);
        below = below.max(height);
    }
    for attribute in node.attributes() {
        let value = attribute.value();
        // Long path data takes longer to draw.
        cost = cost.saturating_add(value.len() as u64 / SVG_BYTES_PER_COST);
        let targets: Vec<&str> = if attribute.name() == "href" {
            value.trim().strip_prefix('#').into_iter().collect()
        } else {
            value
                .split('#')
                .skip(1)
                .map(|rest| {
                    let end = rest.find(|c: char| c.is_whitespace() || ")\"'".contains(c));
                    &rest[..end.unwrap_or(rest.len())]
                })
                .collect()
        };
        for target in targets.iter().filter_map(|id| ids.get(id)) {
            let (more, height) = svg_cost(*target, ids, known, depth + 1)?;
            let pass = match target.tag_name().name() {
                "clipPath" | "mask" | "filter" => SVG_PASS_COST,
                _ => 0,
            };
            cost = cost.saturating_add(more).saturating_add(pass);
            below = below.max(height);
        }
    }
    known.insert(node.id(), (cost, below + 1));
    Ok((cost, below + 1))
}

/// Lower-cased name without its namespace prefix.
fn local_name(name: &str) -> String {
    name.rsplit(':').next().unwrap_or(name).to_ascii_lowercase()
}

/// Refuses CSS that could load something. `css` is lower case and decoded.
fn check_css(css: &str) -> Result<(), &'static str> {
    // A backslash could spell `url` or `@import` in disguise.
    if css.contains('\\') || css.contains("@import") {
        return Err("CSS escapes and imports are not allowed");
    }
    let local = css.split("url(").skip(1).all(|target| {
        target
            .trim_start_matches(|c: char| c.is_whitespace() || c == '"' || c == '\'')
            .starts_with('#')
    });
    if local {
        Ok(())
    } else {
        Err("external references are not allowed")
    }
}

/// Resolves numeric and predefined XML references. Custom entities cannot be declared, and
/// unresolved, invalid or overly long references are refused.
fn decode(text: &str) -> Result<String, &'static str> {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let end = rest
            .bytes()
            .take(12)
            .position(|b| b == b';')
            .ok_or("invalid or overly long entity reference")?;
        let c = match &rest[1..end] {
            "amp" => '&',
            "lt" => '<',
            "gt" => '>',
            "quot" => '"',
            "apos" => '\'',
            other => {
                let number = other.strip_prefix('#').ok_or("unknown entity reference")?;
                let code = match number
                    .strip_prefix('x')
                    .or_else(|| number.strip_prefix('X'))
                {
                    Some(hex) if !hex.is_empty() && hex.bytes().all(|b| b.is_ascii_hexdigit()) => {
                        u32::from_str_radix(hex, 16)
                    }
                    None if !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()) => {
                        number.parse()
                    }
                    _ => return Err("invalid character reference"),
                }
                .map_err(|_| "invalid character reference")?;
                if code == 0 {
                    return Err("invalid character reference");
                }
                char::from_u32(code)
                    .ok_or("invalid character reference")?
                    .to_ascii_lowercase()
            }
        };
        out.push(c);
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use CompanionEvent as E;
    use CompanionState as S;

    fn after(events: &[CompanionEvent]) -> CompanionSnapshot {
        let mut reducer = CompanionReducer::default();
        for &event in events {
            reducer.apply("a", event);
        }
        reducer.snapshot()
    }

    fn check(events: &[CompanionEvent], state: CompanionState, precise: bool) {
        let snapshot = after(events);
        assert_eq!(
            (snapshot.state, snapshot.precise),
            (state, precise),
            "{events:?}"
        );
    }

    #[test]
    fn follows_the_hooks() {
        check(&[E::UserPromptSubmit], S::Thinking, true);
        check(&[E::UserPromptSubmit, E::PreToolUse], S::Working, true);
        check(&[E::PreToolUse, E::PostToolUse], S::Thinking, true);
        check(&[E::PermissionRequest], S::NeedsApproval, true);
        check(&[E::PermissionRequest, E::ToolDenied], S::Thinking, true);
        check(&[E::UserPromptSubmit, E::Stop], S::Finished, true);
        check(&[E::UserPromptSubmit, E::StopFailure], S::Error, true);
    }

    #[test]
    fn follows_the_screen_without_precision() {
        check(&[E::ScreenWorking], S::Working, false);
        check(&[E::ScreenWorking, E::ScreenIdle], S::Idle, false);
        check(&[E::ScreenFinished], S::Finished, false);
        check(&[E::ScreenError], S::Error, false);
        let waiting = after(&[E::ScreenWaiting(WaitReason::Question)]);
        assert_eq!(waiting.state, S::NeedsApproval);
        assert_eq!(waiting.reason, Some(WaitReason::Question));
        // The screen does not blur what a hook said.
        check(&[E::UserPromptSubmit, E::ScreenWorking], S::Thinking, true);
        let asked = after(&[E::PermissionRequest, E::ScreenWaiting(WaitReason::Input)]);
        assert_eq!(asked.reason, Some(WaitReason::Permission));
        assert!(asked.precise);
    }

    #[test]
    fn errors_and_results_survive_an_idle_screen() {
        for failure in [E::StopFailure, E::ScreenError] {
            for later in [
                E::ScreenWaiting(WaitReason::Input),
                E::ScreenWaiting(WaitReason::Other),
                E::ScreenIdle,
                E::ScreenFinished,
                E::Stop,
                E::PostToolUse,
                E::ToolDenied,
            ] {
                assert_eq!(after(&[failure, later]).state, S::Error, "{later:?}");
            }
            for (later, state) in [
                (E::UserPromptSubmit, S::Thinking),
                (E::PreToolUse, S::Working),
                (E::ScreenWorking, S::Working),
                (E::Acknowledge, S::Idle),
                (E::PermissionRequest, S::NeedsApproval),
            ] {
                assert_eq!(after(&[failure, later]).state, state, "{later:?}");
            }
            assert_eq!(after(&[failure, E::SessionClosed]).session, None);
        }
        let idle_prompt = [E::Stop, E::ScreenIdle, E::ScreenWaiting(WaitReason::Input)];
        check(&idle_prompt, S::Finished, true);
        check(&[E::Stop, E::Acknowledge], S::Idle, true);
        // Acknowledging does not answer a question.
        check(
            &[E::PermissionRequest, E::Acknowledge],
            S::NeedsApproval,
            true,
        );
    }

    #[test]
    fn shows_the_most_urgent_session() {
        let mut reducer = CompanionReducer::default();
        assert_eq!(
            reducer.snapshot(),
            CompanionSnapshot {
                session: None,
                state: S::Idle,
                reason: None,
                precise: true
            }
        );
        let shown = |r: &CompanionReducer| r.snapshot().session.unwrap();
        let steps = [
            ("idle", E::ScreenIdle),
            ("thinking", E::UserPromptSubmit),
            ("working", E::PreToolUse),
            ("finished", E::Stop),
            ("error", E::StopFailure),
            ("approval", E::PermissionRequest),
        ];
        for (id, event) in steps {
            reducer.apply(id, event);
            assert_eq!(shown(&reducer), id);
        }
        for (id, _) in steps.iter().rev() {
            assert_eq!(shown(&reducer), *id);
            reducer.apply(id, E::SessionClosed);
        }
        reducer.apply("b", E::PreToolUse);
        reducer.apply("a", E::PreToolUse);
        assert_eq!(shown(&reducer), "a");
        reducer.apply("b", E::PreToolUse);
        assert_eq!(shown(&reducer), "b");
        reducer.apply("b", E::ScreenWorking);
        reducer.apply("a", E::Acknowledge);
        assert_eq!(shown(&reducer), "b");
        assert_eq!(
            serde_json::to_string(&S::NeedsApproval).unwrap(),
            "\"needs_approval\""
        );
    }

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\nrest";

    fn write(root: &Path, path: &str, bytes: impl AsRef<[u8]>) {
        let path = root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }

    fn load(root: &Path, renderer: &str, entry: &str) -> Result<CompanionAsset, CompanionError> {
        let companion = Companion {
            id: "buddy".into(),
            renderer: renderer.into(),
            entry: entry.into(),
        };
        load_companion(root, &companion)
    }

    fn atlas(extra: &str, states: &str) -> String {
        format!(
            r#"{{"schemaVersion":1,"image":"sheet.png","frameWidth":32,"frameHeight":32{extra},"states":{states}}}"#
        )
    }

    fn sprite(root: &Path, json: &str) -> Result<SpriteAtlas, CompanionError> {
        write(root, "buddy/atlas.json", json);
        match load(root, "sprite", "buddy/atlas.json")? {
            CompanionAsset::Sprite(atlas) => Ok(atlas),
            CompanionAsset::Svg(_) => unreachable!(),
        }
    }

    #[test]
    fn loads_an_atlas_and_steps_through_it() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(root, "buddy/sheet.png", PNG);
        let json = atlas(
            r#","fpsIdle":99,"fpsActive":10"#,
            r#"{"idle":[{"x":0,"y":0},{"x":32,"y":0,"durationMs":1}],
                "working":[{"x":0,"y":32,"w":16},{"x":16,"y":32,"durationMs":1}],
                "error":[{"x":0,"y":64}]}"#,
        );
        let atlas = sprite(root, &json).unwrap();
        assert_eq!(atlas.format, ImageFormat::Png);

        let pick = |state, ms| atlas.select_frame(state, ms, true, false, false);
        // Clamped to 12 fps idle, and short durations to the limit of the state.
        assert_eq!(pick(S::Idle, 0).next_tick_ms, Some(84));
        assert_eq!(pick(S::Idle, 84).frame.x, 32);
        assert_eq!(pick(S::Idle, 84).next_tick_ms, Some(84));
        assert_eq!(pick(S::Idle, 168).frame.x, 0);
        assert_eq!(pick(S::Working, 0).next_tick_ms, Some(100));
        assert_eq!(pick(S::Working, 0).frame.w, 16);
        assert_eq!(pick(S::Working, 101).next_tick_ms, Some(33));
        assert_eq!(pick(S::Error, 500).next_tick_ms, None);
        assert_eq!(pick(S::Finished, 84), pick(S::Idle, 84));
        for (visible, reduced, software) in [
            (false, false, false),
            (true, true, false),
            (true, false, true),
        ] {
            let still = atlas.select_frame(S::Idle, 84, visible, reduced, software);
            assert_eq!((still.frame.x, still.next_tick_ms), (0, None));
        }

        write(root, "buddy/sheet.png", b"RIFF\0\0\0\0WEBPVP8 ");
        assert_eq!(sprite(root, &json).unwrap().format, ImageFormat::WebP);
        write(root, "buddy/sheet.png", "GIF89a");
        assert!(sprite(root, &json).is_err());
    }

    #[test]
    fn clamps_fps_active_and_fps_idle_bounds() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(root, "buddy/sheet.png", PNG);

        // `fpsActive` above 30 is clamped to 30 fps (34 ms/frame).
        let fast = atlas(
            r#","fpsActive":120"#,
            r#"{"idle":[{"x":0,"y":0}],
                "working":[{"x":0,"y":32},{"x":32,"y":32}]}"#,
        );
        let fast_atlas = sprite(root, &fast).unwrap();
        assert_eq!(
            fast_atlas
                .select_frame(S::Working, 0, true, false, false)
                .next_tick_ms,
            Some(34)
        );
        assert_eq!(
            fast_atlas
                .select_frame(S::Working, 34, true, false, false)
                .frame
                .x,
            32
        );

        // Zero FPS clamps to 1 fps (1000 ms/frame).
        let slow = atlas(
            r#","fpsIdle":0,"fpsActive":0"#,
            r#"{"idle":[{"x":0,"y":0},{"x":32,"y":0}],
                "working":[{"x":0,"y":32},{"x":32,"y":32}]}"#,
        );
        let slow_atlas = sprite(root, &slow).unwrap();
        assert_eq!(
            slow_atlas
                .select_frame(S::Idle, 0, true, false, false)
                .next_tick_ms,
            Some(1000)
        );
        assert_eq!(
            slow_atlas
                .select_frame(S::Working, 0, true, false, false)
                .next_tick_ms,
            Some(1000)
        );
    }

    #[test]
    fn rejects_bad_atlases() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(root, "buddy/sheet.png", PNG);
        let idle = r#"{"idle":[{"x":0,"y":0}]}"#;
        assert!(sprite(root, &atlas("", idle)).is_ok());
        for json in [
            atlas("", r#"{"working":[{"x":0,"y":0}]}"#),
            atlas("", r#"{"idle":[]}"#),
            atlas("", r#"{"idle":[{"x":0,"y":0,"w":0}]}"#),
            atlas("", r#"{"idle":[{"x":0,"y":0,"h":2049}]}"#),
            atlas("", r#"{"idle":[{"x":4294967295,"y":0}]}"#),
            atlas("", r#"{"idle":[{"x":0,"y":0}],"sleeping":[]}"#),
            atlas(r#","extra":1"#, idle),
            atlas("", idle).replace("\"schemaVersion\":1", "\"schemaVersion\":2"),
            atlas("", idle).replace("\"frameWidth\":32", "\"frameWidth\":4096"),
            atlas("", idle).replace("sheet.png", "../sheet.png"),
            atlas("", idle).replace("sheet.png", "/etc/passwd"),
        ] {
            assert!(sprite(root, &json).is_err(), "{json}");
        }
        let huge = " ".repeat(MAX_COMPANION_JSON_BYTES as usize + 1);
        assert!(matches!(
            sprite(root, &huge),
            Err(CompanionError::TooLarge { .. })
        ));
        let mut image = PNG.to_vec();
        image.resize(MAX_SPRITE_IMAGE_BYTES as usize + 1, 0);
        write(root, "buddy/sheet.png", image);
        assert!(matches!(
            sprite(root, &atlas("", idle)),
            Err(CompanionError::TooLarge { .. })
        ));
    }

    const SVG: &str = r##"<?xml version="1.0"?><!-- buddy -->
<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink">
<defs><linearGradient id="g"/></defs><style>rect { fill: url(#g) }</style>
<rect fill="url(#g)"/><use xlink:href="#g"/><text>on = off</text></svg>"##;

    #[test]
    fn loads_one_svg_or_a_state_map() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(root, "art/idle.svg", SVG);
        write(root, "art/error.svg", "<svg/>");
        let Ok(CompanionAsset::Svg(one)) = load(root, "svg", "art/idle.svg") else {
            panic!("a single file must load");
        };
        assert_eq!(one.document(S::Error), SVG);

        let map = r#"{"schemaVersion":1,"states":{"idle":"idle.svg","error":"error.svg"}}"#;
        write(root, "art/map.json", map);
        let Ok(CompanionAsset::Svg(set)) = load(root, "svg", "art/map.json") else {
            panic!("a state map must load");
        };
        assert_eq!(set.document(S::Error), "<svg/>");
        assert_eq!(set.document(S::Working), SVG);

        for map in [
            r#"{"schemaVersion":1,"states":{"error":"error.svg"}}"#,
            r#"{"schemaVersion":2,"states":{"idle":"idle.svg"}}"#,
            r#"{"schemaVersion":1,"states":{"idle":"../art/idle.svg"}}"#,
        ] {
            write(root, "art/map.json", map);
            assert!(load(root, "svg", "art/map.json").is_err(), "{map}");
        }
        for renderer in ["webview", "lottie", "vrm", "live2d"] {
            assert!(matches!(
                load(root, renderer, "art/idle.svg"),
                Err(CompanionError::UnsupportedRenderer(_))
            ));
        }
    }

    #[test]
    fn rejects_an_svg_that_would_stall_or_crash_the_renderer() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let accepted = |body: &str| {
            let head = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 8">"#;
            write(root, "a.svg", format!("{head}{body}</svg>"));
            load(root, "svg", "a.svg").is_ok()
        };
        let nested = |tag: &str, n: usize| {
            format!(
                "{}{}",
                format!("<{tag}>").repeat(n),
                format!("</{tag}>").repeat(n)
            )
        };
        assert!(accepted(&nested("g", 60)));
        // Deep enough to overflow the stack of the SVG parser.
        assert!(!accepted(&nested("g", 35_000)));
        assert!(!accepted(&nested("styles", 5_000)));

        // Ten uses of ten uses of ten uses...
        let uses = |levels: usize| {
            let mut body = String::from(r#"<g id="g0"><circle r="3"/></g>"#);
            for level in 1..=levels {
                let one = format!(r##"<use href="#g{}"/>"##, level - 1);
                body += &format!(r#"<g id="g{level}">{}</g>"#, one.repeat(10));
            }
            body
        };
        assert!(accepted(&uses(2)));
        assert!(!accepted(&uses(5)));
        assert!(!accepted(&uses(40)), "answers without following every path");

        let long = "M0 0L8 8".repeat(10_000);
        let path = format!(r#"<path id="p" d="{long}"/>"#);
        assert!(accepted(&path));
        let copies = r##"<use href="#p"/>"##.repeat(100);
        assert!(!accepted(&format!("{path}{copies}")));

        for body in [
            r##"<g id="a"><use href="#a"/></g>"##,
            r#"<clipPath id="a"><rect clip-path="url(#a)"/></clipPath>"#,
            r#"<filter id="f"><feTurbulence numOctaves="99999999"/></filter>"#,
            r#"<filter id="f"><feMorphology radius="9999"/></filter>"#,
            r#"<pattern id="p" width="1" height="1"/>"#,
            r#"<marker id="m"/>"#,
            r#"<g id="a"/><g id="a"/>"#,
            r#"<g id="a b"/>"#,
            r#"<path stroke-dasharray="0.0001"/>"#,
            r#"<path style="stroke-dasharray: 0.0001"/>"#,
            r#"<style>path{stroke-dasharray:0.0001}</style>"#,
            r#"<style>g{mask:url(#m)}</style>"#,
        ] {
            assert!(!accepted(body), "{body}");
        }
        assert!(!accepted(&format!("<text>{}</text>", "x".repeat(6_000))));
        for body in [
            r#"<path style="stroke-dasharray:none" stroke-dasharray="none"/>"#,
            r#"<filter id="f"><feGaussianBlur stdDeviation="1"/></filter><g filter="url(#f)"/>"#,
            r#"<clipPath id="c"><rect/></clipPath><g clip-path="url(#c)"><rect/></g>"#,
        ] {
            assert!(accepted(body), "{body}");
        }
    }

    #[test]
    fn rejects_unsafe_svg() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for body in [
            "<script>x()</script>",
            "<s:SCRIPT/>",
            r#"<a href="javascript:x()"/>"#,
            r#"<a href="java&#115;cript:x()"/>"#,
            r#"<rect onclick="x()"/>"#,
            r#"<rect/ONLOAD = 'x()'>"#,
            r#"<image href="http://a/b.png"/>"#,
            r#"<image href="https://a/b.png"/>"#,
            r#"<image xlink:href="//a/b.png"/>"#,
            r#"<image src="file:///etc/passwd"/>"#,
            r#"<image href="data:image/png;base64,AA"/>"#,
            r#"<image href="&#x68;ttp://a"/>"#,
            r#"<image href="../secret.png"/>"#,
            r#"<rect fill="url(http://a/b)"/>"#,
            r#"<style>@import "http://a";</style>"#,
            r#"<style><![CDATA[a{b:url( 'http://a')}]]></style>"#,
            r#"<style><![CDATA[/*</*/ a{b:url(http://x)}]]></style>"#,
            r#"<style><![CDATA[/*</style>*/ a{b:url(http://x)}]]></style>"#,
            r#"<style>a{b:u<![CDATA[rl(http://x)]]>}</style>"#,
            r#"<style>@im<![CDATA[port "http://x";]]></style>"#,
            r#"<style><!-- a{b:url(http://x)} --></style>"#,
            r#"<style>a{b:1}</other>a{b:url(http://x)}</style>"#,
            r#"<style>a{b:&#0000000000117;rl(http://x)}</style>"#,
            r#"<style>a{b:u\72l(x)}</style>"#,
            r#"<rect fill="&#0000000000117;rl(http://x)"/>"#,
            r#"<rect fill="&#x00000000000075;rl(http://x)"/>"#,
            r#"<a href="java&#0000000000115;cript:x()"/>"#,
            r#"<rect fill="&unknown;url(#g)"/>"#,
            r#"<rect fill="&#0;url(#g)"/>"#,
            r#"<rect fill="&#99999999;url(#g)"/>"#,
            r#"<text>a & b</text>"#,
            r#"<set attributeName="href" to="x"/>"#,
            r#"<set attributeName="src" to="http://x"/>"#,
            r#"<?xml-stylesheet href="http://a"?>"#,
            "<foreignObject/>",
            "<rect onclick=x />",
        ] {
            write(root, "a.svg", format!("<svg>{body}</svg>"));
            assert!(load(root, "svg", "a.svg").is_err(), "{body}");
        }
        // Safe CDATA styles, standard XML entities, and comments with `&` remain allowed.
        for safe_body in [
            r#"<defs><linearGradient id="g"/></defs><style><![CDATA[rect { fill: url(#g) }]]></style><rect fill="url(#g)"/>"#,
            r#"<!-- a & b --><text>1 &amp; 2 &#x2605;</text>"#,
            r#"<style/>"#,
        ] {
            write(root, "a.svg", format!("<svg>{safe_body}</svg>"));
            assert!(load(root, "svg", "a.svg").is_ok(), "{safe_body}");
        }
        for document in [
            "<html/>",
            "<svgx/>",
            r#"<!DOCTYPE svg [<!ENTITY a "b">]><svg/>"#,
        ] {
            write(root, "a.svg", document);
            assert!(load(root, "svg", "a.svg").is_err(), "{document}");
        }
        write(root, "a.svg", b"<svg>\xff</svg>");
        assert!(load(root, "svg", "a.svg").is_err());
        write(
            root,
            "a.svg",
            format!("<svg>{}</svg>", " ".repeat(MAX_SVG_BYTES as usize)),
        );
        assert!(matches!(
            load(root, "svg", "a.svg"),
            Err(CompanionError::TooLarge { .. })
        ));
    }

    #[test]
    fn rejects_paths_that_leave_the_plugin() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "plugin/a.svg", "<svg/>");
        write(dir.path(), "a.svg", "<svg/>");
        let root = dir.path().join("plugin");
        for entry in ["../a.svg", "/a.svg", "x\\a.svg", "c:/a.svg", "./a.svg", ""] {
            assert!(
                matches!(
                    load(&root, "svg", entry),
                    Err(CompanionError::UnsafePath(_))
                ),
                "{entry}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn refuses_symbolic_links() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "outside/a.svg", "<svg/>");
        write(dir.path(), "outside/sheet.png", PNG);
        let root = dir.path().join("plugin");
        write(&root, "real/a.svg", "<svg/>");
        write(&root, "buddy/sheet.png", PNG);
        symlink(dir.path().join("outside/a.svg"), root.join("out.svg")).unwrap();
        symlink(dir.path().join("outside"), root.join("linked")).unwrap();
        symlink(root.join("real/a.svg"), root.join("inside.svg")).unwrap();
        for entry in ["out.svg", "linked/a.svg", "inside.svg"] {
            assert!(
                matches!(load(&root, "svg", entry), Err(CompanionError::Symlink(_))),
                "{entry}"
            );
        }

        // Symlinked sprite image referenced inside atlas.json (outside and inside the plugin).
        symlink(
            dir.path().join("outside/sheet.png"),
            root.join("buddy/out.png"),
        )
        .unwrap();
        symlink(root.join("buddy/sheet.png"), root.join("buddy/inside.png")).unwrap();
        for image in ["out.png", "inside.png"] {
            let json = atlas("", r#"{"idle":[{"x":0,"y":0}]}"#).replace("sheet.png", image);
            assert!(
                matches!(sprite(&root, &json), Err(CompanionError::Symlink(_))),
                "{image}"
            );
        }

        // Symlinked SVG file (or symlinked parent dir) referenced inside an SVG state map.
        write(&root, "art/idle.svg", "<svg/>");
        symlink(dir.path().join("outside/a.svg"), root.join("art/link.svg")).unwrap();
        symlink(dir.path().join("outside"), root.join("art/linked")).unwrap();
        for map in [
            r#"{"schemaVersion":1,"states":{"idle":"link.svg"}}"#,
            r#"{"schemaVersion":1,"states":{"idle":"idle.svg","error":"linked/a.svg"}}"#,
        ] {
            write(&root, "art/map.json", map);
            assert!(
                matches!(
                    load(&root, "svg", "art/map.json"),
                    Err(CompanionError::Symlink(_))
                ),
                "{map}"
            );
        }
    }
}
