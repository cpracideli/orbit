//! The plugin manifest (`plugin.json`), `schemaVersion` 1.
//!
//! Parsing is strict: unknown fields, unknown capabilities and anything that
//! would need a capability the manifest does not request are all errors.

use std::collections::BTreeSet;
use std::net::IpAddr;

use semver::{Version, VersionReq};
use serde::{Deserialize, Serialize};

use crate::sidebar::{self, Node, Sidebar};

/// File name of the manifest at the root of a plugin version folder.
pub const MANIFEST_FILE: &str = "plugin.json";
/// Largest manifest accepted, in bytes.
pub const MAX_MANIFEST_BYTES: usize = 64 * 1024;
/// Longest time a hook may ask for.
pub const MAX_HOOK_TIMEOUT_MS: u64 = 10_000;
/// Most tabs one plugin may contribute.
pub const MAX_TABS: usize = 8;
/// Most status bar items one plugin may contribute.
pub const MAX_STATUS_ITEMS: usize = 3;
/// Longest status bar text, in characters.
pub const MAX_STATUS_TEXT: usize = 32;
/// The only plugin API version this build speaks.
pub const PLUGIN_API: &str = "1";

const SCHEMA_VERSION: u64 = 1;

/// Why a manifest was refused.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ManifestError {
    #[error("manifest is larger than {MAX_MANIFEST_BYTES} bytes")]
    TooLarge,
    #[error("invalid manifest: {0}")]
    Json(String),
    #[error("unsupported schemaVersion (only 1 is supported)")]
    SchemaVersion,
    #[error("invalid plugin id {0:?}")]
    Id(String),
    #[error("invalid plugin version {0:?}")]
    Version(String),
    #[error("invalid engines: {0}")]
    Engines(String),
    #[error("unsafe path {0:?}")]
    Path(String),
    #[error("the wasm runtime is reserved and not supported yet")]
    WasmReserved,
    #[error("duplicate {0}")]
    Duplicate(String),
    #[error("{what} requires the {capability} capability")]
    MissingCapability {
        what: String,
        capability: &'static str,
    },
    #[error("invalid net allowlist: {0}")]
    Net(String),
    #[error("invalid hook: {0}")]
    Hook(String),
    #[error("invalid activation event {0:?}")]
    Activation(String),
    #[error("invalid contribution: {0}")]
    Contribution(String),
}

macro_rules! capabilities {
    ($($variant:ident => $name:literal),+ $(,)?) => {
        /// A permission a plugin can request.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
        pub enum Capability {
            $(#[serde(rename = $name)] $variant),+
        }

        impl Capability {
            /// The name used in manifests and grants.
            pub fn name(self) -> &'static str {
                match self { $(Self::$variant => $name),+ }
            }
        }
    };
}

capabilities! {
    AiPrePrompt => "ai:pre_prompt",
    AiPostResponse => "ai:post_response",
    AiToolGuard => "ai:tool_guard",
    EventsRead => "events:read",
    UiTab => "ui:tab",
    UiSidebar => "ui:sidebar",
    UiCompanion => "ui:companion",
    UiStatusbar => "ui:statusbar",
    Commands => "commands",
    Storage => "storage",
    NetAllowlist => "net:allowlist",
    FsWorkspaceRead => "fs:workspace_read",
    FlowHooks => "flow:hooks",
    AgentsPrompt => "agents:prompt",
    ProcessUnsandboxed => "process:unsandboxed",
}

/// How the plugin process is started.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Runtime {
    Deno,
    Node,
    Python,
    Native,
    /// Reserved: always rejected by [`Manifest::parse`].
    Wasm,
}

