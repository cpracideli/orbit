//! Settings > Plugins: what is installed, what each plugin may do, and installing from a folder.
//!
//! Nothing here runs plugin code. Disk work (scanning, inspecting, approving, removing) happens
//! off the UI thread: [`update`] returns an [`Effect`] that the app turns into a task. A plugin is
//! only approved from the Permissions Review dialog. Everything a plugin wrote is sanitized before
//! it is drawn.

use std::path::{Path, PathBuf};

use iced::widget::{
    button, column, container, horizontal_space, row, scrollable, text, text_input, toggler,
};
use iced::{Alignment, Element, Length};
use orbit_plugins::{
    inspect, scan, store, Capability, GrantStatus, GrantStore, Plugin, Rejected, SafeModeReason,
};
use semver::Version;

use crate::cli_plugin::clean;
use crate::icons::{self, Icon};
use crate::theme::{self, ThemeTokens};

pub const PATH_INPUT_ID: &str = "orbit-settings-plugin-path";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Enabled,
    Disabled,
    /// Changed, asking for more, or a new version of an approved plugin.
    NeedsReview,
}

/// One installed plugin: the version that runs, or the highest one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub plugin: Plugin,
    pub status: Status,
}

impl Entry {
    fn id(&self) -> &str {
        &self.plugin.manifest.id
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Loaded {
    pub entries: Vec<Entry>,
    pub rejected: Vec<Rejected>,
    pub error: Option<String>,
}

/// Picks one row per plugin id. `scan` lists the versions of an id together.
fn entries(plugins: Vec<Plugin>, grants: &GrantStore) -> Vec<Entry> {
    let mut found: std::collections::BTreeMap<String, Entry> = Default::default();
    for plugin in plugins {
        let id = plugin.manifest.id.clone();
        let status = match grants.status(&plugin) {
            GrantStatus::Approved => Status::Enabled,
            GrantStatus::NotApproved if !grants.has_any(&id) => Status::Disabled,
            _ => Status::NeedsReview,
        };
        let rank = |e: &Entry| {
            (
                e.status == Status::Enabled,
                Version::parse(&e.plugin.manifest.version).ok(),
            )
        };
        let entry = Entry { plugin, status };
        if found
            .get(&id)
            .is_none_or(|other| rank(&entry) > rank(other))
        {
            found.insert(id, entry);
        }
    }
    found.into_values().collect()
}

/// Reads the installed plugins. Slow: call it off the UI thread. It runs in Safe Mode too, so
/// that a plugin can still be reviewed and removed; reading a manifest runs nothing.
pub fn load(config_dir: &Path, orbit: &Version) -> Loaded {
    let report = scan(config_dir, orbit, None);
    let (grants, error) = match store::load_grants(config_dir) {
        Ok(grants) => (grants, None),
        Err(e) => (GrantStore::default(), Some(e)),
    };
    Loaded {
        entries: entries(report.plugins, &grants),
        rejected: report.rejected,
        error,
    }
}

/// The plugin id a rejected folder belongs to, if it can be removed from here.
fn rejected_id(config_dir: &Path, path: &Path) -> Option<String> {
    let relative = path.strip_prefix(config_dir.join("plugins")).ok()?;
    let id = relative.components().next()?.as_os_str().to_str()?;
    orbit_plugins::manifest::is_valid_id(id).then(|| id.to_string())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Dialog {
    Review {
        plugin: Box<Plugin>,
        /// Already approved: the dialog offers to disable it.
        enabled: bool,
        /// The folder to install it from.
        source: Option<PathBuf>,
    },
    Install {
        path: String,
        error: Option<String>,
        /// The request the manifest is being read for.
        reading: Option<u64>,
    },
    Remove {
        id: String,
        name: String,
    },
}

#[derive(Debug, Clone, Default)]
pub struct PluginsState {
    /// `None` until the first scan ends.
    pub loaded: Option<Loaded>,
    pub dialog: Option<Dialog>,
    pub error: Option<String>,
    /// A change is being written.
    pub busy: bool,
    /// The latest scan asked for; older answers are dropped.
    generation: u64,
    requests: u64,
}

impl PluginsState {
    /// The number of the next scan.
    pub fn next_scan(&mut self) -> u64 {
        self.generation += 1;
        self.generation
    }

    fn entry(&self, id: &str) -> Option<&Entry> {
        self.loaded.as_ref()?.entries.iter().find(|e| e.id() == id)
    }

    fn review(&mut self, id: &str) {
        if let Some(entry) = self.entry(id) {
            self.dialog = Some(Dialog::Review {
                plugin: Box::new(entry.plugin.clone()),
                enabled: entry.status == Status::Enabled,
                source: None,
            });
        }
    }
}

#[derive(Debug, Clone)]
pub enum Msg {
    Loaded(u64, Loaded),
    /// Turns Safe Mode on (`true`) or off.
    SafeMode(bool),
    OpenInstall,
    Path(String),
    Browse,
    Browsed(Option<PathBuf>),
    ReadManifest,
    Inspected(u64, PathBuf, Result<Box<Plugin>, String>),
    Review(String),
    Toggle(String, bool),
    /// The user allowed what the dialog shows.
    Approve,
    Disable(String),
    AskRemove(String, String),
    ConfirmRemove,
    CloseDialog,
    Done(Result<(), String>),
}

/// A change to the installed plugins.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    Install(PathBuf, Box<Plugin>),
    Approve(Box<Plugin>),
    Disable(String),
    Remove(String),
}

impl Change {
    /// Writes it. Slow: call it off the UI thread.
    pub fn apply(&self, config_dir: &Path, orbit: &Version) -> Result<(), String> {
        match self {
            Self::Install(source, plugin) => {
                store::install(config_dir, source, plugin, orbit).map(|_| ())
            }
            Self::Approve(plugin) => store::approve(config_dir, plugin, orbit),
            Self::Disable(id) => store::disable(config_dir, id),
            Self::Remove(id) => store::remove(config_dir, id),
        }
    }
}

/// What the app has to do after a message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    None,
    FocusPath,
    SetSafeMode(bool),
    Browse,
    Inspect(u64, PathBuf),
    Change(Change),
    /// A change ended: scan again and tell the plugin worker.
    Reload,
}

pub fn update(state: &mut PluginsState, msg: Msg) -> Effect {
    match msg {
        Msg::Loaded(generation, loaded) => {
            if generation == state.generation {
                state.loaded = Some(loaded);
            }
        }
        Msg::SafeMode(on) => return Effect::SetSafeMode(on),
        Msg::OpenInstall => {
            state.error = None;
            state.dialog = Some(Dialog::Install {
                path: String::new(),
                error: None,
                reading: None,
            });
            return Effect::FocusPath;
        }
        Msg::Path(value) => {
            if let Some(Dialog::Install {
                path,
                error,
                reading,
            }) = &mut state.dialog
            {
                *path = value;
                *error = None;
                *reading = None;
            }
        }
        Msg::Browse => return Effect::Browse,
        Msg::Browsed(Some(folder)) => {
            return update(state, Msg::Path(folder.display().to_string()));
        }
        Msg::Browsed(None) => {}
        Msg::ReadManifest => {
            if let Some(Dialog::Install {
                path,
                error,
                reading,
            }) = &mut state.dialog
            {
                let folder = PathBuf::from(path.trim());
                if reading.is_some() {
                } else if !folder.is_absolute() {
                    *error = Some("Enter the full path of a plugin folder.".into());
                } else {
                    state.requests += 1;
                    *reading = Some(state.requests);
                    *error = None;
                    return Effect::Inspect(state.requests, folder);
                }
            }
        }
        Msg::Inspected(request, folder, result) => {
            if let Some(Dialog::Install { error, reading, .. }) = &mut state.dialog {
                if *reading == Some(request) {
                    *reading = None;
                    match result {
                        Ok(plugin) => {
                            state.dialog = Some(Dialog::Review {
                                plugin,
                                enabled: false,
                                source: Some(folder),
                            });
                        }
                        Err(e) => *error = Some(clean(&e)),
                    }
                }
            }
        }
        Msg::Review(id) => state.review(&id),
        Msg::Toggle(id, true) => state.review(&id),
        Msg::Toggle(id, false) => return update(state, Msg::Disable(id)),
        Msg::Approve => {
            if state.busy {
                return Effect::None;
            }
            if let Some(Dialog::Review {
                plugin,
                enabled: false,
                source,
            }) = state.dialog.clone()
            {
                state.dialog = None;
                state.busy = true;
                state.error = None;
                return Effect::Change(match source {
                    Some(source) => Change::Install(source, plugin),
                    None => Change::Approve(plugin),
                });
            }
        }
        Msg::Disable(id) => {
            if !state.busy {
                state.dialog = None;
                state.busy = true;
                state.error = None;
                return Effect::Change(Change::Disable(id));
            }
        }
        Msg::AskRemove(id, name) => state.dialog = Some(Dialog::Remove { id, name }),
        Msg::ConfirmRemove => {
            if state.busy {
                return Effect::None;
            }
            if let Some(Dialog::Remove { id, .. }) = state.dialog.take() {
                state.busy = true;
                state.error = None;
                return Effect::Change(Change::Remove(id));
            }
        }
        Msg::CloseDialog => state.dialog = None,
        Msg::Done(result) => {
            state.busy = false;
            state.error = result.err().map(|e| clean(&e));
            return Effect::Reload;
        }
    }
    Effect::None
}

/// Reads the manifest of a folder the user wants to install.
pub fn read_folder(folder: &Path, orbit: &Version) -> Result<Box<Plugin>, String> {
    inspect(folder, orbit).map(Box::new)
}

/// Title, description and whether it can change something.
fn scope(capability: Capability) -> (&'static str, &'static str, bool) {
    use Capability as C;
    match capability {
        C::AiPrePrompt => (
            "Change your prompts",
            "Reads and rewrites the prompts Orbit sends to agents, and adds context.",
            true,
        ),
        C::AiPostResponse => (
            "Read agent responses",
            "Gets the full text of agent responses, with secrets masked.",
            false,
        ),
        C::AiToolGuard => (
            "Block or question agent tools",
            "Sees tool names and raw arguments; can deny a call or make Orbit ask you first, \
             never approve one.",
            true,
        ),
        C::EventsRead => (
            "Watch agent status",
            "Status changes and IDs only, never content.",
            false,
        ),
        C::UiTab => ("Show a tab", "Draws its own tab inside Orbit.", false),
        C::UiSidebar => (
            "Show a sidebar panel",
            "Draws a panel in the sidebar.",
            false,
        ),
        C::UiCompanion => ("Show a companion", "Draws a character inside Orbit.", false),
        C::UiStatusbar => (
            "Show status bar items",
            "Adds short texts to the status bar.",
            false,
        ),
        C::Commands => (
            "Add commands",
            "Adds entries to the Command Palette that run the plugin.",
            false,
        ),
        C::Storage => (
            "Keep its own data",
            "Stores up to 5 MiB in a folder of its own.",
            false,
        ),
        C::NetAllowlist => (
            "Use the network",
            "Connects to the hosts its manifest lists.",
            true,
        ),
        C::FsWorkspaceRead => (
            "Read workspace files",
            "Reads files of the open project.",
            false,
        ),
        C::FlowHooks => (
            "Change Flow steps",
            "Reads and changes the prompts and summaries of Flow steps.",
            true,
        ),
        C::AgentsPrompt => (
            "Send prompts to agents",
            "Can queue follow-up prompts for an agent.",
            true,
        ),
        C::ProcessUnsandboxed => (
            "Run without a sandbox",
            "Its process runs as you, with your files and your network.",
            true,
        ),
    }
}

/// The sensitive permissions a plugin did not ask for.
fn not_granted(plugin: &Plugin) -> String {
    use Capability as C;
    let missing: Vec<&str> = [
        C::AiPrePrompt,
        C::AiPostResponse,
        C::AiToolGuard,
        C::AgentsPrompt,
        C::FsWorkspaceRead,
        C::NetAllowlist,
    ]
    .into_iter()
    .filter(|c| !plugin.manifest.capabilities.contains(c))
    .map(|c| scope(c).0)
    .collect();
    if missing.is_empty() {
        return String::new();
    }
    let limit = if plugin
        .manifest
        .capabilities
        .contains(&C::ProcessUnsandboxed)
    {
        " This only limits Orbit's own API, not a process with full access."
    } else {
        ""
    };
    format!("Not granted: {}.{limit}", missing.join(", ").to_lowercase())
}

fn label<'a>(value: impl ToString, size: u16, color: iced::Color) -> iced::widget::Text<'a> {
    text(value.to_string())
        .size(size)
        .color(color)
        .wrapping(text::Wrapping::WordOrGlyph)
}

fn pill<'a, M: 'a>(value: &str, color: iced::Color, tokens: ThemeTokens) -> Element<'a, M> {
    container(text(value.to_string()).size(11).color(color))
        .padding([2, 7])
        .style(move |_| container::Style {
            border: iced::Border {
                color: tokens.line2,
                width: 1.0,
                radius: 6.0.into(),
            },
            ..Default::default()
        })
        .into()
}

