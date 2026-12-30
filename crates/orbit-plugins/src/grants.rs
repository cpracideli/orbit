//! What the user approved for each plugin.
//!
//! A grant is bound to the id, version, content SHA-256 and capability set, so
//! changed files or a new capability disable the plugin until approved again.
//! The caller persists the store, outside the plugin folders.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::manifest::Capability;
use crate::scan::Plugin;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Grant {
    pub id: String,
    pub version: String,
    /// Lowercase hexadecimal SHA-256 of the plugin folder.
    pub sha256: String,
    pub capabilities: BTreeSet<Capability>,
}

/// Whether a discovered plugin may be activated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GrantStatus {
    Approved,
    /// Never approved in this version.
    NotApproved,
    /// The files differ from the approved ones.
    ContentChanged,
    /// Asks for more than was approved.
    NewCapabilities(Vec<Capability>),
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GrantStore {
    #[serde(default)]
    grants: Vec<Grant>,
}

impl GrantStore {
    /// Records that the user approved exactly this plugin.
    pub fn approve(&mut self, plugin: &Plugin) {
        let manifest = &plugin.manifest;
        self.revoke(&manifest.id, &manifest.version);
        self.grants.push(Grant {
            id: manifest.id.clone(),
            version: manifest.version.clone(),
            sha256: plugin.sha256.clone(),
            capabilities: manifest.capabilities.clone(),
        });
    }

    /// Forgets the approval of one version.
    pub fn revoke(&mut self, id: &str, version: &str) {
        self.grants.retain(|g| g.id != id || g.version != version);
    }

    /// Forgets the approval of every version of a plugin. Returns whether any
    /// approval existed.
    pub fn revoke_all(&mut self, id: &str) -> bool {
        let before = self.grants.len();
        self.grants.retain(|g| g.id != id);
        self.grants.len() != before
    }

    /// Whether some approval exists for any version of `id`.
    pub fn has_any(&self, id: &str) -> bool {
        self.grants.iter().any(|g| g.id == id)
    }

    /// Whether some approval includes `capability`. Says nothing about the files on disk.
    pub fn any_with(&self, capability: Capability) -> bool {
        self.grants
            .iter()
            .any(|g| g.capabilities.contains(&capability))
    }

    /// Whether this exact plugin is approved and may use `capability`.
    pub fn allows(&self, plugin: &Plugin, capability: Capability) -> bool {
        self.status(plugin) == GrantStatus::Approved
            && plugin.manifest.capabilities.contains(&capability)
    }

    pub fn status(&self, plugin: &Plugin) -> GrantStatus {
        let manifest = &plugin.manifest;
        let Some(grant) = self
            .grants
            .iter()
            .find(|g| g.id == manifest.id && g.version == manifest.version)
        else {
            return GrantStatus::NotApproved;
        };
        let new: Vec<_> = manifest
            .capabilities
            .difference(&grant.capabilities)
            .copied()
            .collect();
        if !new.is_empty() {
            GrantStatus::NewCapabilities(new)
        } else if grant.sha256 != plugin.sha256 {
            GrantStatus::ContentChanged
        } else {
            GrantStatus::Approved
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::Manifest;

    fn plugin(version: &str, sha256: &str, capabilities: &str) -> Plugin {
        let json = format!(
            r#"{{"schemaVersion":1,"id":"dev.example.a","name":"A","version":"{version}",
                "engines":{{"orbit":"*","pluginApi":"1"}},"capabilities":{capabilities}}}"#
        );
        Plugin {
            manifest: Manifest::parse(json.as_bytes()).unwrap(),
            sha256: sha256.to_string(),
            dir: Default::default(),
        }
    }

    #[test]
    fn approval_is_bound_to_version_hash_and_capabilities() {
        let approved = plugin("1.0.0", "aa", r#"["storage"]"#);
        let mut store = GrantStore::default();
        assert_eq!(store.status(&approved), GrantStatus::NotApproved);
        store.approve(&approved);
        assert_eq!(store.status(&approved), GrantStatus::Approved);

        assert_eq!(
            store.status(&plugin("1.0.1", "aa", r#"["storage"]"#)),
            GrantStatus::NotApproved
        );
        assert_eq!(
            store.status(&plugin("1.0.0", "bb", r#"["storage"]"#)),
            GrantStatus::ContentChanged
        );
        assert_eq!(
            store.status(&plugin("1.0.0", "aa", r#"["storage","events:read"]"#)),
            GrantStatus::NewCapabilities(vec![Capability::EventsRead])
        );

        store.revoke("dev.example.a", "1.0.0");
        assert_eq!(store.status(&approved), GrantStatus::NotApproved);
    }

    #[test]
    fn store_round_trips_and_rejects_unknown_capabilities() {
        let mut store = GrantStore::default();
        store.approve(&plugin("1.0.0", "aa", r#"["storage"]"#));
        let text = serde_json::to_string(&store).unwrap();
        assert_eq!(serde_json::from_str::<GrantStore>(&text).unwrap(), store);
        let tampered = text.replace("storage", "everything");
        assert!(serde_json::from_str::<GrantStore>(&tampered).is_err());
    }
}