impl Runtime {
    /// Whether the process runs with the user's full access.
    pub fn is_unsandboxed(self) -> bool {
        matches!(self, Self::Node | Self::Python | Self::Native)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Process {
    pub runtime: Runtime,
    pub entry: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Engines {
    pub orbit: String,
    pub plugin_api: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Net {
    #[serde(default)]
    pub allow: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum HookPoint {
    #[serde(rename = "prompt.transform")]
    PromptTransform,
    #[serde(rename = "prompt.context")]
    PromptContext,
    #[serde(rename = "response.observe")]
    ResponseObserve,
    #[serde(rename = "tool.guard")]
    ToolGuard,
    #[serde(rename = "flow.node.before")]
    FlowNodeBefore,
    #[serde(rename = "flow.node.after")]
    FlowNodeAfter,
}

impl HookPoint {
    /// The capability needed to register this hook.
    pub fn capability(self) -> Capability {
        match self {
            Self::PromptTransform | Self::PromptContext => Capability::AiPrePrompt,
            Self::ResponseObserve => Capability::AiPostResponse,
            Self::ToolGuard => Capability::AiToolGuard,
            Self::FlowNodeBefore | Self::FlowNodeAfter => Capability::FlowHooks,
        }
    }

    fn from_name(name: &str) -> Option<Self> {
        serde_json::from_value(name.into()).ok()
    }
}

/// What happens when a hook fails or times out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OnFailure {
    Continue,
    Ask,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Hook {
    pub point: HookPoint,
    pub timeout_ms: Option<u64>,
    pub on_failure: Option<OnFailure>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Command {
    pub id: String,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tab {
    pub id: String,
    pub title: String,
    /// The HTML document of the tab, relative to the plugin folder.
    pub entry: String,
    /// Native content shown where the WebView cannot be embedded.
    #[serde(default)]
    pub fallback: Vec<Node>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Companion {
    pub id: String,
    pub renderer: String,
    pub entry: String,
}

/// A native item in the status strip.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StatusItem {
    pub id: String,
    /// Shown until the process sends another one.
    pub text: String,
    /// One of the plugin's own commands, run when the item is clicked.
    pub command: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Contributes {
    #[serde(default)]
    pub commands: Vec<Command>,
    #[serde(default)]
    pub tabs: Vec<Tab>,
    #[serde(default)]
    pub companions: Vec<Companion>,
    #[serde(default, rename = "statusBar")]
    pub status_bar: Vec<StatusItem>,
    /// The native sidebar, drawn by Orbit.
    pub sidebar: Option<Sidebar>,
}

/// A validated manifest. Build it with [`Manifest::parse`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Manifest {
    pub id: String,
    pub name: String,
    pub version: String,
    pub engines: Engines,
    pub process: Option<Process>,
    pub activation: Vec<String>,
    pub capabilities: BTreeSet<Capability>,
    pub net: Net,
    pub hooks: Vec<Hook>,
    pub contributes: Contributes,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Raw {
    schema_version: u64,
    id: String,
    name: String,
    version: String,
    engines: Engines,
    process: Option<Process>,
    #[serde(default)]
    activation: Vec<String>,
    #[serde(default)]
    capabilities: Vec<Capability>,
    #[serde(default)]
    net: Net,
    #[serde(default)]
    hooks: Vec<Hook>,
    #[serde(default)]
    contributes: Contributes,
}

impl Manifest {
    /// Parses and validates a manifest.
    pub fn parse(bytes: &[u8]) -> Result<Self, ManifestError> {
        if bytes.len() > MAX_MANIFEST_BYTES {
            return Err(ManifestError::TooLarge);
        }
        let json = |e: serde_json::Error| ManifestError::Json(e.to_string());
        // Read the schema version first, so a newer manifest is reported as
        // such and not as a list of unknown fields.
        let value: serde_json::Value = serde_json::from_slice(bytes).map_err(json)?;
        if value.get("schemaVersion").and_then(|v| v.as_u64()) != Some(SCHEMA_VERSION) {
            return Err(ManifestError::SchemaVersion);
        }
        // Parsed again from the bytes so that duplicate keys are rejected.
        let raw: Raw = serde_json::from_slice(bytes).map_err(json)?;
        debug_assert_eq!(raw.schema_version, SCHEMA_VERSION);

        let mut capabilities = BTreeSet::new();
        for capability in raw.capabilities {
            if !capabilities.insert(capability) {
                return Err(ManifestError::Duplicate(format!(
                    "capability {}",
                    capability.name()
                )));
            }
        }
        let manifest = Self {
            id: raw.id,
            name: raw.name,
            version: raw.version,
            engines: raw.engines,
            process: raw.process,
            activation: raw.activation,
            capabilities,
            net: raw.net,
            hooks: raw.hooks,
            contributes: raw.contributes,
        };
        manifest.validate()?;
        Ok(manifest)
    }

    /// Whether `engines.orbit` accepts this Orbit version.
    pub fn supports_orbit(&self, orbit: &Version) -> bool {
        VersionReq::parse(&self.engines.orbit).is_ok_and(|req| req.matches(orbit))
    }

    fn require(&self, capability: Capability, what: &str) -> Result<(), ManifestError> {
        if self.capabilities.contains(&capability) {
            return Ok(());
        }
        Err(ManifestError::MissingCapability {
            what: what.to_string(),
            capability: capability.name(),
        })
    }

    fn validate(&self) -> Result<(), ManifestError> {
        if !is_valid_id(&self.id) {
            return Err(ManifestError::Id(self.id.clone()));
        }
        if !is_valid_version(&self.version) {
            return Err(ManifestError::Version(self.version.clone()));
        }
        if !is_label(&self.name) {
            return Err(ManifestError::Contribution("invalid plugin name".into()));
        }
        VersionReq::parse(&self.engines.orbit)
            .map_err(|e| ManifestError::Engines(format!("orbit: {e}")))?;
        if self.engines.plugin_api != PLUGIN_API {
            return Err(ManifestError::Engines(format!(
                "pluginApi must be {PLUGIN_API:?}"
            )));
        }
        if let Some(process) = &self.process {
            if process.runtime == Runtime::Wasm {
                return Err(ManifestError::WasmReserved);
            }
            check_path(&process.entry)?;
            if process.runtime.is_unsandboxed() {
                self.require(
                    Capability::ProcessUnsandboxed,
                    "a node, python or native process",
                )?;
            }
        }
        self.validate_net()?;
        self.validate_hooks()?;
        self.validate_contributions()?;
        self.validate_activation()
    }

    fn validate_net(&self) -> Result<(), ManifestError> {
        if !self.net.allow.is_empty() {
            self.require(Capability::NetAllowlist, "net.allow")?;
        } else if self.capabilities.contains(&Capability::NetAllowlist) {
            return Err(ManifestError::Net("net:allowlist needs net.allow".into()));
        }
        let mut seen = BTreeSet::new();
        for rule in &self.net.allow {
            if !is_valid_net_rule(rule) {
                return Err(ManifestError::Net(format!(
                    "{rule:?} is not a public host:port"
                )));
            }
            if !seen.insert(rule) {
                return Err(ManifestError::Duplicate(format!("net rule {rule}")));
            }
        }
        Ok(())
    }

    fn validate_hooks(&self) -> Result<(), ManifestError> {
        let mut seen = BTreeSet::new();
        for hook in &self.hooks {
            if self.process.is_none() {
                return Err(ManifestError::Hook("hooks need a process".into()));
            }
            self.require(hook.point.capability(), "a hook")?;
            if !seen.insert(hook.point) {
                return Err(ManifestError::Duplicate(format!("hook {:?}", hook.point)));
            }
            if let Some(ms) = hook.timeout_ms {
                if ms == 0 || ms > MAX_HOOK_TIMEOUT_MS {
                    return Err(ManifestError::Hook(format!(
                        "timeoutMs must be 1 to {MAX_HOOK_TIMEOUT_MS}"
                    )));
                }
            }
            // A failing guard must never let the tool through silently.
            if hook.point == HookPoint::ToolGuard && hook.on_failure == Some(OnFailure::Continue) {
                return Err(ManifestError::Hook(
                    "tool.guard cannot continue on failure".into(),
                ));
            }
        }
        Ok(())
    }

    fn validate_contributions(&self) -> Result<(), ManifestError> {
        let c = &self.contributes;
        if !c.commands.is_empty() {
            self.require(Capability::Commands, "contributes.commands")?;
        }
        if !c.tabs.is_empty() {
            self.require(Capability::UiTab, "contributes.tabs")?;
        }
        if !c.companions.is_empty() {
            self.require(Capability::UiCompanion, "contributes.companions")?;
        }
        if !c.status_bar.is_empty() {
            self.require(Capability::UiStatusbar, "contributes.statusBar")?;
        }
        if c.status_bar.len() > MAX_STATUS_ITEMS {
            return Err(ManifestError::Contribution(format!(
                "at most {MAX_STATUS_ITEMS} status bar items"
            )));
        }
        for item in &c.status_bar {
            if !is_label(&item.text) || item.text.chars().count() > MAX_STATUS_TEXT {
                return Err(ManifestError::Contribution(format!(
                    "status bar text of {:?}",
                    item.id
                )));
            }
            let unknown = item
                .command
                .as_ref()
                .filter(|id| !c.commands.iter().any(|command| command.id == **id));
            if let Some(id) = unknown {
                return Err(ManifestError::Contribution(format!(
                    "status bar command {id:?}"
                )));
            }
        }
        if let Some(panel) = &c.sidebar {
            self.require(Capability::UiSidebar, "contributes.sidebar")?;
            if !is_label(&panel.title) || !sidebar::has_visible_text(&panel.title) {
                return Err(ManifestError::Contribution("sidebar title".into()));
            }
            sidebar::check_nodes(&panel.nodes, &|id| {
                c.commands.iter().any(|command| command.id == id)
            })
            .map_err(|e| ManifestError::Contribution(format!("sidebar: {e}")))?;
        }
        let items = c
            .commands
            .iter()
            .map(|i| ("command", &i.id, Some(&i.title)))
            .chain(c.tabs.iter().map(|i| ("tab", &i.id, Some(&i.title))))
            .chain(c.companions.iter().map(|i| ("companion", &i.id, None)))
            .chain(c.status_bar.iter().map(|i| ("status item", &i.id, None)));
        let mut seen = BTreeSet::new();
        for (kind, id, title) in items {
            if !is_contribution_id(id) || title.is_some_and(|t| !is_label(t)) {
                return Err(ManifestError::Contribution(format!("{kind} {id:?}")));
            }
            if !seen.insert((kind, id)) {
                return Err(ManifestError::Duplicate(format!("{kind} {id}")));
            }
        }
        if c.tabs.len() > MAX_TABS {
            return Err(ManifestError::Contribution(format!(
                "at most {MAX_TABS} tabs"
            )));
        }
        for tab in &c.tabs {
            check_path(&tab.entry)?;
            if !tab.entry.ends_with(".html") || !sidebar::has_visible_text(&tab.title) {
                return Err(ManifestError::Contribution(format!(
                    "tab {:?} needs a visible title and an .html entry",
                    tab.id
                )));
            }
            sidebar::check_nodes(&tab.fallback, &|id| {
                c.commands.iter().any(|command| command.id == id)
            })
            .map_err(|e| ManifestError::Contribution(format!("tab fallback: {e}")))?;
        }
        for companion in &c.companions {
            check_path(&companion.entry)?;
        }
        Ok(())
    }

    fn validate_activation(&self) -> Result<(), ManifestError> {
        for event in &self.activation {
            let known = match event.split_once(':') {
                Some(("onCommand", id)) => self.contributes.commands.iter().any(|c| c.id == id),
                Some(("onHook", name)) => HookPoint::from_name(name)
                    .is_some_and(|point| self.hooks.iter().any(|h| h.point == point)),
                _ => false,
            };
            if !known {
                return Err(ManifestError::Activation(event.clone()));
            }
        }
        Ok(())
    }
}

/// Whether `path` is relative and stays inside the plugin on every platform.
pub(crate) fn is_safe_path(path: &str) -> bool {
    check_path(path).is_ok()
}

/// Device names Windows refuses as a file name, with or without an extension.
pub(crate) fn is_reserved_name(segment: &str) -> bool {
    let stem = segment.split('.').next().unwrap_or_default();
    let stem = stem.trim_end_matches(' ').to_ascii_lowercase();
    matches!(stem.as_str(), "con" | "prn" | "aux" | "nul")
        || ["com", "lpt"].iter().any(|p| {
            stem.strip_prefix(p)
                .is_some_and(|n| n.len() == 1 && n.as_bytes()[0].is_ascii_digit())
        })
}

fn is_dns_label(label: &str) -> bool {
    !label.is_empty()
        && label.len() <= 63
        && !label.starts_with('-')
        && !label.ends_with('-')
        && label
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// A lowercase reverse-DNS id such as `dev.example.focus-buddy`.
pub fn is_valid_id(id: &str) -> bool {
    id.len() <= 128 && id.contains('.') && id.split('.').all(is_dns_label) && !is_reserved_name(id)
}

/// A semantic version, which is also safe as a folder name.
pub fn is_valid_version(version: &str) -> bool {
    version.len() <= 64 && Version::parse(version).is_ok()
}

fn is_contribution_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
}

fn is_label(text: &str) -> bool {
    !text.trim().is_empty() && text.chars().count() <= 80 && !text.chars().any(char::is_control)
}

/// Accepts only a relative, forward-slash path that stays inside the plugin on
/// every platform.
fn check_path(path: &str) -> Result<(), ManifestError> {
    let safe = !path.is_empty()
        && path.len() <= 240
        && !path.contains(['\\', ':'])
        && !path.chars().any(char::is_control)
        && path.split('/').all(|part| {
            // Also rejects "", "." and "..", which Windows would otherwise trim.
            !part.is_empty() && !part.ends_with(['.', ' ']) && !is_reserved_name(part)
        });
    if safe {
        Ok(())
    } else {
        Err(ManifestError::Path(path.to_string()))
    }
}

/// `host:port` with a public DNS name: no wildcard, scheme, path or IP literal.
fn is_valid_net_rule(rule: &str) -> bool {
    let Some((host, port)) = rule.rsplit_once(':') else {
        return false;
    };
    let port_ok = port.bytes().all(|b| b.is_ascii_digit())
        && !port.starts_with('0')
        && port.parse::<u16>().is_ok();
    let last = host.rsplit('.').next().unwrap_or_default();
    port_ok
        && host.len() <= 253
        && host.contains('.')
        && host.split('.').all(is_dns_label)
        && host.parse::<IpAddr>().is_err()
        // Rejects short and hexadecimal IPv4 forms such as 127.1 or 0x7f.0x1.
        && last.starts_with(|c: char| c.is_ascii_lowercase())
        && !last.starts_with("0x")
        && !matches!(last, "local" | "localhost" | "internal")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn base() -> Value {
        json!({
            "schemaVersion": 1,
            "id": "dev.example.focus-buddy",
            "name": "Focus Buddy",
            "version": "1.0.0",
            "engines": { "orbit": ">=0.110.0", "pluginApi": "1" },
            "process": { "runtime": "deno", "entry": "main.ts" },
            "activation": ["onCommand:buddy.open", "onHook:prompt.transform"],
            "capabilities": ["ai:pre_prompt", "events:read", "ui:tab", "ui:companion",
                             "commands", "storage", "net:allowlist"],
            "net": { "allow": ["api.example.com:443"] },
            "hooks": [{ "point": "prompt.transform", "timeoutMs": 1000, "onFailure": "continue" }],
            "contributes": {
                "commands": [{ "id": "buddy.open", "title": "Open Focus Buddy" }],
                "tabs": [{ "id": "main", "title": "Focus Buddy", "entry": "ui/index.html" }],
                "companions": [{ "id": "buddy", "renderer": "sprite", "entry": "buddy/atlas.json" }]
            }
        })
    }

    fn with(pointer: &str, value: Value) -> Result<Manifest, ManifestError> {
        let mut manifest = base();
        *manifest.pointer_mut(pointer).expect("pointer") = value;
        Manifest::parse(manifest.to_string().as_bytes())
    }

    #[test]
    fn parses_the_example_from_the_spec() {
        let manifest = Manifest::parse(base().to_string().as_bytes()).unwrap();
        assert_eq!(manifest.id, "dev.example.focus-buddy");
        assert!(manifest.supports_orbit(&Version::new(0, 114, 0)));
        assert!(!manifest.supports_orbit(&Version::new(0, 109, 0)));
    }

    #[test]
    fn a_sidebar_needs_its_capability_and_only_runs_own_commands() {
        let panel = json!({ "title": "Buddy", "nodes": [
            { "type": "button", "label": "Open", "command": "buddy.open" }
        ] });
        let mut manifest = base();
        manifest["contributes"]["sidebar"] = panel;
        let parse = |m: &Value| Manifest::parse(m.to_string().as_bytes());
        assert!(matches!(
            parse(&manifest),
            Err(ManifestError::MissingCapability { .. })
        ));
        manifest["capabilities"]
            .as_array_mut()
            .unwrap()
            .push(json!("ui:sidebar"));
        assert!(parse(&manifest).is_ok());
        manifest["contributes"]["sidebar"]["title"] = json!("\u{200b}");
        assert!(matches!(
            parse(&manifest),
            Err(ManifestError::Contribution(_))
        ));
        manifest["contributes"]["sidebar"]["title"] = json!("Buddy");
        manifest["contributes"]["sidebar"]["nodes"][0]["command"] = json!("other.run");
        assert!(matches!(
            parse(&manifest),
            Err(ManifestError::Contribution(_))
        ));
    }

    #[test]
    fn tabs_are_limited_and_strict() {
        let tab = |id: &str| json!({ "id": id, "title": "T", "entry": "ui/index.html" });
        let tabs = |n: usize| (0..n).map(|i| tab(&format!("t{i}"))).collect::<Vec<_>>();
        assert!(with("/contributes/tabs", json!(tabs(MAX_TABS))).is_ok());
        assert!(with("/contributes/tabs", json!(tabs(MAX_TABS + 1))).is_err());
        for (field, value) in [
            ("entry", json!("ui/index.js")),
            ("entry", json!("../index.html")),
            ("entry", json!("/index.html")),
            ("title", json!("\u{200b}")),
            ("icon", json!("x")),
            (
                "fallback",
                json!([{ "type": "button", "label": "Go", "command": "other.run" }]),
            ),
            ("fallback", json!([{ "type": "iframe" }])),
        ] {
            let mut bad = tab("main");
            bad[field] = value;
            assert!(with("/contributes/tabs", json!([bad])).is_err(), "{field}");
        }
        let mut good = tab("main");
        good["fallback"] = json!([{ "type": "button", "label": "Go", "command": "buddy.open" }]);
        assert!(with("/contributes/tabs", json!([good])).is_ok());
    }

    #[test]
    fn rejects_other_schema_versions() {
        for version in [json!(0), json!(2), json!("1")] {
            assert_eq!(
                with("/schemaVersion", version),
                Err(ManifestError::SchemaVersion)
            );
        }
    }

    #[test]
    fn rejects_unknown_and_duplicate_capabilities_and_fields() {
        let unknown = with("/capabilities", json!(["fs:everything"]));
        assert!(matches!(unknown, Err(ManifestError::Json(_))));
        let twice = with("/capabilities", json!(["storage", "storage"]));
        assert!(matches!(twice, Err(ManifestError::Duplicate(_))));
        let extra = with(
            "/process",
            json!({"runtime": "deno", "entry": "a.ts", "args": []}),
        );
        assert!(matches!(extra, Err(ManifestError::Json(_))));
        let text = base().to_string().replacen('{', r#"{"name":"Other","#, 1);
        assert!(matches!(
            Manifest::parse(text.as_bytes()),
            Err(ManifestError::Json(_))
        ));
    }

    #[test]
    fn rejects_bad_ids_and_versions() {
        for id in [
            "",
            "buddy",
            "Dev.Example",
            "dev..x",
            "../x.y",
            "dev.example/x",
            "con.example",
            "a.-b",
        ] {
            assert!(
                matches!(with("/id", json!(id)), Err(ManifestError::Id(_))),
                "{id}"
            );
        }
        for version in ["", "1.0", "v1.0.0", "1.0.0/..", "../1.0.0"] {
            let result = with("/version", json!(version));
            assert!(
                matches!(result, Err(ManifestError::Version(_))),
                "{version}"
            );
        }
    }

    #[test]
    fn rejects_path_traversal_in_every_entry() {
        let paths = [
            "",
            "/etc/passwd",
            "../main.ts",
            "a/../../b",
            "./a",
            "a//b",
            "a\\..\\b",
            "C:/x",
            "a/.. /b",
            "a/nul.ts",
        ];
        for pointer in [
            "/process/entry",
            "/contributes/tabs/0/entry",
            "/contributes/companions/0/entry",
        ] {
            for path in paths {
                let result = with(pointer, json!(path));
                assert!(
                    matches!(result, Err(ManifestError::Path(_))),
                    "{pointer} {path:?}"
                );
            }
        }
    }

    #[test]
    fn checks_engines() {
        let range = with("/engines/orbit", json!("soon"));
        assert!(matches!(range, Err(ManifestError::Engines(_))));
        let api = with("/engines/pluginApi", json!("2"));
        assert!(matches!(api, Err(ManifestError::Engines(_))));
    }

    #[test]
    fn checks_net_rules() {
        for rule in [
            "api.example.com",
            "https://api.example.com:443",
            "*.example.com:443",
            "example.com:0",
            "example.com:65536",
            "localhost:80",
            "a.localhost:80",
            "printer.local:80",
            "127.0.0.1:80",
            "127.1:80",
            "0x7f.0x1:80",
            "[::1]:80",
            "api.example.com:443/path",
            "API.example.com:443",
        ] {
            let result = with("/net/allow", json!([rule]));
            assert!(matches!(result, Err(ManifestError::Net(_))), "{rule}");
        }
        let empty = with("/net/allow", json!([]));
        assert!(matches!(empty, Err(ManifestError::Net(_))));
        let ungranted = with(
            "/capabilities",
            json!(["ai:pre_prompt", "commands", "ui:tab", "ui:companion"]),
        );
        assert!(matches!(
            ungranted,
            Err(ManifestError::MissingCapability { .. })
        ));
    }

    #[test]
    fn unsandboxed_runtimes_need_the_capability() {
        for runtime in ["node", "python", "native"] {
            let denied = with("/process/runtime", json!(runtime));
            assert!(
                matches!(denied, Err(ManifestError::MissingCapability { .. })),
                "{runtime}"
            );

            let mut manifest = base();
            manifest["process"]["runtime"] = json!(runtime);
            manifest["capabilities"]
                .as_array_mut()
                .unwrap()
                .push(json!("process:unsandboxed"));
            assert!(Manifest::parse(manifest.to_string().as_bytes()).is_ok());
        }
    }

    #[test]
    fn wasm_is_reserved() {
        let result = with("/process/runtime", json!("wasm"));
        assert_eq!(result, Err(ManifestError::WasmReserved));
    }

    #[test]
    fn hooks_need_their_capability_and_sane_limits() {
        let guard = with("/hooks", json!([{ "point": "tool.guard" }]));
        assert!(matches!(
            guard,
            Err(ManifestError::MissingCapability { .. })
        ));
        for ms in [0, MAX_HOOK_TIMEOUT_MS + 1] {
            let result = with("/hooks/0/timeoutMs", json!(ms));
            assert!(matches!(result, Err(ManifestError::Hook(_))), "{ms}");
        }
        let mut manifest = base();
        manifest["capabilities"]
            .as_array_mut()
            .unwrap()
            .push(json!("ai:tool_guard"));
        manifest["hooks"] = json!([{ "point": "tool.guard", "onFailure": "continue" }]);
        manifest["activation"] = json!([]);
        let open = Manifest::parse(manifest.to_string().as_bytes());
        assert!(matches!(open, Err(ManifestError::Hook(_))));
    }

    #[test]
    fn every_feature_needs_its_own_capability() {
        let missing = |pointer: &str, value: Value, dropped: &str| {
            let mut manifest = base();
            *manifest.pointer_mut(pointer).unwrap() = value;
            manifest["capabilities"]
                .as_array_mut()
                .unwrap()
                .retain(|c| c != dropped);
            match Manifest::parse(manifest.to_string().as_bytes()) {
                Err(ManifestError::MissingCapability { capability, .. }) => capability,
                other => panic!("{dropped}: {other:?}"),
            }
        };
        for name in [
            "ai:pre_prompt",
            "commands",
            "ui:tab",
            "ui:companion",
            "net:allowlist",
        ] {
            assert_eq!(missing("/name", json!("A"), name), name);
        }
        // Holding another hook capability is not enough.
        for (point, name) in [
            ("prompt.context", "ai:pre_prompt"),
            ("response.observe", "ai:post_response"),
            ("tool.guard", "ai:tool_guard"),
            ("flow.node.before", "flow:hooks"),
            ("flow.node.after", "flow:hooks"),
        ] {
            let hooks = json!([{ "point": point }]);
            assert_eq!(missing("/hooks", hooks, name), name, "{point}");
        }
    }

    #[test]
    fn rejects_duplicate_ids() {
        for (pointer, what) in [
            ("/hooks", "hook PromptTransform"),
            ("/net/allow", "net rule api.example.com:443"),
            ("/contributes/commands", "command buddy.open"),
            ("/contributes/tabs", "tab main"),
            ("/contributes/companions", "companion buddy"),
        ] {
            let mut manifest = base();
            let list = manifest.pointer_mut(pointer).unwrap();
            let first = list[0].clone();
            list.as_array_mut().unwrap().push(first);
            assert_eq!(
                Manifest::parse(manifest.to_string().as_bytes()),
                Err(ManifestError::Duplicate(what.into()))
            );
        }
        // The same id in two kinds of contribution is not a conflict.
        assert!(with("/contributes/tabs/0/id", json!("buddy")).is_ok());
    }

    #[test]
    fn hooks_need_a_process() {
        let result = with("/process", Value::Null);
        assert_eq!(
            result,
            Err(ManifestError::Hook("hooks need a process".into()))
        );
    }

    #[test]
    fn activation_must_point_at_something_declared() {
        for event in ["onStartup", "onCommand:missing", "onHook:tool.guard"] {
            let result = with("/activation", json!([event]));
            assert!(
                matches!(result, Err(ManifestError::Activation(_))),
                "{event}"
            );
        }
    }

    #[test]
    fn rejects_oversized_manifests() {
        let bytes = vec![b' '; MAX_MANIFEST_BYTES + 1];
        assert_eq!(Manifest::parse(&bytes), Err(ManifestError::TooLarge));
    }

    #[test]
    fn status_bar_items_are_validated() {
        let parse = |capabilities: &[&str], items: serde_json::Value| {
            let manifest = serde_json::json!({
                "schemaVersion": 1, "id": "dev.example.a", "name": "A", "version": "1.0.0",
                "engines": { "orbit": "*", "pluginApi": "1" },
                "capabilities": capabilities,
                "contributes": { "statusBar": items },
            });
            Manifest::parse(manifest.to_string().as_bytes())
        };
        let item = |id: &str, text: &str| serde_json::json!({ "id": id, "text": text });
        let ui = ["ui:statusbar"];
        assert!(parse(&ui, serde_json::json!([item("a", "ok")])).is_ok());
        assert!(parse(&[], serde_json::json!([item("a", "ok")])).is_err());
        let long = "x".repeat(MAX_STATUS_TEXT + 1);
        assert!(parse(&ui, serde_json::json!([item("a", &long)])).is_err());
        let many: Vec<_> = ["a", "b", "c", "d"].map(|id| item(id, "x")).into();
        assert!(parse(&ui, many.into()).is_err());
        let twice = serde_json::json!([item("a", "x"), item("a", "y")]);
        assert!(parse(&ui, twice).is_err());
        let unknown = serde_json::json!([{ "id": "a", "text": "x", "command": "nope" }]);
        assert!(parse(&ui, unknown).is_err());
    }
}