fn notice<'a, M: 'a>(
    title: Option<&str>,
    body: &str,
    color: iced::Color,
    tokens: ThemeTokens,
) -> Element<'a, M> {
    let mut content = column![].spacing(2);
    if let Some(title) = title {
        content = content.push(label(title, 13, color).font(tokens.font_semibold()));
    }
    content = content.push(label(body, 12, tokens.text_secondary));
    container(content)
        .padding([8, 12])
        .width(Length::Fill)
        .style(move |_| container::Style {
            border: iced::Border {
                color,
                width: 1.0,
                radius: 8.0.into(),
            },
            ..Default::default()
        })
        .into()
}

/// The page body. `safe_mode` says why plugins are off, if they are.
pub fn view<'a>(
    state: &'a PluginsState,
    safe_mode: Option<SafeModeReason>,
    config_dir: &Path,
    tokens: ThemeTokens,
) -> Element<'a, Msg> {
    let count = state.loaded.as_ref().map_or_else(
        || "Looking for plugins…".to_string(),
        |l| {
            let enabled = l
                .entries
                .iter()
                .filter(|e| safe_mode.is_none() && e.status == Status::Enabled)
                .count();
            format!("{enabled} of {} enabled", l.entries.len())
        },
    );
    let safe: Element<'a, Msg> = match safe_mode {
        Some(SafeModeReason::Flag) => label("Forced by --no-plugins", 12, tokens.warning).into(),
        Some(SafeModeReason::Environment) => {
            label("Forced by ORBIT_NO_PLUGINS=1", 12, tokens.warning).into()
        }
        _ => toggler(safe_mode.is_some())
            .label("Safe Mode")
            .text_size(12)
            .size(18)
            .on_toggle(Msg::SafeMode)
            .style(theme::switch)
            .into(),
    };
    let head = row![
        label(count, 12, tokens.text_muted).width(Length::Fill),
        safe,
        button(text("Install from Folder").size(12))
            .padding([6, 12])
            .style(theme::primary_button)
            .on_press_maybe((!state.busy).then_some(Msg::OpenInstall)),
    ]
    .spacing(16)
    .align_y(Alignment::Center);
    let mut page = column![head].spacing(12).width(Length::Fill);
    if safe_mode.is_some() {
        page = page.push(notice(
            None,
            "Safe Mode is on. Every third-party plugin is paused; your settings are kept.",
            tokens.warning,
            tokens,
        ));
    }
    let load_error = state.loaded.as_ref().and_then(|l| l.error.as_deref());
    for error in state.error.as_deref().into_iter().chain(load_error) {
        page = page.push(notice(None, &clean(error), tokens.danger, tokens));
    }
    let Some(loaded) = &state.loaded else {
        return page.into();
    };
    if loaded.entries.is_empty() && loaded.rejected.is_empty() {
        page = page.push(
            container(
                column![
                    icons::icon(Icon::Zap, 22.0, tokens.text_muted),
                    label("No plugins installed", 14, tokens.text_primary)
                        .font(tokens.font_medium()),
                    label(
                        "Install one from a folder on this computer. Nothing runs until you allow it.",
                        12,
                        tokens.text_muted
                    ),
                ]
                .spacing(8)
                .align_x(Alignment::Center),
            )
            .width(Length::Fill)
            .center_x(Length::Fill)
            .padding([40, 16]),
        );
    }
    let mut list = column![].width(Length::Fill);
    for entry in &loaded.entries {
        list = list.push(crate::settings_ui::hairline()).push(plugin_row(
            entry,
            safe_mode.is_some(),
            state.busy,
            tokens,
        ));
    }
    for rejected in &loaded.rejected {
        list = list
            .push(crate::settings_ui::hairline())
            .push(rejected_row(rejected, config_dir, state.busy, tokens));
    }
    page.push(list).into()
}

