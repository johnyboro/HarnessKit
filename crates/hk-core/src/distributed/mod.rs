//! Profile-aware inventory and identities for the distributed library.

mod agent_rules;
mod antigravity_mcp;
mod backups;
mod bindings;
mod builtin;
mod claude_mcp;
mod codex_mcp;
mod config_sync;
mod documents;
mod hermes_mcp;
mod hermes_yaml;
mod inventory;
mod items;
mod json_mcp;
mod library;
mod merge;
mod native_file;
mod nodes;
mod opencode_mcp;
mod peer;
mod preferences;
mod remote_mcp;
mod roots;
mod settings_projection;
mod setups;
mod skill_deployment;
mod skill_groups;

pub use agent_rules::{Access, AccessKind, AgentRules};
pub use backups::{Backup, save_extension as back_up_extension};
pub use bindings::{Binding, BindingRequest, Reconciliation};
pub use documents::{
    DocumentAction, DocumentReport, DocumentRequest, DocumentReview, DocumentStatus,
};
pub use inventory::{DiscoveredAsset, DiscoveredRoot, discover};
pub use items::{Exchange, Host, ItemRequest, ItemsReport, ItemsResponse};
pub use library::{
    EnvironmentAssignments, EnvironmentOverview, Library, LibraryDiff, LibraryEdit,
    LibraryEditKind, LibraryHistoryEntry, LibrarySetup, LibrarySnapshot,
};
pub use nodes::{LOCAL_ONLY_COMMANDS, NewNode, NodeRegistry, NodeStatus, NodeView, RemoteAccess};
pub use peer::{PeerQuery, PeerStatus, STATUS_PATH as PEER_STATUS_PATH, query_peer};
pub use preferences::{PreferenceAction, PreferenceReport, PreferenceStatus};
pub use roots::RegisteredRoot;
pub use setups::{FileView, SetupView, Share, ShareKind};
pub use skill_groups::{SkillAction, SkillGroupPlan, SkillReference, SkillReviewRequest};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Harness {
    Claude,
    Codex,
    Opencode,
    Hermes,
    Antigravity,
}

impl std::str::FromStr for Harness {
    type Err = anyhow::Error;

    fn from_str(name: &str) -> Result<Self> {
        match name.to_ascii_lowercase().as_str() {
            "claude" => Ok(Self::Claude),
            "codex" => Ok(Self::Codex),
            "opencode" => Ok(Self::Opencode),
            "hermes" => Ok(Self::Hermes),
            "antigravity" => Ok(Self::Antigravity),
            _ => anyhow::bail!("Expected claude, codex, opencode, hermes, or antigravity"),
        }
    }
}

/// A local address. A library profile is bound to an address per environment.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RootSelector {
    pub harness: Harness,
    pub root: String,
    pub native_profile: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssetKind {
    Settings,
    Config,
    Instructions,
    CustomAgent,
    Command,
    Hook,
    Mcp,
    Plugin,
}

/// Shared identity, independent of a machine's root name and absolute paths.
/// Paths in manifests still require validation against the adapter allowlist.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct AssetIdentity {
    pub library_id: Uuid,
    pub profile_id: Uuid,
    pub harness: Harness,
    pub kind: AssetKind,
    pub relative_path: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvironmentIdentity {
    pub id: Uuid,
    pub name: String,
}

impl EnvironmentIdentity {
    pub fn load(data_dir: &Path) -> Result<Option<Self>> {
        let path = data_dir.join("environment.json");
        match std::fs::read(&path) {
            Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes).with_context(|| {
                format!("Invalid environment identity at {}", path.display())
            })?)),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error).with_context(|| format!("Reading {}", path.display())),
        }
    }

    /// Concurrent initializations converge on the first successful creation.
    pub fn initialize(data_dir: &Path, name: &str) -> Result<Self> {
        let name = name.trim();
        ensure!(!name.is_empty(), "An environment name is required");
        if let Some(identity) = Self::load(data_dir)? {
            ensure!(
                identity.name == name,
                "Already identified as {}",
                identity.name
            );
            return Ok(identity);
        }
        std::fs::create_dir_all(data_dir)?;
        let identity = Self {
            id: Uuid::new_v4(),
            name: name.to_owned(),
        };
        let mut pending = tempfile::NamedTempFile::new_in(data_dir)?;
        serde_json::to_writer_pretty(&mut pending, &identity)?;
        pending.write_all(b"\n")?;
        pending.as_file().sync_all()?;
        match pending.persist_noclobber(data_dir.join("environment.json")) {
            Ok(_) => Ok(identity),
            Err(error) if error.error.kind() == ErrorKind::AlreadyExists => {
                let existing = Self::load(data_dir)?.context("Environment identity disappeared")?;
                ensure!(
                    existing.name == name,
                    "Already identified as {}",
                    existing.name
                );
                Ok(existing)
            }
            Err(error) => Err(error.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn antigravity_is_a_setup_without_profiles() {
        assert_eq!(
            "Antigravity".parse::<Harness>().unwrap(),
            Harness::Antigravity
        );
        assert_eq!(
            setups::parse_setup("antigravity").unwrap(),
            (Harness::Antigravity, None)
        );
        assert!(setups::parse_setup("antigravity@work").is_err());
        assert_eq!(
            setups::setup_id(Harness::Antigravity, "Antigravity"),
            "antigravity"
        );
        assert_eq!(
            serde_json::to_string(&Harness::Antigravity).unwrap(),
            "\"antigravity\""
        );
    }

    #[test]
    fn identity_is_persistent_and_corruption_does_not_replace_it() {
        let data = tempfile::tempdir().unwrap();
        assert!(EnvironmentIdentity::load(data.path()).unwrap().is_none());
        let first = EnvironmentIdentity::initialize(data.path(), "Work").unwrap();
        assert_eq!(
            EnvironmentIdentity::initialize(data.path(), "Work").unwrap(),
            first
        );
        assert!(EnvironmentIdentity::initialize(data.path(), "Other").is_err());
        let path = data.path().join("environment.json");
        std::fs::write(&path, "broken").unwrap();
        assert!(EnvironmentIdentity::initialize(data.path(), "Work").is_err());
        assert_eq!(std::fs::read_to_string(path).unwrap(), "broken");
    }
}
