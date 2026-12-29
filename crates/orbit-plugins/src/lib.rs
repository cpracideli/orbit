//! Foundation of the Orbit plugin platform.
//!
//! This crate reads and decides; it never runs plugin code, spawns a process or
//! draws anything.
//!
//! - [`manifest`]: strict parsing of `plugin.json`, `schemaVersion` 1.
//! - [`grants`]: what the user approved, bound to the exact plugin content.
//! - [`safe_mode`]: whether plugins may be looked at at all.
//! - [`scan`]: discovery under `<config>/plugins/<id>/<version>/`.

pub mod grants;
pub mod manifest;
pub mod safe_mode;
pub mod scan;

pub use grants::{Grant, GrantStatus, GrantStore};
pub use manifest::{Capability, Manifest, ManifestError};
pub use safe_mode::{safe_mode, SafeModeReason};
pub use scan::{scan, Plugin, Rejected, ScanReport};