fn link<'a>(value: &'a str, danger: bool, press: Option<Msg>) -> iced::widget::Button<'a, Msg> {
    let style = if danger {
        theme::danger_ghost_button
    } else {
        theme::secondary_button
    };
    button(text(value).size(12))
        .padding([4, 10])
        .style(style)
        .on_press_maybe(press)
}

fn plugin_row<'a>(
    entry: &'a Entry,
    paused: bool,
    busy: bool,
    tokens: ThemeTokens,
) -> Element<'a, Msg> {
    let manifest = &entry.plugin.manifest;
    let id = manifest.id.clone();
    let name = clean(&manifest.name);
    let (status, color) = match entry.status {
        _ if paused => ("Paused", tokens.warning),
        Status::Enabled => ("Enabled", tokens.success),
        Status::Disabled => ("Disabled", tokens.text_muted),
        Status::NeedsReview => ("Needs review", tokens.warning),
    };
    let title = column![
        label(&name, 14, tokens.text_primary).font(tokens.font_semibold()),
        label(
            format!("v{} · {}", clean(&manifest.version), clean(&manifest.id)),
            11,
            tokens.text_muted
        ),
    ]
    .spacing(2)
    .width(Length::Fill);
    let toggle_id = id.clone();
    let mut switch = toggler(entry.status == Status::Enabled)
        .size(18)
        .style(theme::switch);
    if !busy {
        switch = switch.on_toggle(move |on| Msg::Toggle(toggle_id.clone(), on));
    }
    let pills = manifest
        .capabilities
        .iter()
        .fold(row![].spacing(6), |pills, c| {
            let color = if *c == Capability::ProcessUnsandboxed {
                tokens.warning
            } else {
                tokens.text_secondary
            };
            pills.push(pill(c.name(), color, tokens))
        })
        .wrap();
    column![
        row![title, label(status, 12, color), switch]
            .spacing(12)
            .align_y(Alignment::Center),
        pills,
        row![
            link(
                "Review permissions",
                false,
                (!busy).then(|| Msg::Review(id.clone()))
            ),
            link("Remove", true, (!busy).then_some(Msg::AskRemove(id, name))),
        ]
        .spacing(8),
    ]
    .spacing(8)
    .padding([12, 0])
    .into()
}

