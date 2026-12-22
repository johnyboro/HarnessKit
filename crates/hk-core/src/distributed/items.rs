//! Skills and MCP servers kept in step across machines.
//!
//! The library holds the desired state: each tracked item's on/off value and,
//! for skills, its files. Every machine decides for itself how much of that to
//! follow, through a per-item mode, and may override on/off locally.

use super::builtin;
use super::library::SyncPolicy;
use super::merge::{self, FileWrite, SharedItem, SharedState};
use super::setups::{self, FileView, SetupView, Share, ShareKind};
use super::{
    EnvironmentIdentity, Harness, Library, NodeRegistry,
    native_file::{save_state, save_state_if_changed},
};
use crate::adapter::{AgentAdapter, hermes::HermesAdapter};
use crate::models::{ConfigScope, Extension, ExtensionKind};
use crate::store::Store;
use crate::{deployer, manager, scanner};
use anyhow::{Context, Result, ensure};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use uuid::Uuid;

const LOCAL: &str = "items.json";
/// The background pass and requests from the page edit the same lists, so only
/// one of them runs at a time.
static SYNCING: Mutex<()> = Mutex::new(());
const MAX_FILES: usize = 200;
const MAX_FILE: u64 = 4 * 1024 * 1024;
const MAX_SKILL: u64 = 8 * 1024 * 1024;
/// More skills than this vanishing at once looks like an accident, not a choice.
const MAX_DELETIONS: usize = 3;

