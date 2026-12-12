use super::native_file::{read_regular, save_state, validate_portable_slug};
use super::{Harness, Library};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

const REGISTRY: &str = "native-roots.json";

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RegisteredRoot {
    pub harness: Harness,
    pub name: String,
    pub path: PathBuf,
}

pub(super) fn registered(home: &Path) -> Result<Vec<RegisteredRoot>> {
    let path = home.join(".harnesskit").join(REGISTRY);
    read_regular(&path)?
        .map(|text| serde_json::from_str(&text))
        .transpose()
        .context("Invalid native root registry")
        .map(Option::unwrap_or_default)
}

pub(super) fn builtin_root(harness: Harness, selector: &str) -> bool {
    selector == "default"
        || selector
            == match harness {
                Harness::Claude => "claude_config_dir",
                Harness::Codex => "codex_home",
                Harness::Opencode => "opencode_config_dir",
                Harness::Hermes => "hermes_home",
                // No environment variable moves it; only "default" exists.
                Harness::Antigravity => "default",
            }
}

impl Library {
    pub fn register_root(&self, home: &Path, mut root: RegisteredRoot) -> Result<RegisteredRoot> {
        let _lock = self.lock()?;
        validate_portable_slug(&root.name, 64)?;
        ensure!(
            ![
                "default",
                "claude_config_dir",
                "codex_home",
                "opencode_config_dir",
                "hermes_home"
            ]
            .iter()
            .any(|value| root.name.eq_ignore_ascii_case(value)),
            "Reserved native root name"
        );
        ensure!(
            root.path.is_absolute(),
            "Native root must be an absolute path"
        );
        ensure!(
            fs::symlink_metadata(&root.path)?.file_type().is_dir(),
            "Native root must be a regular directory"
        );
        root.path = dunce::canonicalize(&root.path)?;
        let markers: &[&str] = match root.harness {
            Harness::Claude => &["settings.json", "CLAUDE.md"],
            Harness::Codex => &["config.toml"],
            Harness::Opencode => &["opencode.json", "opencode.jsonc"],
            Harness::Hermes => &["config.yaml", "SOUL.md"],
            Harness::Antigravity => &["mcp_config.json"],
        };
        ensure!(
            markers
                .iter()
                .any(|name| fs::symlink_metadata(root.path.join(name))
                    .is_ok_and(|metadata| metadata.file_type().is_file())),
            "Directory lacks an expected native configuration file"
        );
        let mut roots = registered(home)?;
        ensure!(
            !roots.iter().any(|entry| entry.harness == root.harness
                && entry.name.eq_ignore_ascii_case(&root.name)),
            "A root with this name is already registered"
        );
        ensure!(
            !super::inventory::discover_at(home)?.iter().any(|entry| {
                entry.selector.harness == root.harness
                    && crate::paths_equal(&entry.path, &root.path)
            }),
            "This native configuration root is already discovered"
        );
        roots.push(root.clone());
        save_state(&self.data_dir().join(REGISTRY), &roots)?;
        Ok(root)
    }

    pub fn unregister_root(&self, home: &Path, harness: Harness, name: &str) -> Result<bool> {
        let _lock = self.lock()?;
        let mut roots = registered(home)?;
        let before = roots.len();
        roots.retain(|entry| entry.harness != harness || entry.name != name);
        if roots.len() == before {
            return Ok(false);
        }
        save_state(&self.data_dir().join(REGISTRY), &roots)?;
        Ok(true)
    }
}