fn rejected_row<'a>(
    rejected: &'a Rejected,
    config_dir: &Path,
    busy: bool,
    tokens: ThemeTokens,
) -> Element<'a, Msg> {
    let shown = rejected
        .path
        .strip_prefix(config_dir)
        .unwrap_or(&rejected.path);
    let mut content = column![
        row![
            label(clean(&shown.display().to_string()), 13, tokens.text_primary).width(Length::Fill),
            label("Not loaded", 12, tokens.danger),
        ]
        .spacing(12),
        label(clean(&rejected.reason), 12, tokens.text_secondary),
    ]
    .spacing(6)
    .padding([12, 0]);
    content = match rejected_id(config_dir, &rejected.path) {
        Some(id) => content.push(row![link(
            "Remove",
            true,
            (!busy).then(|| Msg::AskRemove(id.clone(), id))
        )]),
        None => content.push(label("Delete it by hand.", 12, tokens.text_muted)),
    };
    content.into()
}

/// The open dialog. `max_height` is what its scrolling part may take.
pub fn view_dialog<'a>(
    state: &'a PluginsState,
    safe_mode: bool,
    max_height: f32,
    tokens: ThemeTokens,
) -> Option<Element<'a, Msg>> {
    let cancel = |value: &'static str| link(value, false, Some(Msg::CloseDialog));
    let primary = |value: &'static str, press: Option<Msg>| {
        button(text(value).size(12))
            .padding([4, 12])
            .style(theme::primary_button)
            .on_press_maybe(press)
    };
    let (title, subtitle, body, actions): (String, String, Element<'a, Msg>, _) =
        match state.dialog.as_ref()? {
            Dialog::Review {
                plugin, enabled, ..
            } => {
                let manifest = &plugin.manifest;
                let mut body = column![].spacing(10);
                if manifest
                    .capabilities
                    .contains(&Capability::ProcessUnsandboxed)
                {
                    body = body.push(notice(
                        Some("Full access to your computer"),
                        "This plugin runs as a normal program. It can read and change any file \
                         you can, whatever is listed below. Only allow code you trust.",
                        tokens.danger,
                        tokens,
                    ));
                }
                if manifest.capabilities.contains(&Capability::AiPrePrompt) {
                    body = body.push(notice(
                        None,
                        "Prompt transforms see the raw text of your prompts, secrets included.",
                        tokens.warning,
                        tokens,
                    ));
                }
                if safe_mode && !enabled {
                    body = body.push(notice(
                        None,
                        "Safe Mode is on: the plugin stays paused until you turn it off.",
                        tokens.warning,
                        tokens,
                    ));
                }
                for capability in &manifest.capabilities {
                    let (name, about, changes) = scope(*capability);
                    let about = match (capability, &manifest.net) {
                        (Capability::NetAllowlist, net) => {
                            format!("{about} Hosts: {}", clean(&net.allow.join(", ")))
                        }
                        _ => about.to_string(),
                    };
                    body = body.push(
                        column![
                            row![
                                label(name, 13, tokens.text_primary)
                                    .font(tokens.font_medium())
                                    .width(Length::Fill),
                                if changes {
                                    pill("Can change", tokens.warning, tokens)
                                } else {
                                    pill("Read / show", tokens.text_secondary, tokens)
                                },
                            ]
                            .spacing(8),
                            label(about, 12, tokens.text_muted),
                        ]
                        .spacing(2),
                    );
                }
                let missing = not_granted(plugin);
                if !missing.is_empty() {
                    body = body.push(label(missing, 12, tokens.text_muted));
                }
                let actions = if *enabled {
                    row![
                        link(
                            "Disable plugin",
                            true,
                            (!state.busy).then(|| Msg::Disable(manifest.id.clone()))
                        ),
                        primary("Done", Some(Msg::CloseDialog)),
                    ]
                } else {
                    row![
                        cancel("Cancel"),
                        primary("Allow and enable", (!state.busy).then_some(Msg::Approve)),
                    ]
                };
                let title = if *enabled {
                    "Permissions"
                } else {
                    "Review permissions"
                };
                let hash: String = plugin.sha256.chars().take(12).collect();
                (
                    format!("{title}: {}", clean(&manifest.name)),
                    format!(
                        "v{} · {} · SHA-256 {hash}\n{}",
                        clean(&manifest.version),
                        clean(&manifest.id),
                        if *enabled {
                            "Currently enabled."
                        } else {
                            "Nothing runs until you allow it."
                        }
                    ),
                    body.into(),
                    actions,
                )
            }
            Dialog::Install {
                path,
                error,
                reading,
            } => {
                let mut body = column![
                    label("Plugin folder", 12, tokens.text_secondary),
                    row![
                        text_input("/path/to/plugin", path)
                            .id(text_input::Id::new(PATH_INPUT_ID))
                            .on_input(Msg::Path)
                            .on_submit(Msg::ReadManifest)
                            .size(13)
                            .padding([6, 10])
                            .style(theme::command_input_style),
                        link("Browse…", false, Some(Msg::Browse)),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                    label(
                        "The folder must contain plugin.json. Installing from GitHub or a zip \
                         file comes later.",
                        12,
                        tokens.text_muted
                    ),
                ]
                .spacing(8);
                if let Some(error) = error {
                    body = body.push(notice(None, error, tokens.danger, tokens));
                }
                let read = if reading.is_some() {
                    primary("Reading…", None)
                } else {
                    primary(
                        "Read manifest",
                        (!path.trim().is_empty()).then_some(Msg::ReadManifest),
                    )
                };
                (
                    "Install from folder".to_string(),
                    "You review its permissions before anything is installed.".to_string(),
                    body.into(),
                    row![cancel("Cancel"), read],
                )
            }
            Dialog::Remove { id, name } => (
                format!("Remove {}?", clean(name)),
                clean(id),
                label(
                    "Deletes every installed version and withdraws its approval. \
                     Saved plugin data is kept.",
                    13,
                    tokens.text_secondary,
                )
                .into(),
                row![
                    cancel("Cancel"),
                    button(text("Remove").size(12))
                        .padding([4, 12])
                        .style(theme::danger_button)
                        .on_press_maybe((!state.busy).then_some(Msg::ConfirmRemove)),
                ],
            ),
        };
    let card = column![
        column![
            label(title, 16, tokens.text_primary).font(tokens.font_semibold()),
            label(subtitle, 12, tokens.text_muted),
        ]
        .spacing(4),
        container(
            scrollable(container(body).padding(iced::Padding {
                right: 10.0,
                ..iced::Padding::ZERO
            }))
            .direction(theme::thin_scroll())
            .style(theme::subtle_scrollbar)
        )
        .max_height(max_height),
        row![horizontal_space(), actions.spacing(8)],
    ]
    .spacing(14);
    Some(
        container(card)
            .padding(20)
            .max_width(480)
            .style(theme::palette_card)
            .into(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbit_plugins::manifest::Manifest;

    fn plugin(id: &str, version: &str, sha256: &str) -> Plugin {
        let json = format!(
            r#"{{"schemaVersion":1,"id":"{id}","name":"A","version":"{version}",
                "engines":{{"orbit":"*","pluginApi":"1"}},"capabilities":["storage"]}}"#
        );
        Plugin {
            manifest: Manifest::parse(json.as_bytes()).unwrap(),
            sha256: sha256.into(),
            dir: Default::default(),
        }
    }

    fn state_with(status: Status) -> PluginsState {
        PluginsState {
            loaded: Some(Loaded {
                entries: vec![Entry {
                    plugin: plugin("dev.example.a", "1.0.0", "aa"),
                    status,
                }],
                ..Loaded::default()
            }),
            ..PluginsState::default()
        }
    }

    #[test]
    fn one_row_per_plugin_with_its_status() {
        let mut grants = GrantStore::default();
        let old = plugin("dev.example.a", "1.0.0", "aa");
        let new = plugin("dev.example.a", "2.0.0", "bb");
        let other = plugin("dev.example.b", "1.0.0", "cc");
        let rows = entries(vec![old.clone(), new.clone(), other.clone()], &grants);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].plugin.manifest.version, "2.0.0");
        assert_eq!(rows[0].status, Status::Disabled);

        // The approved version is the one that runs, so it is the one shown.
        grants.approve(&old);
        let rows = entries(vec![old.clone(), new.clone()], &grants);
        assert_eq!((rows[0].status, &rows[0].plugin), (Status::Enabled, &old));

        let changed = plugin("dev.example.a", "1.0.0", "dd");
        let rows = entries(vec![changed], &grants);
        assert_eq!(rows[0].status, Status::NeedsReview);
        // A new version of an approved plugin asks for review.
        let rows = entries(vec![new], &grants);
        assert_eq!(rows[0].status, Status::NeedsReview);
    }

    #[test]
    fn nothing_is_approved_without_the_dialog() {
        let mut state = state_with(Status::Disabled);
        assert_eq!(update(&mut state, Msg::Approve), Effect::None);
        let id = "dev.example.a".to_string();
        assert_eq!(
            update(&mut state, Msg::Toggle(id.clone(), true)),
            Effect::None
        );
        assert!(matches!(
            state.dialog,
            Some(Dialog::Review { enabled: false, .. })
        ));
        assert!(matches!(
            update(&mut state, Msg::Approve),
            Effect::Change(Change::Approve(_))
        ));
        assert!(state.busy && state.dialog.is_none());
        // One change at a time.
        assert_eq!(update(&mut state, Msg::Disable(id.clone())), Effect::None);
        assert_eq!(update(&mut state, Msg::Done(Ok(()))), Effect::Reload);
        assert_eq!(
            update(&mut state, Msg::Toggle(id.clone(), false)),
            Effect::Change(Change::Disable(id))
        );
    }

    #[test]
    fn a_folder_is_read_then_reviewed_then_installed() {
        let mut state = PluginsState::default();
        update(&mut state, Msg::OpenInstall);
        update(&mut state, Msg::Path("relative".into()));
        assert_eq!(update(&mut state, Msg::ReadManifest), Effect::None);
        let folder = std::env::temp_dir();
        update(&mut state, Msg::Path(folder.display().to_string()));
        let Effect::Inspect(request, path) = update(&mut state, Msg::ReadManifest) else {
            panic!("expected a read");
        };
        let found = Box::new(plugin("dev.example.a", "1.0.0", "aa"));
        // An answer to an older request is dropped.
        update(
            &mut state,
            Msg::Inspected(request - 1, path.clone(), Ok(found.clone())),
        );
        assert!(matches!(state.dialog, Some(Dialog::Install { .. })));
        update(&mut state, Msg::Inspected(request, path, Ok(found)));
        assert!(matches!(
            update(&mut state, Msg::Approve),
            Effect::Change(Change::Install(..))
        ));
    }

    #[test]
    fn late_scans_are_dropped_and_rejected_folders_are_named() {
        let mut state = PluginsState::default();
        let old = state.next_scan();
        let new = state.next_scan();
        update(&mut state, Msg::Loaded(old, Loaded::default()));
        assert!(state.loaded.is_none());
        update(&mut state, Msg::Loaded(new, Loaded::default()));
        assert!(state.loaded.is_some());

        let config = std::env::temp_dir();
        let inside = config.join("plugins").join("dev.example.a").join("1.0.0");
        assert_eq!(
            rejected_id(&config, &inside).as_deref(),
            Some("dev.example.a")
        );
        assert_eq!(rejected_id(&config, &config.join("plugins")), None);
        assert_eq!(rejected_id(&config, Path::new("/elsewhere")), None);
    }

    #[test]
    fn install_disable_approve_and_remove_work_end_to_end_and_keep_data() {
        let config = tempfile::tempdir().unwrap();
        let source = tempfile::tempdir().unwrap();
        let orbit = Version::new(0, 123, 0);
        let manifest = r#"{
            "schemaVersion": 1,
            "id": "dev.example.flow",
            "name": "Flow Helper",
            "version": "1.0.0",
            "engines": { "orbit": "*", "pluginApi": "1" },
            "capabilities": ["storage", "ai:pre_prompt", "ai:tool_guard"]
        }"#;
        std::fs::write(source.path().join("plugin.json"), manifest).unwrap();

        // Install from folder -> inspect -> review -> allow and enable.
        let mut state = PluginsState::default();
        assert_eq!(update(&mut state, Msg::OpenInstall), Effect::FocusPath);
        update(&mut state, Msg::Browsed(Some(source.path().to_path_buf())));
        let Effect::Inspect(req, folder) = update(&mut state, Msg::ReadManifest) else {
            panic!("expected inspect");
        };
        let inspected = read_folder(&folder, &orbit);
        update(&mut state, Msg::Inspected(req, folder, inspected));
        let Effect::Change(install) = update(&mut state, Msg::Approve) else {
            panic!("expected install change");
        };
        install.apply(config.path(), &orbit).unwrap();
        assert_eq!(update(&mut state, Msg::Done(Ok(()))), Effect::Reload);

        let scan = state.next_scan();
        update(&mut state, Msg::Loaded(scan, load(config.path(), &orbit)));
        assert_eq!(
            state.entry("dev.example.flow").unwrap().status,
            Status::Enabled
        );

        // Disable -> toggling back on must open Review, never silently approve.
        let Effect::Change(disable) =
            update(&mut state, Msg::Toggle("dev.example.flow".into(), false))
        else {
            panic!("expected disable change");
        };
        disable.apply(config.path(), &orbit).unwrap();
        update(&mut state, Msg::Done(Ok(())));
        let scan = state.next_scan();
        update(&mut state, Msg::Loaded(scan, load(config.path(), &orbit)));
        assert_eq!(
            state.entry("dev.example.flow").unwrap().status,
            Status::Disabled
        );

        assert_eq!(
            update(&mut state, Msg::Toggle("dev.example.flow".into(), true)),
            Effect::None
        );
        let Effect::Change(reapprove) = update(&mut state, Msg::Approve) else {
            panic!("expected approve change");
        };
        reapprove.apply(config.path(), &orbit).unwrap();
        update(&mut state, Msg::Done(Ok(())));
        let scan = state.next_scan();
        update(&mut state, Msg::Loaded(scan, load(config.path(), &orbit)));
        assert_eq!(
            state.entry("dev.example.flow").unwrap().status,
            Status::Enabled
        );

        // Remove confirms via dialog, deletes installed files, and keeps plugin-data.
        let data = config
            .path()
            .join("plugin-data")
            .join("dev.example.flow")
            .join("storage.json");
        std::fs::create_dir_all(data.parent().unwrap()).unwrap();
        std::fs::write(&data, "{}").unwrap();
        assert_eq!(
            update(
                &mut state,
                Msg::AskRemove("dev.example.flow".into(), "Flow Helper".into())
            ),
            Effect::None
        );
        let Effect::Change(remove) = update(&mut state, Msg::ConfirmRemove) else {
            panic!("expected remove change");
        };
        remove.apply(config.path(), &orbit).unwrap();
        update(&mut state, Msg::Done(Ok(())));
        let loaded = load(config.path(), &orbit);
        assert!(loaded.entries.is_empty());
        assert!(data.is_file());

        // A broken folder with a valid plugin id can be removed safely; an invalid id cannot.
        let broken = config
            .path()
            .join("plugins")
            .join("dev.example.broken")
            .join("1.0.0");
        std::fs::create_dir_all(&broken).unwrap();
        std::fs::write(broken.join("plugin.json"), "{bad").unwrap();
        let bad_name = config.path().join("plugins").join("not-valid");
        std::fs::create_dir_all(&bad_name).unwrap();
        let loaded = load(config.path(), &orbit);
        assert_eq!(loaded.rejected.len(), 2);
        assert_eq!(
            rejected_id(config.path(), &broken).as_deref(),
            Some("dev.example.broken")
        );
        assert_eq!(rejected_id(config.path(), &bad_name), None);
        Change::Remove("dev.example.broken".into())
            .apply(config.path(), &orbit)
            .unwrap();
        assert!(!config
            .path()
            .join("plugins")
            .join("dev.example.broken")
            .exists());
        assert!(bad_name.is_dir());
    }
}