/// The running HarnessKit instance whose extensions are being synced.
pub struct Host<'a> {
    pub store: &'a Mutex<Store>,
    pub adapters: &'a [Box<dyn AgentAdapter>],
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Local {
    #[serde(default)]
    default_mode: SyncPolicy,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    default_share: Option<merge::Audience>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    seen_setups: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    setups: BTreeMap<String, LocalSetup>,
    #[serde(default)]
    items: BTreeMap<String, LocalItem>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct LocalSetup {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mode: Option<SyncPolicy>,
}

impl Local {
    fn setup_mode(&self, setup: &str) -> SyncPolicy {
        // Pause, don't erase previously chosen overrides.
        if self.default_mode == SyncPolicy::Untracked {
            return SyncPolicy::Untracked;
        }
        self.setups
            .get(setup)
            .and_then(|setup| setup.mode)
            .unwrap_or(self.default_mode)
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct LocalItem {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mode: Option<SyncPolicy>,
    /// This machine's own on/off choice, when it differs from the library's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    enabled: Option<bool>,
    /// Content last known to be the same here and in the library.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    base: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ItemRequest {
    List,
    Sync,
    Track {
        keys: Vec<String>,
    },
    Untrack {
        key: String,
    },
    SetMode {
        key: String,
        mode: SyncPolicy,
    },
    SetDefaultShare {
        share: ShareKind,
        #[serde(default)]
        machines: BTreeSet<Uuid>,
    },
    SetDefaultMode {
        mode: SyncPolicy,
        #[serde(default)]
        bulk: bool,
    },
    /// Replace this machine's copy with the library's.
    Apply {
        key: String,
    },
    /// Replace the library's copy with this machine's.
    Publish {
        key: String,
    },
    /// Turn an item on or off for every machine.
    /// Switch a skill or plugin of a named Hermes profile on or off.
    SetProfileExtension {
        setup: String,
        /// `skill` or `plugin`.
        target: String,
        name: String,
        enabled: bool,
    },
    SetEnabled {
        key: String,
        enabled: bool,
    },
    SetRemote {
        url: Option<String>,
        branch: Option<String>,
    },
    /// Who gets a setup.
    ShareSetup {
        setup: String,
        share: ShareKind,
        #[serde(default)]
        machines: BTreeSet<Uuid>,
    },
    /// Who gets one file; no `share` means "same as its setup".
    ShareFile {
        setup: String,
        path: String,
        #[serde(default)]
        share: Option<ShareKind>,
        #[serde(default)]
        machines: BTreeSet<Uuid>,
    },
    SetSetupMode {
        setup: String,
        mode: SyncPolicy,
    },
    /// No `mode` means "same as its setup".
    SetFileMode {
        setup: String,
        path: String,
        #[serde(default)]
        mode: Option<SyncPolicy>,
    },
    /// Delete skills here and for every machine that shares them.
    Delete {
        keys: Vec<String>,
    },
    /// Put a backed up skill back on this machine.
    Restore {
        id: String,
    },
    /// Throw away backups here: the named ones, or every one.
    ClearBackups {
        #[serde(default)]
        ids: Option<Vec<String>>,
    },
    /// Allow or block a skill or MCP server for one agent file.
    SetAccess {
        setup: String,
        path: String,
        target: super::agent_rules::AccessKind,
        name: String,
        #[serde(default)]
        access: Option<super::agent_rules::Access>,
    },
}

#[derive(Debug, Serialize)]
pub struct ItemView {
    pub key: String,
    pub kind: String,
    pub agent: String,
    pub name: String,
    pub mode: SyncPolicy,
    pub status: &'static str,
    pub installed: bool,
    pub enabled: bool,
    pub shared_enabled: bool,
    pub local_override: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub builtin: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Something installed here that is not in the library.
#[derive(Debug, Serialize)]
pub struct Candidate {
    pub key: String,
    pub kind: String,
    pub agent: String,
    pub name: String,
    /// `new`, or `deleted_elsewhere` when another machine deleted this skill.
    pub status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub builtin: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub enabled: bool,
}

#[derive(Debug, Serialize)]
pub struct Machine {
    pub id: Uuid,
    pub name: String,
}

#[derive(Debug, Serialize)]
pub struct ItemsReport {
    pub items: Vec<ItemView>,
    pub untracked: Vec<Candidate>,
    pub default_mode: SyncPolicy,
    pub default_share: Share,
    pub remote: Option<String>,
    pub revision: String,
    /// This machine's ID.
    pub machine: Option<Uuid>,
    pub machines: Vec<Machine>,
    pub setups: Vec<SetupView>,
    pub files: Vec<FileView>,
    pub agents: Vec<super::agent_rules::AgentRules>,
    /// Keys of plugins a harness installed by itself.
    pub builtin_plugins: Vec<String>,
    /// What each named Hermes profile has; these are not in the extension list.
    pub profile_extensions: Vec<ProfileExtension>,
    /// Skills that were removed or replaced here, newest first.
    pub backups: Vec<super::backups::Backup>,
}

#[derive(Debug, Serialize)]
pub struct ProfileExtension {
    pub setup: String,
    pub kind: &'static str,
    pub name: String,
    pub enabled: bool,
    pub builtin: bool,
}

/// The Hermes home whose configuration is in `root`.
fn hermes_at(root: &Path) -> HermesAdapter {
    HermesAdapter::at_root(crate::home_dir(), root.to_owned())
}

/// Switch a skill of a named Hermes profile on or off the way Hermes does.
fn toggle_profile_skill(skills: &Path, dir: &Path, name: &str, enabled: bool) -> Result<()> {
    let root = skills.parent().context("Invalid profile folder")?;
    deployer::set_hermes_skill_enabled(&root.join("config.yaml"), name, enabled)?;
    // One switched off by renaming its file is switched back on here.
    let renamed = dir.join("SKILL.md.disabled");
    if enabled && renamed.is_file() {
        fs::rename(renamed, dir.join("SKILL.md"))?;
    }
    Ok(())
}

/// Another machine can deliver changes while a list is being edited; start the
/// edit again on top of them.
fn retry<T>(mut work: impl FnMut() -> Result<T>) -> Result<T> {
    let mut attempts = 0;
    loop {
        match work() {
            Err(error) if attempts < 5 && format!("{error:#}").contains("Library changed") => {
                attempts += 1;
            }
            result => return result,
        }
    }
}

fn valid_part(part: &str) -> bool {
    !part.is_empty()
        && part.len() <= 128
        && !part.starts_with('.')
        && !part.contains(['/', '\\'])
        && !part.chars().any(char::is_control)
}

fn parse_key(key: &str) -> Result<(&str, &str, &str)> {
    let mut parts = key.splitn(3, '/');
    let (kind, agent, name) = (parts.next(), parts.next(), parts.next());
    match (kind, agent, name) {
        (Some(kind @ ("skill" | "mcp")), Some(agent), Some(name))
            if valid_part(agent) && valid_part(name) =>
        {
            Ok((kind, agent, name))
        }
        _ => anyhow::bail!("Unrecognized item"),
    }
}

/// `~/.agents/skills` is read by several agents at once, so a skill there is one
/// item, kept in that folder wherever it is installed.
const SHARED: &str = "shared";

fn in_shared_folder(skills_dir: &Path) -> bool {
    skills_dir.ends_with(Path::new(".agents").join("skills"))
}

/// One skill or MCP server present on this machine.
struct Installed {
    /// A skill's folder.
    dir: Option<PathBuf>,
    enabled: bool,
    /// HarnessKit's row, when it manages this one.
    id: Option<String>,
    builtin: Option<&'static str>,
}

fn builtin_state(
    manifests: &mut BTreeMap<PathBuf, BTreeMap<String, String>>,
    skills: &[PathBuf],
    name: &str,
    dir: &Path,
) -> Option<&'static str> {
    let root = skills.iter().find(|root| dir.starts_with(root))?;
    let original = manifests
        .entry(root.clone())
        .or_insert_with(|| builtin::manifest(root))
        .get(name)?;
    Some(builtin::state(dir, original))
}

/// Skills under one folder, including those grouped into category folders.
fn find_skills(dir: &Path, depth: usize, found: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        let name = entry.file_name();
        if !path.is_dir() || name.to_str().is_none_or(|name| name.starts_with('.')) {
            continue;
        }
        if path.join("SKILL.md").is_file() || path.join("SKILL.md.disabled").is_file() {
            found.push(path);
        } else if depth > 0 {
            find_skills(&path, depth - 1, found);
        }
    }
}

/// The name a skill declares, falling back to its folder's.
fn declared_name(dir: &Path) -> Option<String> {
    let text = fs::read_to_string(dir.join("SKILL.md"))
        .or_else(|_| fs::read_to_string(dir.join("SKILL.md.disabled")))
        .unwrap_or_default();
    text.lines()
        .take(30)
        .find_map(|line| line.strip_prefix("name:"))
        .map(|name| name.trim().trim_matches(['"', '\'']).to_owned())
        .filter(|name| !name.is_empty())
        .or_else(|| dir.file_name()?.to_str().map(str::to_owned))
}

/// The skills folder of each named Hermes profile.
fn hermes_profiles() -> BTreeMap<String, PathBuf> {
    setups::local_roots()
        .unwrap_or_default()
        .into_iter()
        .filter(|(id, _)| id.contains('@'))
        .map(|(id, root)| (id, root.path.join("skills")))
        .collect()
}

/// Global skills and MCP servers installed here, by item key.
fn installed(host: &Host<'_>) -> Result<BTreeMap<String, Installed>> {
    let rows = {
        let store = host.store.lock();
        let projects = store.list_project_tuples();
        store.sync_scan(&scanner::scan_all(host.adapters, &projects))?;
        store.list_extensions(None, None)?
    };
    let hermes: Vec<PathBuf> = host
        .adapters
        .iter()
        .filter(|adapter| adapter.name() == "hermes")
        .flat_map(|adapter| adapter.skill_dirs())
        .collect();
    let mut manifests = BTreeMap::new();
    let mut found = BTreeMap::new();
    for row in rows {
        let kind = match row.kind {
            ExtensionKind::Skill => "skill",
            ExtensionKind::Mcp => "mcp",
            _ => continue,
        };
        if !matches!(row.scope, ConfigScope::Global) || !valid_part(&row.name) {
            continue;
        }
        let dir = (kind == "skill").then(|| skill_dir(&row)).flatten();
        if kind == "skill" && dir.is_none() {
            continue;
        }
        let entry = |builtin| Installed {
            dir: dir.clone(),
            enabled: row.enabled,
            id: Some(row.id.clone()),
            builtin,
        };
        if let Some(dir) = &dir {
            // The entry may itself be a link to a folder kept elsewhere.
            let real = fs::canonicalize(dir).unwrap_or_else(|_| dir.clone());
            if [dir, &real]
                .iter()
                .any(|path| path.parent().is_some_and(in_shared_folder))
            {
                found
                    .entry(format!("skill/{SHARED}/{}", row.name))
                    .or_insert_with(|| entry(None));
                continue;
            }
        }
        for agent in &row.agents {
            if valid_part(agent) {
                let builtin = dir.as_deref().and_then(|dir| {
                    if agent == "hermes" {
                        builtin_state(&mut manifests, &hermes, &row.name, dir)
                    } else {
                        builtin::provided(dir).then_some(builtin::UNCHANGED)
                    }
                });
                found
                    .entry(format!("{kind}/{agent}/{}", row.name))
                    .or_insert_with(|| entry(builtin));
            }
        }
    }
    for (setup, skills) in hermes_profiles() {
        let disabled = skills
            .parent()
            .map(|root| hermes_at(root).disabled_skills())
            .unwrap_or_default();
        let mut dirs = Vec::new();
        find_skills(&skills, 2, &mut dirs);
        for dir in dirs {
            let Some(name) = declared_name(&dir).filter(|name| valid_part(name)) else {
                continue;
            };
            let builtin = builtin_state(&mut manifests, std::slice::from_ref(&skills), &name, &dir);
            found.insert(
                format!("skill/{setup}/{name}"),
                Installed {
                    enabled: dir.join("SKILL.md").is_file() && !disabled.contains(&name),
                    dir: Some(dir),
                    id: None,
                    builtin,
                },
            );
        }
    }
    Ok(found)
}

/// Only directory skills (`<dir>/SKILL.md`) have files that can travel.
fn skill_dir(row: &Extension) -> Option<PathBuf> {
    let path = Path::new(row.source_path.as_deref()?);
    if path.is_dir() {
        return Some(path.to_owned());
    }
    let name = path.file_name()?.to_str()?;
    matches!(name, "SKILL.md" | "SKILL.md.disabled")
        .then(|| path.parent().map(Path::to_owned))
        .flatten()
}

/// Files that stay on the machine they are on: credentials, keys, and caches
/// or environments that can be rebuilt.
fn excluded(name: &str) -> bool {
    matches!(
        name,
        ".git"
            | "node_modules"
            | "__pycache__"
            | ".DS_Store"
            | ".venv"
            | "venv"
            | ".ruff_cache"
            | ".pytest_cache"
            | ".mypy_cache"
            | ".npmrc"
            | ".pypirc"
            | ".netrc"
            | "credentials.json"
            | "secrets.json"
            | "id_dsa"
            | "id_ecdsa"
    ) || name.starts_with(".env")
        || [".pem", ".key", ".p12", ".pfx", ".jks", ".keystore"]
            .iter()
            .any(|suffix| name.ends_with(suffix))
        || name.starts_with("id_rsa")
        || name.starts_with("id_ed25519")
}

#[cfg(test)]
mod excluded_tests {
    use super::excluded;

    #[test]
    fn secrets_and_rebuildable_folders_stay_local() {
        for name in [
            ".env",
            ".env.local",
            "server.pem",
            "tls.key",
            "cert.p12",
            ".npmrc",
            ".netrc",
            "id_rsa",
            "id_ed25519.pub",
            "credentials.json",
            ".venv",
            ".ruff_cache",
        ] {
            assert!(excluded(name), "{name}");
        }
        for name in [
            "SKILL.md",
            "README.md",
            "script.py",
            "references",
            "keys.md",
            "env.md",
        ] {
            assert!(!excluded(name), "{name}");
        }
    }
}

struct SkillFile {
    content: Vec<u8>,
    executable: bool,
}

type SkillFiles = BTreeMap<String, SkillFile>;

fn hash(files: &SkillFiles) -> String {
    merge::files_hash(
        files
            .iter()
            .map(|(p, f)| (p.as_str(), f.content.as_slice())),
    )
}

fn read_skill(root: &Path) -> Result<SkillFiles> {
    let mut files = SkillFiles::new();
    let mut total = 0;
    let mut pending = vec![fs::canonicalize(root)?];
    let base = pending[0].clone();
    while let Some(dir) = pending.pop() {
        for entry in fs::read_dir(&dir)? {
            let entry = entry?;
            let name = entry.file_name();
            let name = name.to_str().context("Skill file names must be UTF-8")?;
            let kind = entry.file_type()?;
            if excluded(name) || kind.is_symlink() {
                continue;
            }
            if kind.is_dir() {
                pending.push(entry.path());
                continue;
            }
            let metadata = entry.metadata()?;
            ensure!(metadata.len() <= MAX_FILE, "{name} is too large to sync");
            total += metadata.len();
            ensure!(
                total <= MAX_SKILL && files.len() < MAX_FILES,
                "This skill is too large to sync"
            );
            let path = entry.path();
            let mut relative = path
                .strip_prefix(&base)?
                .to_str()
                .context("Skill file names must be UTF-8")?
                .replace('\\', "/");
            // Disabling renames the file; the content is still the same skill.
            if relative == "SKILL.md.disabled" {
                relative = "SKILL.md".into();
            }
            #[cfg(unix)]
            let executable = {
                use std::os::unix::fs::PermissionsExt;
                metadata.permissions().mode() & 0o111 != 0
            };
            #[cfg(not(unix))]
            let executable = false;
            files.insert(
                relative,
                SkillFile {
                    content: fs::read(&path)?,
                    executable,
                },
            );
        }
    }
    Ok(files)
}

fn copy_tree(from: &Path, to: &Path, only_excluded: bool) -> Result<()> {
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let name = entry.file_name();
        let kind = entry.file_type()?;
        let keep = !only_excluded || name.to_str().is_some_and(excluded);
        let target = to.join(&name);
        if kind.is_dir() {
            if keep {
                fs::create_dir_all(&target)?;
                copy_tree(&entry.path(), &target, false)?;
            }
        } else if kind.is_file() && keep {
            fs::create_dir_all(to)?;
            fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

struct Cycle<'a> {
    library: &'a Library,
    host: &'a Host<'a>,
    dir: PathBuf,
    local: Local,
    shared: SharedState,
    rows: BTreeMap<String, Installed>,
    machine: Uuid,
    /// Hermes profiles present here, with their skills folders.
    profiles: BTreeMap<String, PathBuf>,
    deletions: usize,
    changed: bool,
}

impl Cycle<'_> {
    fn head(&self) -> Result<String> {
        Ok(self.library.status()?.revision)
    }

    /// The UI names items by the agents showing them; a shared-folder skill is
    /// tracked once, whichever of those agents was named.
    fn canonical(&self, key: &str) -> String {
        if let Ok(("skill", _, name)) = parse_key(key) {
            let shared = format!("skill/{SHARED}/{name}");
            let known =
                |key: &str| self.rows.contains_key(key) || self.shared.items.contains_key(key);
            if !known(key) && known(&shared) {
                return shared;
            }
        }
        key.to_owned()
    }

    fn mode(&self, key: &str) -> SyncPolicy {
        let parent = match parse_key(key) {
            Ok((_, agent, _)) if agent != SHARED => self.local.setup_mode(agent),
            _ => self.local.default_mode,
        };
        if parent == SyncPolicy::Untracked {
            return parent;
        }
        self.local
            .items
            .get(key)
            .and_then(|item| item.mode)
            .unwrap_or(parent)
    }

    fn shared_here(&self, agent: &str) -> bool {
        self.shared.setup_includes(agent, self.machine)
    }

    /// The folder this machine keeps an agent's skills in, if it has that agent.
    fn skills_root(&self, agent: &str) -> Option<PathBuf> {
        if agent.contains('@') {
            return self.profiles.get(agent).cloned();
        }
        self.host
            .adapters
            .iter()
            .filter(|adapter| adapter.detect() && (agent == SHARED || adapter.name() == agent))
            .flat_map(|adapter| adapter.skill_dirs())
            .find(|dir| in_shared_folder(dir) == (agent == SHARED))
    }

    fn shared_files(&self, key: &str) -> Result<Option<SkillFiles>> {
        let (kind, agent, name) = parse_key(key)?;
        if kind != "skill" {
            return Ok(None);
        }
        let prefix = format!("skills/{agent}/{name}");
        let mut files = SkillFiles::new();
        for (path, (mode, id)) in merge::tree(&self.dir, "HEAD", Some(&prefix))? {
            files.insert(
                path[prefix.len() + 1..].to_owned(),
                SkillFile {
                    content: merge::blob(&self.dir, &id)?,
                    executable: mode == "100755",
                },
            );
        }
        Ok((!files.is_empty()).then_some(files))
    }

    fn local_files(&self, key: &str) -> Result<Option<SkillFiles>> {
        if !key.starts_with("skill/") {
            return Ok(None);
        }
        self.rows
            .get(key)
            .and_then(|row| row.dir.as_deref())
            .map(read_skill)
            .transpose()
    }

    /// Write shared state, plus a skill's files when given.
    fn commit(&mut self, key: &str, files: Option<&SkillFiles>, remove: bool) -> Result<()> {
        let (_, agent, name) = parse_key(key)?;
        let prefix = format!("skills/{agent}/{name}");
        let mut writes = vec![FileWrite {
            path: merge::STATE.into(),
            content: serde_json::to_vec_pretty(&self.shared)?,
            executable: false,
        }];
        let mut removals = Vec::new();
        if let Some(files) = files {
            for (path, file) in files {
                ensure!(
                    !std::str::from_utf8(&file.content)
                        .is_ok_and(crate::auditor::rules::contains_literal_secret),
                    "{path} appears to contain a plaintext secret, so the skill was not published"
                );
                writes.push(FileWrite {
                    path: format!("{prefix}/{path}"),
                    content: file.content.clone(),
                    executable: file.executable,
                });
            }
        }
        if (files.is_some() || remove) && key.starts_with("skill/") {
            removals.push(prefix);
        }
        let head = self.head()?;
        merge::commit(
            &self.dir,
            &head,
            &writes,
            &removals,
            &format!("Update {key}"),
        )?;
        Ok(())
    }

    fn publish(&mut self, key: &str) -> Result<()> {
        ensure!(
            self.mode(key) != SyncPolicy::Untracked,
            "No sync is active for {key}"
        );
        // Every agent reads that folder, so a skill in it is never copied to
        // other machines: that would show it to agents nobody chose.
        ensure!(
            parse_key(key).is_ok_and(|(_, agent, _)| agent != SHARED),
            "Skills in the shared skills folder stay on the machine they were installed on"
        );
        let files = self.local_files(key)?;
        if !self.shared.items.contains_key(key) {
            let enabled = self.rows.get(key).is_none_or(|row| row.enabled);
            self.shared
                .items
                .insert(key.to_owned(), SharedItem { enabled });
        }
        self.shared.excluded.remove(key);
        self.shared.deleted.remove(key);
        self.commit(key, files.as_ref(), false)?;
        self.local.items.entry(key.to_owned()).or_default().base = files.as_ref().map(hash);
        Ok(())
    }

    fn deploy(&mut self, key: &str, files: &SkillFiles) -> Result<()> {
        ensure!(
            self.mode(key) != SyncPolicy::Untracked,
            "No sync is active for {key}"
        );
        let (_, agent, name) = parse_key(key)?;
        ensure!(
            files.contains_key("SKILL.md"),
            "The library copy has no SKILL.md"
        );
        let existing = self.rows.get(key).and_then(|row| row.dir.clone());
        let target = match &existing {
            // Write through a linked skill rather than replacing the link.
            Some(dir) => fs::canonicalize(dir)?,
            None => {
                // Never widen who can see a skill: an agent's own skill goes
                // into that agent's own folder.
                let root = self
                    .skills_root(agent)
                    .context("That agent is not set up on this machine")?;
                let target = root.join(name);
                ensure!(
                    !target.exists(),
                    "An unrecognized folder is already at {}",
                    target.display()
                );
                target
            }
        };
        let parent = target.parent().context("Invalid skill directory")?;
        fs::create_dir_all(parent)?;
        let disabled = target.join("SKILL.md.disabled").exists()
            || self
                .rows
                .get(key)
                .is_some_and(|row| !row.enabled && !target.join("SKILL.md").exists());
        let staging = tempfile::Builder::new()
            .prefix(".hk-sync-")
            .tempdir_in(parent)?;
        let fresh = staging.path().join("new");
        fs::create_dir_all(&fresh)?;
        for (path, file) in files {
            ensure!(
                path.split('/').all(|part| !part.is_empty() && part != ".."),
                "Invalid skill path"
            );
            let path = if path == "SKILL.md" && disabled {
                "SKILL.md.disabled"
            } else {
                path
            };
            let destination = fresh.join(path);
            fs::create_dir_all(destination.parent().context("Invalid skill path")?)?;
            fs::write(&destination, &file.content)?;
            #[cfg(unix)]
            if file.executable {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&destination, fs::Permissions::from_mode(0o755))?;
            }
        }
        let old = staging.path().join("old");
        let replaced = target.exists();
        if replaced {
            super::backups::save(self.library.data_dir(), agent, name, &target)?;
            copy_tree(&target, &fresh, true)?;
            fs::rename(&target, &old)?;
        }
        if let Err(failure) = fs::rename(&fresh, &target) {
            // Put the skill back rather than leave the folder missing, which
            // the next cycle would take for a deletion.
            if replaced {
                let _ = fs::rename(&old, &target);
            }
            return Err(failure.into());
        }
        self.local.items.entry(key.to_owned()).or_default().base = Some(hash(files));
        self.changed = true;
        Ok(())
    }

    /// Back up a skill and remove it from this machine.
    fn remove_here(&mut self, key: &str) -> Result<()> {
        let (_, agent, name) = parse_key(key)?;
        let dir = self
            .rows
            .get(key)
            .and_then(|row| row.dir.clone())
            .context("That skill is not installed here")?;
        super::backups::save(self.library.data_dir(), agent, name, &dir)?;
        // A linked skill loses the link only; the folder it points to stays.
        if fs::symlink_metadata(&dir)?.file_type().is_symlink() {
            fs::remove_file(&dir)?;
        } else {
            fs::remove_dir_all(&dir)?;
        }
        self.local.items.remove(key);
        self.changed = true;
        Ok(())
    }

    /// Take a skill out of the library and remember that it was deleted.
    fn delete_shared(&mut self, key: &str) -> Result<()> {
        let hash = self
            .shared_files(key)?
            .as_ref()
            .map(hash)
            .unwrap_or_default();
        self.shared.items.remove(key);
        self.shared.deleted.insert(key.to_owned(), hash);
        self.commit(key, None, true)?;
        self.local.items.remove(key);
        Ok(())
    }

    /// Compare one item and, when `act`, do whatever its mode allows unasked.
    fn evaluate(&mut self, key: &str, act: bool) -> Result<&'static str> {
        let mode = self.mode(key);
        if mode == SyncPolicy::Untracked {
            return Ok("off");
        }
        let (_, agent, _) = parse_key(key)?;
        if !self.shared_here(agent) {
            return Ok("not_here");
        }
        if key.starts_with("mcp/") {
            return Ok(if self.rows.contains_key(key) {
                "current"
            } else {
                "not_installed"
            });
        }
        let local = self.local_files(key)?;
        let shared = self.shared_files(key)?;
        let base = self.local.items.get(key).and_then(|item| item.base.clone());
        let downloads = matches!(mode, SyncPolicy::Automatic | SyncPolicy::Subscribe);
        let uploads = mode == SyncPolicy::Automatic;
        let (local_hash, shared_hash) = (local.as_ref().map(hash), shared.as_ref().map(hash));
        Ok(match (&local_hash, &shared_hash, &shared) {
            (Some(here), Some(there), _) if here == there => {
                self.local.items.entry(key.to_owned()).or_default().base = Some(here.clone());
                "current"
            }
            (None, Some(_), Some(files)) => {
                let root = self.skills_root(agent);
                if root.is_none() {
                    "no_agent"
                } else if base.is_some() {
                    // A missing skills folder is a broken setup, not a deletion.
                    let intact = root.is_some_and(|root| root.is_dir());
                    if act && uploads && intact && self.deletions <= MAX_DELETIONS {
                        self.delete_shared(key)?;
                        "deleted"
                    } else {
                        "removed_here"
                    }
                } else if act && downloads {
                    self.deploy(key, files)?;
                    "current"
                } else {
                    "new_from_library"
                }
            }
            (Some(here), Some(there), Some(files)) => {
                let (_, agent, name) = parse_key(key)?;
                let lost_a_merge = self
                    .shared
                    .discarded
                    .get(&format!("skills/{agent}/{name}"))
                    .is_some_and(|hashes| hashes.contains(here));
                if lost_a_merge {
                    "conflict"
                } else if base.as_ref() == Some(there) {
                    if act && uploads {
                        self.publish(key)?;
                        "current"
                    } else {
                        "changed_here"
                    }
                } else if base.as_ref() == Some(here) {
                    if act && downloads {
                        self.deploy(key, files)?;
                        "current"
                    } else {
                        "update_available"
                    }
                } else {
                    "conflict"
                }
            }
            (Some(_), None, _) => {
                if act && uploads {
                    self.publish(key)?;
                    "current"
                } else {
                    "changed_here"
                }
            }
            _ => "not_installed",
        })
    }

    fn restore(&mut self, id: &str) -> Result<()> {
        let key = super::backups::restore(self.library.data_dir(), id)?;
        self.changed = true;
        self.refresh_rows()?;
        // One deleted from the library goes back into it, or the next sync
        // would remove it again.
        if self.shared.deleted.contains_key(&key) && self.rows.contains_key(&key) {
            self.publish(&key)?;
        }
        Ok(())
    }

    /// Bring the on/off state here in line with what is wanted.
    fn apply_enabled(&mut self, key: &str) -> Result<()> {
        let Some(shared) = self.shared.items.get(key).map(|item| item.enabled) else {
            return Ok(());
        };
        let item = self.local.items.entry(key.to_owned()).or_default();
        if item.enabled == Some(shared) {
            item.enabled = None;
        }
        let wanted = item.enabled.unwrap_or(shared);
        let here = parse_key(key).is_ok_and(|(_, agent, _)| self.shared_here(agent));
        if self.mode(key) == SyncPolicy::Untracked || !here {
            return Ok(());
        }
        if let Some(row) = self.rows.get(key)
            && row.enabled != wanted
        {
            if let Some(id) = &row.id {
                let store = self.host.store.lock();
                manager::toggle_extension_with_adapters(&store, self.host.adapters, id, wanted)?;
            } else if let Some(dir) = &row.dir {
                let (_, agent, name) = parse_key(key)?;
                let skills = self.profiles.get(agent).context("That profile is gone")?;
                toggle_profile_skill(skills, dir, name, wanted)?;
            }
            self.changed = true;
        }
        Ok(())
    }

    /// Turn something on or off everywhere it is shared.
    fn set_enabled(&mut self, key: &str, enabled: bool) -> Result<()> {
        parse_key(key)?;
        let key = self.canonical(key);
        if self.mode(&key) == SyncPolicy::Untracked {
            return Ok(());
        }
        // Something nobody shared stays a choice of its own machine.
        if let Some(item) = self.shared.items.get_mut(&key) {
            item.enabled = enabled;
            self.commit(&key, None, false)?;
            self.local.items.entry(key.clone()).or_default().enabled = None;
            self.apply_enabled(&key)?;
        }
        Ok(())
    }

    fn set_profile_extension(
        &mut self,
        setup: &str,
        kind: &str,
        name: &str,
        enabled: bool,
    ) -> Result<()> {
        let skills = self
            .profiles
            .get(setup)
            .context("This machine has no such profile")?;
        match kind {
            "skill" => {
                let key = format!("skill/{setup}/{name}");
                if self.shared.items.contains_key(&key) && self.mode(&key) != SyncPolicy::Untracked
                {
                    return self.set_enabled(&key, enabled);
                }
                let dir = self
                    .rows
                    .get(&key)
                    .and_then(|row| row.dir.as_deref())
                    .context("That skill is not installed here")?;
                toggle_profile_skill(skills, dir, name, enabled)?;
                self.changed = true;
            }
            "plugin" => {
                let root = skills.parent().context("Invalid profile folder")?;
                ensure!(
                    hermes_at(root)
                        .read_plugins()
                        .iter()
                        .any(|plugin| plugin.name == name),
                    "That plugin is not installed here"
                );
                deployer::set_hermes_plugin_enabled(&root.join("config.yaml"), name, enabled)?;
            }
            _ => anyhow::bail!("Unrecognized item"),
        }
        Ok(())
    }

    /// Keys of the plugins Hermes installed by itself, and what each named
    /// profile has.
    fn hermes_extensions(&self) -> (Vec<String>, Vec<ProfileExtension>) {
        let mut builtin_plugins = Vec::new();
        let mut found = Vec::new();
        let main = self
            .host
            .adapters
            .iter()
            .filter(|adapter| adapter.name() == "hermes" && adapter.detect())
            .map(|adapter| ("hermes".to_owned(), adapter.base_dir()));
        let profiles = self
            .profiles
            .iter()
            .filter_map(|(setup, skills)| Some((setup.clone(), skills.parent()?.to_owned())));
        for (setup, root) in main.chain(profiles) {
            let hermes = hermes_at(&root);
            let defaults = hermes.default_plugins();
            builtin_plugins.extend(defaults.iter().map(|name| format!("plugin/{setup}/{name}")));
            if !setup.contains('@') {
                continue;
            }
            for plugin in hermes.read_plugins() {
                found.push(ProfileExtension {
                    setup: setup.clone(),
                    kind: "plugin",
                    builtin: defaults.contains(&plugin.name),
                    name: plugin.name,
                    enabled: plugin.enabled,
                });
            }
        }
        for (key, row) in &self.rows {
            if let Ok(("skill", setup, name)) = parse_key(key)
                && setup.contains('@')
            {
                found.push(ProfileExtension {
                    setup: setup.to_owned(),
                    kind: "skill",
                    name: name.to_owned(),
                    enabled: row.enabled,
                    builtin: row.builtin == Some(builtin::UNCHANGED),
                });
            }
        }
        builtin_plugins.sort();
        (builtin_plugins, found)
    }

    fn refresh_rows(&mut self) -> Result<()> {
        if std::mem::take(&mut self.changed) {
            self.rows = installed(self.host)?;
        }
        Ok(())
    }

    /// Skills installed here whose folder is gone, and might be deletions.
    fn count_deletions(&self) -> usize {
        self.shared
            .items
            .keys()
            .filter(|key| {
                key.starts_with("skill/")
                    && !self.rows.contains_key(*key)
                    && self
                        .local
                        .items
                        .get(*key)
                        .is_some_and(|item| item.base.is_some())
            })
            .count()
    }

    /// Deal with what is installed here but not in the library: follow a
    /// deletion made elsewhere, or add what belongs to a shared setup.
    fn candidates(&mut self, act: bool) -> Result<Vec<Candidate>> {
        let keys: Vec<String> = self
            .rows
            .keys()
            .filter(|key| !self.shared.items.contains_key(*key))
            .cloned()
            .collect();
        let deleted = |cycle: &Cycle<'_>, key: &str| -> bool {
            // Only a copy this machine already had in sync is one that was
            // deleted elsewhere. One that was installed again since is new.
            let base = cycle
                .local
                .items
                .get(key)
                .and_then(|item| item.base.as_ref());
            // Unchanged since it was synced: edits made here are kept, and the
            // deleting machine may itself have edited it before deleting.
            cycle.shared.deleted.contains_key(key)
                && base.is_some_and(|base| {
                    cycle
                        .local_files(key)
                        .ok()
                        .flatten()
                        .is_some_and(|files| &hash(&files) == base)
                })
        };
        let gone: Vec<String> = keys
            .iter()
            .filter(|key| deleted(self, key))
            .cloned()
            .collect();
        let mut candidates = Vec::new();
        for key in &keys {
            let Ok((kind, agent, name)) = parse_key(key) else {
                continue;
            };
            let builtin = self.rows[key].builtin;
            let (mode, here) = (self.mode(key), self.shared_here(agent));
            let mut status = "new";
            let mut error = None;
            if gone.contains(key) {
                status = "deleted_elsewhere";
                let follows = matches!(mode, SyncPolicy::Automatic | SyncPolicy::Subscribe);
                if act && follows && here && gone.len() <= MAX_DELETIONS {
                    match self.remove_here(key) {
                        Ok(()) => continue,
                        Err(failure) => error = Some(format!("{failure:#}")),
                    }
                }
            } else if act
                && here
                && mode == SyncPolicy::Automatic
                && self.shared.setups.contains_key(agent)
                && !self.shared.excluded.contains_key(key)
                && builtin != Some(builtin::UNCHANGED)
            {
                match self.publish(key) {
                    Ok(()) => continue,
                    Err(failure) => {
                        // A refused skill must not stay half shared.
                        self.shared.items.remove(key);
                        error = Some(format!("{failure:#}"));
                    }
                }
            }
            candidates.push(Candidate {
                enabled: self.rows[key].enabled,
                key: key.clone(),
                kind: kind.into(),
                agent: agent.into(),
                name: name.into(),
                status,
                builtin,
                error,
            });
        }
        self.refresh_rows()?;
        Ok(candidates)
    }

    fn report(&mut self, act: bool) -> Result<ItemsReport> {
        self.deletions = self.count_deletions();
        let keys: Vec<String> = self.shared.items.keys().cloned().collect();
        let mut items = Vec::new();
        for key in &keys {
            let Ok((kind, agent, name)) = parse_key(key) else {
                continue;
            };
            let (status, error) = match self.evaluate(key, act).and_then(|status| {
                self.refresh_rows()?;
                if act && status != "deleted" && status != "off" {
                    self.apply_enabled(key)?;
                    self.refresh_rows()?;
                }
                Ok(status)
            }) {
                Ok(status) => (status, None),
                Err(error) => ("error", Some(format!("{error:#}"))),
            };
            let Some(shared_enabled) = self.shared.items.get(key).map(|item| item.enabled) else {
                continue;
            };
            let row = self.rows.get(key);
            items.push(ItemView {
                key: key.clone(),
                kind: kind.into(),
                agent: agent.into(),
                name: name.into(),
                mode: self.mode(key),
                status,
                installed: row.is_some(),
                enabled: row.map_or(shared_enabled, |row| row.enabled),
                shared_enabled,
                local_override: self
                    .local
                    .items
                    .get(key)
                    .is_some_and(|item| item.enabled.is_some()),
                builtin: row.and_then(|row| row.builtin),
                error,
            });
        }
        let untracked = self.candidates(act)?;
        let machines = self
            .library
            .status()?
            .manifest
            .environments
            .into_iter()
            .map(|(id, environment)| Machine {
                id,
                name: environment.name,
            })
            .collect();
        Ok(ItemsReport {
            items,
            untracked,
            default_mode: self.local.default_mode,
            default_share: self
                .local
                .default_share
                .as_ref()
                .map_or_else(Share::local, Share::of),
            remote: self.library.remote(),
            revision: self.head()?,
            machine: Some(self.machine),
            machines,
            setups: Vec::new(),
            files: Vec::new(),
            agents: Vec::new(),
            builtin_plugins: Vec::new(),
            profile_extensions: Vec::new(),
            backups: Vec::new(),
        })
    }
}

