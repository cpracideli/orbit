//! Foundation of the Orbit plugin platform.
//!
//! This crate reads, decides and runs plugin processes; it never draws anything.
//! Only [`supervisor`] starts a process.
//!
//! - [`archive`]: safe unpacking of a plugin zip file.
//! - [`assets`]: the files a plugin tab may load, and the headers they are served with.
//! - [`bridge`]: the messages between a plugin tab and Orbit.
//! - [`companion`]: what a native companion shows and the assets it is drawn from.
//! - [`manifest`]: strict parsing of `plugin.json`, `schemaVersion` 1.
//! - [`events`]: the statuses and ids a plugin may subscribe to.
//! - [`gallery`]: the index of installable plugins.
//! - [`github`]: pinned downloads from GitHub releases and commits.
//! - [`grants`]: what the user approved, bound to the exact plugin content.
//! - [`hooks`]: the AI hook contract and the pipeline that runs it.
//! - [`safe_mode`]: whether plugins may be looked at at all.
//! - [`scaffold`]: the files of a new plugin.
//! - [`scan`]: discovery under `<config>/plugins/<id>/<version>/`.
//! - [`store`]: installing, disabling and removing plugins.
//! - [`storage`]: the JSON data a plugin may keep.
//! - [`sidebar`]: the nodes of the native sidebar and their limits.
//! - [`rpc`]: the JSON-RPC 2.0 messages exchanged with a plugin process.
//! - [`update`]: newer releases of plugins installed from GitHub.
//! - [`supervisor`]: starts, stops and watches the approved plugin processes.

pub mod archive;
pub mod assets;
pub mod bridge;
pub mod companion;
pub mod events;
pub mod gallery;
pub mod github;
pub mod grants;
pub mod hooks;
mod imports;
pub mod manifest;
mod process;
pub mod rpc;
pub mod safe_mode;
pub mod scaffold;
pub mod scan;
pub mod sidebar;
pub mod storage;
pub mod store;
pub mod supervisor;
pub mod update;

pub use companion::{CompanionReducer, CompanionSnapshot, CompanionState};
pub use events::{AgentState, EventHub, EventName, PluginEvent};
pub use grants::{Grant, GrantStatus, GrantStore};
pub use manifest::{Capability, Manifest, ManifestError};
pub use rpc::Message;
pub use safe_mode::{safe_mode, SafeModeReason};
pub use scan::{inspect, scan, Plugin, Rejected, ScanReport};
pub use supervisor::{Event, EventKind, SendError, StartError, Supervisor};