impl Library {
    fn local_items(&self) -> Result<Local> {
        match fs::read_to_string(self.data_dir().join(LOCAL)) {
            Ok(text) => serde_json::from_str(&text).context("Invalid local item settings"),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Local::default()),
            Err(error) => Err(error.into()),
        }
    }

    fn with_cycle<T>(
        &self,
        host: &Host<'_>,
        work: impl FnOnce(&mut Cycle<'_>) -> Result<T>,
    ) -> Result<T> {
        let rows = installed(host)?;
        let profiles = hermes_profiles();
        let machine = EnvironmentIdentity::load(self.data_dir())?
            .context("Initialize the local environment first")?
            .id;
        let _lock = self.lock()?;
        let head = self.status()?.revision;
        let dir = self.checkout();
        let mut cycle = Cycle {
            library: self,
            host,
            shared: merge::shared_state(&dir, &head)?,
            dir,
            local: self.local_items()?,
            rows,
            machine,
            profiles,
            deletions: 0,
            changed: false,
        };
        let result = work(&mut cycle);
        let saved = save_state_if_changed(&self.data_dir().join(LOCAL), &cycle.local);
        // The failure of the work itself is the one worth reporting.
        let done = result?;
        saved?;
        Ok(done)
    }

    /// The mode this machine chose for a setup's files, if it chose one.
    pub(super) fn setup_mode(&self, setup: &str) -> Result<Option<SyncPolicy>> {
        let local = self.local_items()?;
        let chosen = local.setups.get(setup).and_then(|setup| setup.mode);
        let mode = local.setup_mode(setup);
        Ok((chosen.is_some() || mode != SyncPolicy::Manual).then_some(mode))
    }

    /// The mode shown for a setup.
    pub(super) fn effective_mode(&self, setup: &str) -> Result<SyncPolicy> {
        Ok(self.local_items()?.setup_mode(setup))
    }

    /// The changes that reach into library files or configuration, which have
    /// to happen before items are compared.
    fn prepare(&self, node_name: &str, request: &ItemRequest) -> Result<bool> {
        match request {
            ItemRequest::SetRemote { url, branch } => match url {
                Some(url) => {
                    self.connect(url, branch.as_deref().unwrap_or("main"))?;
                }
                None => self.disconnect()?,
            },
            ItemRequest::Sync => {}
            ItemRequest::ShareSetup {
                setup,
                share,
                machines,
            } => self.share_setup(setup, Share::audience(*share, machines.clone())?)?,
            ItemRequest::ShareFile {
                setup,
                path,
                share,
                machines,
            } => {
                let share = share
                    .map(|share| Share::audience(share, machines.clone()))
                    .transpose()?;
                self.share_file(setup, path, share)?;
            }
            ItemRequest::SetSetupMode { setup, mode } => {
                setups::parse_setup(setup)?;
                let _lock = self.lock()?;
                let mut local = self.local_items()?;
                local.setups.entry(setup.clone()).or_default().mode = Some(*mode);
                save_state(&self.data_dir().join(LOCAL), &local)?;
            }
            ItemRequest::SetFileMode { setup, path, mode } => {
                self.set_file_mode(setup, path, *mode)?;
            }
            ItemRequest::SetDefaultShare { share, machines } => {
                let audience = Share::audience(*share, machines.clone())?;
                // A new default never publishes an existing setup retroactively.
                let roots = setups::local_roots()?;
                let _lock = self.lock()?;
                let mut local = self.local_items()?;
                local.default_share = audience;
                local.seen_setups.extend(roots.into_keys());
                save_state(&self.data_dir().join(LOCAL), &local)?;
            }
            ItemRequest::SetDefaultMode { mode, bulk } => {
                let _lock = self.lock()?;
                let mut local = self.local_items()?;
                // The caller's cached report may predate a local pause.
                if *bulk && local.default_mode == SyncPolicy::Untracked {
                    return Ok(false);
                }
                local.default_mode = *mode;
                save_state(&self.data_dir().join(LOCAL), &local)?;
            }
            ItemRequest::SetAccess {
                setup,
                path,
                target,
                name,
                access,
            } => super::agent_rules::set(setup, path, *target, name, *access)?,
            _ => return Ok(false),
        }
        self.sync_files(node_name)?;
        Ok(true)
    }

    /// Run one request from the UI and describe the outcome.
    pub fn items(
        &self,
        host: &Host<'_>,
        node_name: &str,
        request: ItemRequest,
    ) -> Result<ItemsReport> {
        self.ensure_local(node_name)?;
        // Being offline from the remote must not stop local changes, and no
        // one else should wait while it is contacted.
        if matches!(request, ItemRequest::Sync) {
            let _ = self.refresh();
        }
        let write = !matches!(request, ItemRequest::List);
        let report = self.offline().items_here(self, host, node_name, request)?;
        if write {
            self.push()?;
        }
        Ok(report)
    }

    /// `self` leaves the remote alone; `remote` is for connecting to one.
    fn items_here(
        &self,
        remote: &Library,
        host: &Host<'_>,
        node_name: &str,
        request: ItemRequest,
    ) -> Result<ItemsReport> {
        let _syncing = SYNCING.lock();
        let prepared = match &request {
            ItemRequest::SetRemote { .. } => retry(|| remote.prepare(node_name, &request))?,
            _ => retry(|| self.prepare(node_name, &request))?,
        };
        if matches!(request, ItemRequest::Sync) {
            retry(|| self.sync_files(node_name))?;
        }
        let mut report = self.with_cycle(host, |cycle| {
            let mut act = prepared;
            match request {
                ItemRequest::Sync => act = true,
                ItemRequest::Track { keys } => {
                    for key in keys {
                        ensure!(cycle.rows.contains_key(&key), "{key} is not installed here");
                        cycle.publish(&key)?;
                    }
                }
                ItemRequest::Untrack { key } => {
                    parse_key(&key)?;
                    cycle.shared.items.remove(&key);
                    // Remembered, so a shared setup does not add it again.
                    cycle.shared.excluded.insert(key.clone(), true);
                    cycle.commit(&key, None, true)?;
                    cycle.local.items.remove(&key);
                }
                ItemRequest::SetMode { key, mode } => {
                    parse_key(&key)?;
                    cycle.local.items.entry(key).or_default().mode = Some(mode);
                    act = true;
                }
                ItemRequest::Apply { key } => {
                    let files = cycle
                        .shared_files(&key)?
                        .context("The library has no files for this item")?;
                    cycle.deploy(&key, &files)?;
                    cycle.refresh_rows()?;
                    cycle.apply_enabled(&key)?;
                }
                ItemRequest::Publish { key } => cycle.publish(&key)?,
                ItemRequest::Delete { keys } => {
                    for key in keys {
                        parse_key(&key)?;
                        if cycle.mode(&key) == SyncPolicy::Untracked {
                            continue;
                        }
                        if cycle.shared.items.contains_key(&key) {
                            cycle.delete_shared(&key)?;
                        }
                        // An MCP server's definition stays in its app's config.
                        if key.starts_with("skill/") && cycle.rows.contains_key(&key) {
                            cycle.remove_here(&key)?;
                            cycle.refresh_rows()?;
                        }
                    }
                }
                ItemRequest::Restore { id } => cycle.restore(&id)?,
                ItemRequest::ClearBackups { ids } => {
                    super::backups::clear(cycle.library.data_dir(), ids.as_deref())?;
                }
                ItemRequest::SetEnabled { key, enabled } => cycle.set_enabled(&key, enabled)?,
                ItemRequest::SetProfileExtension {
                    setup,
                    target,
                    name,
                    enabled,
                } => cycle.set_profile_extension(&setup, &target, &name, enabled)?,
                _ => {}
            }
            cycle.refresh_rows()?;
            let mut report = cycle.report(act)?;
            (report.builtin_plugins, report.profile_extensions) = cycle.hermes_extensions();
            Ok(report)
        })?;
        let (setups, files) = self.setup_views()?;
        report.agents = super::agent_rules::collect(&files);
        report.setups = setups;
        report.files = files;
        report.backups = super::backups::list(self.data_dir());
        Ok(report)
    }

    /// Remember that someone toggled an item on this machine only, so syncing
    /// does not undo it.
    pub fn note_local_toggle(&self, ext: &Extension, enabled: bool) -> Result<()> {
        let kind = match ext.kind {
            ExtensionKind::Skill => "skill",
            ExtensionKind::Mcp => "mcp",
            _ => return Ok(()),
        };
        if !matches!(ext.scope, ConfigScope::Global) || self.status().is_err() {
            return Ok(());
        }
        let _lock = self.lock()?;
        let head = self.status()?.revision;
        let shared = merge::shared_state(&self.checkout(), &head)?;
        let mut local = self.local_items()?;
        let agents = ext.agents.iter().map(String::as_str);
        for agent in agents.chain((kind == "skill").then_some(SHARED)) {
            let key = format!("{kind}/{agent}/{}", ext.name);
            if let Some(item) = shared.items.get(&key) {
                local.items.entry(key).or_default().enabled =
                    (item.enabled != enabled).then_some(enabled);
            }
        }
        save_state(&self.data_dir().join(LOCAL), &local)
    }

    /// Make sure there is a library and that this machine takes part in it.
    pub fn ensure_local(&self, node_name: &str) -> Result<()> {
        if EnvironmentIdentity::load(self.data_dir())?.is_none() {
            EnvironmentIdentity::initialize(self.data_dir(), node_name)?;
        }
        if self.status().is_ok() {
            return Ok(());
        }
        let _lock = self.lock()?;
        if self.status().is_ok() {
            return Ok(());
        }
        merge::init(&self.checkout(), &self.template()?)
    }

    /// Only a newly discovered local setup can inherit an outgoing audience.
    /// Never change an existing library audience or undo a later unshare.
    pub(super) fn share_new_setups<'a>(
        &self,
        roots: impl Iterator<Item = &'a String>,
    ) -> Result<()> {
        let local = self.local_items()?;
        let Some(audience) = local.default_share.as_ref() else {
            return Ok(());
        };
        let new: Vec<_> = roots
            .filter(|id| !local.seen_setups.contains(*id))
            .cloned()
            .collect();
        if new.is_empty() {
            return Ok(());
        }
        let state = self.shared_now()?;
        let publish: Vec<_> = new
            .iter()
            .filter(|id| {
                !state.setups.contains_key(*id) && local.setup_mode(id) == SyncPolicy::Automatic
            })
            .collect();
        if !publish.is_empty() {
            self.edit_state("Share new setups", &[], |state| {
                for id in publish {
                    state
                        .setups
                        .entry(id.clone())
                        .or_insert_with(|| audience.clone());
                }
                Ok(())
            })?;
        }
        let _lock = self.lock()?;
        let mut current = self.local_items()?;
        current.seen_setups.extend(new);
        save_state(&self.data_dir().join(LOCAL), &current)
    }

    /// Files: make every tracked document apply to this machine, then run the
    /// document engine under each file's mode.
    fn sync_files(&self, _node_name: &str) -> Result<()> {
        use super::{BindingRequest, EnvironmentAssignments, LibraryEdit, LibraryEditKind};
        let identity = EnvironmentIdentity::load(self.data_dir())?
            .context("Initialize the local environment first")?;
        let snapshot = self.status()?;
        if !snapshot.manifest.environments.contains_key(&identity.id) {
            self.edit(LibraryEdit {
                expected_revision: snapshot.revision,
                change: LibraryEditKind::EnrollLocal,
            })?;
        }
        if self.local_items()?.default_mode == SyncPolicy::Untracked {
            self.share_new_setups(setups::local_roots()?.keys())?;
            return Ok(());
        }
        self.track_setup_files(identity.id)?;
        let snapshot = self.status()?;
        let environment = &snapshot.manifest.environments[&identity.id];
        let assigned: std::collections::BTreeSet<_> =
            environment.profiles.iter().copied().collect();
        let mut wanted = assigned.clone();
        let tracked: Vec<(uuid::Uuid, Harness, Option<String>)> = snapshot
            .manifest
            .profiles
            .iter()
            .filter(|(_, profile)| !profile.documents.is_empty())
            .map(|(id, profile)| {
                let setup = setups::setup_id(profile.harness, &profile.name);
                let native = setup.split_once('@').map(|(_, name)| name.to_owned());
                (*id, profile.harness, native)
            })
            .collect();
        let bindings = self.bindings()?;
        for (id, harness, native) in &tracked {
            let native = native
                .as_deref()
                .or((*harness == Harness::Hermes).then_some("default"));
            let taken = bindings.values().any(|binding| {
                binding.profile != *id
                    && binding.selector.harness == *harness
                    && binding.selector.root == "default"
                    && binding.selector.native_profile.as_deref() == native
            });
            if !taken {
                wanted.insert(*id);
            }
        }
        if wanted != assigned {
            let groups = environment.skills.groups.clone();
            self.update_assignments(EnvironmentAssignments {
                expected_revision: snapshot.revision.clone(),
                environment: identity.id,
                profiles: wanted.clone(),
                skill_groups: groups,
            })?;
        }
        for (id, _, native) in &tracked {
            if wanted.contains(id) && !bindings.contains_key(id) {
                // A harness that is not set up here simply stays unbound.
                let _ = self.bind(BindingRequest {
                    profile: *id,
                    root: "default".into(),
                    native_profile: native.clone(),
                    trusted_documents: Default::default(),
                    publish_documents: Default::default(),
                    trusted_skills: Default::default(),
                    modes: None,
                });
            }
        }
        self.reconcile()?;
        Ok(())
    }

    /// One background pass: remote, files, then skills and MCP servers.
    pub fn sync_pass(&self, host: &Host<'_>, node_name: &str) -> Result<()> {
        self.ensure_local(node_name)?;
        // Being offline from the remote must not stop local syncing.
        let _ = self.refresh();
        {
            let _syncing = SYNCING.lock();
            let local = self.offline();
            retry(|| local.sync_files(node_name))?;
            local.with_cycle(host, |cycle| cycle.report(true).map(drop))?;
        }
        self.push()
    }
}

const MAX_BUNDLE: usize = 32 * 1024 * 1024;

#[derive(Debug, Serialize)]
pub struct PeerSync {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// One side of a library exchange between two machines.
#[derive(Debug, Serialize, Deserialize)]
pub struct Exchange {
    pub head: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bundle: Option<String>,
}

fn decode(text: &str) -> Result<Vec<u8>> {
    ensure!(
        text.is_ascii() && text.len().is_multiple_of(2) && text.len() <= MAX_BUNDLE * 2,
        "Invalid or oversized library bundle"
    );
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).context("Invalid library bundle"))
        .collect()
}

impl Library {
    /// Offer this library to another machine, unless it already has it.
    pub fn export_exchange(&self, node_name: &str, have: Option<&str>) -> Result<Exchange> {
        self.ensure_local(node_name)?;
        let head = self.status()?.revision;
        if have == Some(head.as_str()) {
            return Ok(Exchange { head, bundle: None });
        }
        let (head, bundle) = self.export_bundle()?;
        ensure!(
            bundle.len() <= MAX_BUNDLE,
            "The library is too large to send"
        );
        Ok(Exchange {
            head,
            bundle: Some(merge::text(&bundle)),
        })
    }

    pub fn import_exchange(&self, node_name: &str, bundle: &str) -> Result<Exchange> {
        self.ensure_local(node_name)?;
        Ok(Exchange {
            head: self.import_bundle(&decode(bundle)?)?,
            bundle: None,
        })
    }

    fn exchange_with(&self, registry: &NodeRegistry, node: uuid::Uuid) -> Result<()> {
        let call = |command: &str, body: serde_json::Value| -> Result<Option<Exchange>> {
            let (status, bytes) = registry.forward(node, command, serde_json::to_vec(&body)?)?;
            // A read-only node can be inspected but is not a replication target.
            if status == 204 && command == "library_export" {
                return Ok(None);
            }
            if status != 200 {
                let reason = serde_json::from_slice::<serde_json::Value>(&bytes)
                    .ok()
                    .and_then(|value| value["message"].as_str().map(str::to_owned))
                    .unwrap_or_else(|| format!("HTTP {status}"));
                anyhow::bail!("{reason}");
            }
            serde_json::from_slice(&bytes)
                .map(Some)
                .context("Unexpected reply; is that machine up to date?")
        };
        let Some(theirs) = call(
            "library_export",
            serde_json::json!({ "have": self.status()?.revision }),
        )?
        else {
            return Ok(());
        };
        if let Some(bundle) = &theirs.bundle {
            self.import_bundle(&decode(bundle)?)?;
        }
        let (head, bundle) = self.export_bundle()?;
        if theirs.head != head {
            call(
                "library_import",
                serde_json::json!({ "bundle": merge::text(&bundle) }),
            )?;
        }
        Ok(())
    }

    /// Trade changes with every registered machine that can be reached.
    pub fn sync_peers(&self, registry: &NodeRegistry) -> Vec<PeerSync> {
        registry
            .list()
            .unwrap_or_default()
            .into_iter()
            .map(|node| PeerSync {
                error: self
                    .exchange_with(registry, node.id)
                    .err()
                    .map(|error| format!("{error:#}")),
                name: node.name,
            })
            .collect()
    }

    /// A request from the UI. "Sync now" waits for the other machines; any
    /// other change is delivered to them after the answer is sent.
    pub fn items_with_peers(
        &self,
        host: &Host<'_>,
        node_name: &str,
        request: ItemRequest,
    ) -> Result<ItemsResponse> {
        let registry = NodeRegistry::new(self.data_dir());
        if matches!(request, ItemRequest::Sync) {
            self.ensure_local(node_name)?;
            self.sync_peers(&registry);
            let report = self.items(host, node_name, request)?;
            return Ok(ItemsResponse {
                report,
                peers: self.sync_peers(&registry),
            });
        }
        if matches!(request, ItemRequest::List | ItemRequest::SetRemote { .. }) {
            return Ok(ItemsResponse {
                report: self.items(host, node_name, request)?,
                peers: Vec::new(),
            });
        }
        self.ensure_local(node_name)?;
        let report = self.offline().items_here(self, host, node_name, request)?;
        let library = Library::new(self.data_dir().to_owned());
        std::thread::spawn(move || {
            // The background pass tries again if the remote is unreachable.
            let _ = library.refresh();
            library.sync_peers(&registry);
        });
        Ok(ItemsResponse {
            report,
            peers: Vec::new(),
        })
    }

    /// Keep this machine and its peers up to date until the process ends.
    pub fn run_sync(&self, host: &Host<'_>, node_name: &str, interval: std::time::Duration) {
        let registry = NodeRegistry::new(self.data_dir());
        loop {
            if self.ensure_local(node_name).is_ok() {
                self.sync_peers(&registry);
                if let Err(error) = self.sync_pass(host, node_name) {
                    eprintln!("Library sync: {error:#}");
                }
                self.sync_peers(&registry);
            }
            std::thread::sleep(interval);
        }
    }
}

#[derive(Debug, Serialize)]
pub struct ItemsResponse {
    #[serde(flatten)]
    pub report: ItemsReport,
    pub peers: Vec<PeerSync>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sharing_defaults_round_trip_and_require_a_selection() {
        let id = Uuid::new_v4();
        let local: Local = serde_json::from_value(serde_json::json!({
            "default_share": {"machines": [id]}
        }))
        .unwrap();
        assert_eq!(
            serde_json::to_value(local).unwrap()["default_share"]["machines"][0],
            id.to_string()
        );
        assert!(
            serde_json::from_str::<ItemRequest>(
                r#"{"kind":"set_default_share","share":"all","machines":[]}"#
            )
            .is_ok()
        );
        assert!(Share::audience(ShareKind::Selected, BTreeSet::new()).is_err());
    }

    #[test]
    fn new_setups_use_audience_only_once() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let library = Library::new(dir.path().to_owned());
        library.ensure_local("Desk")?;
        let id = EnvironmentIdentity::load(dir.path())?.unwrap().id;
        let local = Local {
            default_mode: SyncPolicy::Automatic,
            default_share: Some(merge::Audience {
                machines: Some([id].into()),
            }),
            seen_setups: ["codex".to_owned()].into(),
            ..Local::default()
        };
        save_state(&dir.path().join(LOCAL), &local)?;
        let roots = ["codex".to_owned(), "hermes@new".to_owned()];
        library.share_new_setups(roots.iter())?;
        let state = library.shared_now()?;
        assert!(!state.setups.contains_key("codex"));
        assert_eq!(state.setups["hermes@new"].machines, Some([id].into()));
        library.share_setup("hermes@new", None)?;
        library.share_new_setups(roots.iter())?;
        assert!(library.shared_now()?.setups.is_empty());
        Ok(())
    }

    #[test]
    fn paused_machine_rejects_item_publication() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let library = Library::new(dir.path().to_owned());
        library.ensure_local("Host")?;
        let store = Mutex::new(Store::open(&dir.path().join("test.db"))?);
        let host = Host {
            store: &store,
            adapters: &[],
        };
        let local = Local {
            default_mode: SyncPolicy::Untracked,
            ..Local::default()
        };
        save_state(&dir.path().join(LOCAL), &local)?;
        let before = library.status()?.revision;
        let result = library.with_cycle(&host, |cycle| cycle.publish("mcp/codex/example"));
        assert!(result.is_err_and(|e| e.to_string().contains("No sync")));
        assert_eq!(library.status()?.revision, before);
        Ok(())
    }

    #[test]
    fn bulk_mode_cannot_resume_a_paused_machine() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let library = Library::new(dir.path().to_owned());
        library.ensure_local("Host")?;
        let local = Local {
            default_mode: SyncPolicy::Untracked,
            ..Local::default()
        };
        save_state(&dir.path().join(LOCAL), &local)?;
        let request =
            serde_json::from_str(r#"{"kind":"set_default_mode","mode":"automatic","bulk":true}"#)?;
        library.prepare("Host", &request)?;
        assert_eq!(library.local_items()?.default_mode, SyncPolicy::Untracked);
        Ok(())
    }

    #[test]
    fn no_sync_pauses_previously_automatic_setups() {
        let mut local = Local::default();
        local.setups.entry("hermes@ops".into()).or_default().mode = Some(SyncPolicy::Automatic);
        local.default_mode = SyncPolicy::Untracked;
        assert_eq!(local.setup_mode("hermes@ops"), SyncPolicy::Untracked);
        local.default_mode = SyncPolicy::Manual;
        assert_eq!(local.setup_mode("hermes@ops"), SyncPolicy::Automatic);
    }

    #[test]
    fn named_profiles_inherit_machine_mode_unless_overridden() {
        let mut local = Local::default();
        let profile = "hermes@research";
        for mode in [
            SyncPolicy::Manual,
            SyncPolicy::Automatic,
            SyncPolicy::Subscribe,
            SyncPolicy::Untracked,
        ] {
            local.default_mode = mode;
            assert_eq!(local.setup_mode(profile), mode);
        }
        local.setups.entry(profile.into()).or_default().mode = Some(SyncPolicy::Manual);
        local.default_mode = SyncPolicy::Automatic;
        assert_eq!(local.setup_mode(profile), SyncPolicy::Manual);
        assert_eq!(local.setup_mode("hermes@assistant"), SyncPolicy::Automatic);
    }
}
