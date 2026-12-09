//! Skills and MCP servers kept in step across machines.
//!
//! The library holds the desired state: each tracked item's on/off value and,
//! for skills, its files. Every machine decides for itself how much of that to
//! follow, through a per-item mode, and may override on/off locally.

use super::library::SyncPolicy;
use super::merge::{self, FileWrite, SharedItem, SharedState};
use super::{EnvironmentIdentity, Harness, Library, NodeRegistry, native_file::save_state};
use crate::adapter::AgentAdapter;
use crate::models::{ConfigScope, Extension, ExtensionKind};
use crate::store::Store;
use crate::{manager, scanner};
use anyhow::{Context, Result, ensure};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

const LOCAL: &str = "items.json";
const MAX_FILES: usize = 200;
const MAX_FILE: u64 = 4 * 1024 * 1024;
const MAX_SKILL: u64 = 8 * 1024 * 1024;

/// The running HarnessKit instance whose extensions are being synced.
pub struct Host<'a> {
    pub store: &'a Mutex<Store>,
    pub adapters: &'a [Box<dyn AgentAdapter>],
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Local {
    #[serde(default)]
    default_mode: SyncPolicy,
    #[serde(default)]
    items: BTreeMap<String, LocalItem>,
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
    SetDefaultMode {
        mode: SyncPolicy,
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
    SetEnabled {
        key: String,
        enabled: bool,
    },
    SetRemote {
        url: Option<String>,
        branch: Option<String>,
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
    pub error: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct Candidate {
    pub key: String,
    pub kind: String,
    pub agent: String,
    pub name: String,
}

#[derive(Debug, Serialize)]
pub struct ItemsReport {
    pub items: Vec<ItemView>,
    pub untracked: Vec<Candidate>,
    pub default_mode: SyncPolicy,
    pub remote: Option<String>,
    pub revision: String,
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

/// Global skills and MCP servers installed here, by item key.
fn installed(host: &Host<'_>) -> Result<BTreeMap<String, Extension>> {
    let store = host.store.lock();
    let projects = store.list_project_tuples();
    store.sync_scan(&scanner::scan_all(host.adapters, &projects))?;
    let mut found = BTreeMap::new();
    for row in store.list_extensions(None, None)? {
        let kind = match row.kind {
            ExtensionKind::Skill => "skill",
            ExtensionKind::Mcp => "mcp",
            _ => continue,
        };
        if !matches!(row.scope, ConfigScope::Global) || !valid_part(&row.name) {
            continue;
        }
        if kind == "skill" {
            let Some(dir) = skill_dir(&row) else {
                continue;
            };
            // The entry may itself be a link to a folder kept elsewhere.
            let real = fs::canonicalize(&dir).unwrap_or_else(|_| dir.clone());
            if [&dir, &real]
                .iter()
                .any(|path| path.parent().is_some_and(in_shared_folder))
            {
                found
                    .entry(format!("skill/{SHARED}/{}", row.name))
                    .or_insert_with(|| row.clone());
                continue;
            }
        }
        for agent in &row.agents {
            if valid_part(agent) {
                found
                    .entry(format!("{kind}/{agent}/{}", row.name))
                    .or_insert_with(|| row.clone());
            }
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

/// Files that stay on the machine they are on.
fn excluded(name: &str) -> bool {
    matches!(name, ".git" | "node_modules" | "__pycache__" | ".DS_Store")
        || name.starts_with(".env")
        || name.ends_with(".pem")
        || name.ends_with(".key")
        || name.starts_with("id_rsa")
        || name.starts_with("id_ed25519")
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
    rows: BTreeMap<String, Extension>,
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
        self.local
            .items
            .get(key)
            .and_then(|item| item.mode)
            .unwrap_or(self.local.default_mode)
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
            .and_then(skill_dir)
            .map(|dir| read_skill(&dir))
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
        let files = self.local_files(key)?;
        if !self.shared.items.contains_key(key) {
            let enabled = self.rows.get(key).is_none_or(|row| row.enabled);
            self.shared
                .items
                .insert(key.to_owned(), SharedItem { enabled });
        }
        self.commit(key, files.as_ref(), false)?;
        self.local.items.entry(key.to_owned()).or_default().base = files.as_ref().map(hash);
        Ok(())
    }

    fn deploy(&mut self, key: &str, files: &SkillFiles) -> Result<()> {
        let (_, agent, name) = parse_key(key)?;
        ensure!(
            files.contains_key("SKILL.md"),
            "The library copy has no SKILL.md"
        );
        let existing = self.rows.get(key).and_then(skill_dir);
        let target = match &existing {
            // Write through a linked skill rather than replacing the link.
            Some(dir) => fs::canonicalize(dir)?,
            None => {
                // Never widen who can see a skill: an agent's own skill goes
                // into that agent's own folder.
                let root = self
                    .host
                    .adapters
                    .iter()
                    .filter(|adapter| {
                        adapter.detect() && (agent == SHARED || adapter.name() == agent)
                    })
                    .flat_map(|adapter| adapter.skill_dirs())
                    .find(|dir| in_shared_folder(dir) == (agent == SHARED))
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
        if target.exists() {
            let stamp = chrono::Utc::now().format("%Y%m%dT%H%M%S%.3fZ");
            let backup = self
                .library
                .data_dir()
                .join(format!("backups/skills/{agent}-{name}.{stamp}"));
            fs::create_dir_all(&backup)?;
            copy_tree(&target, &backup, false)?;
            copy_tree(&target, &fresh, true)?;
            fs::rename(&target, staging.path().join("old"))?;
        }
        fs::rename(&fresh, &target)?;
        self.local.items.entry(key.to_owned()).or_default().base = Some(hash(files));
        self.changed = true;
        Ok(())
    }

    /// Compare one item and, when `act`, do whatever its mode allows unasked.
    fn evaluate(&mut self, key: &str, act: bool) -> Result<&'static str> {
        let mode = self.mode(key);
        if mode == SyncPolicy::Untracked {
            return Ok("off");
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
                if base.is_some() {
                    "removed_here"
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
        if self.mode(key) == SyncPolicy::Untracked {
            return Ok(());
        }
        if let Some(row) = self.rows.get(key)
            && row.enabled != wanted
        {
            let store = self.host.store.lock();
            manager::toggle_extension_with_adapters(&store, self.host.adapters, &row.id, wanted)?;
            self.changed = true;
        }
        Ok(())
    }

    fn refresh_rows(&mut self) -> Result<()> {
        if std::mem::take(&mut self.changed) {
            self.rows = installed(self.host)?;
        }
        Ok(())
    }

    fn report(&mut self, act: bool) -> Result<ItemsReport> {
        let keys: Vec<String> = self.shared.items.keys().cloned().collect();
        let mut items = Vec::new();
        for key in &keys {
            let Ok((kind, agent, name)) = parse_key(key) else {
                continue;
            };
            let (status, error) = match self.evaluate(key, act).and_then(|status| {
                self.refresh_rows()?;
                if act {
                    self.apply_enabled(key)?;
                    self.refresh_rows()?;
                }
                Ok(status)
            }) {
                Ok(status) => (status, None),
                Err(error) => ("error", Some(format!("{error:#}"))),
            };
            let row = self.rows.get(key);
            let shared_enabled = self.shared.items[key].enabled;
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
                error,
            });
        }
        let untracked = self
            .rows
            .keys()
            .filter(|key| !self.shared.items.contains_key(*key))
            .filter_map(|key| {
                let (kind, agent, name) = parse_key(key).ok()?;
                Some(Candidate {
                    key: key.clone(),
                    kind: kind.into(),
                    agent: agent.into(),
                    name: name.into(),
                })
            })
            .collect();
        Ok(ItemsReport {
            items,
            untracked,
            default_mode: self.local.default_mode,
            remote: self.library.remote(),
            revision: self.head()?,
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
            changed: false,
        };
        let result = work(&mut cycle);
        save_state(&self.data_dir().join(LOCAL), &cycle.local)?;
        result
    }

    /// Run one request from the UI and describe the outcome.
    pub fn items(
        &self,
        host: &Host<'_>,
        node_name: &str,
        request: ItemRequest,
    ) -> Result<ItemsReport> {
        self.ensure_local(node_name)?;
        match &request {
            ItemRequest::SetRemote { url, branch } => match url {
                Some(url) => {
                    self.connect(url, branch.as_deref().unwrap_or("main"))?;
                }
                None => self.disconnect()?,
            },
            ItemRequest::Sync => self.sync_files(node_name)?,
            _ => {}
        }
        self.with_cycle(host, |cycle| {
            let mut act = false;
            match request {
                ItemRequest::List => {}
                ItemRequest::Sync | ItemRequest::SetRemote { .. } => act = true,
                ItemRequest::Track { keys } => {
                    for key in keys {
                        ensure!(cycle.rows.contains_key(&key), "{key} is not installed here");
                        cycle.publish(&key)?;
                    }
                }
                ItemRequest::Untrack { key } => {
                    if cycle.shared.items.remove(&key).is_some() {
                        cycle.commit(&key, None, true)?;
                    }
                    cycle.local.items.remove(&key);
                }
                ItemRequest::SetMode { key, mode } => {
                    parse_key(&key)?;
                    cycle.local.items.entry(key).or_default().mode = Some(mode);
                    act = true;
                }
                ItemRequest::SetDefaultMode { mode } => {
                    cycle.local.default_mode = mode;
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
                ItemRequest::SetEnabled { key, enabled } => {
                    parse_key(&key)?;
                    let key = cycle.canonical(&key);
                    let tracked = cycle.shared.items.contains_key(&key);
                    cycle
                        .shared
                        .items
                        .insert(key.clone(), SharedItem { enabled });
                    // Keep the skill's files too, but never lose the on/off
                    // choice because they could not be published.
                    let published =
                        !tracked && cycle.rows.contains_key(&key) && cycle.publish(&key).is_ok();
                    if !published {
                        cycle.commit(&key, None, false)?;
                    }
                    cycle.local.items.entry(key.clone()).or_default().enabled = None;
                    cycle.apply_enabled(&key)?;
                }
            }
            cycle.refresh_rows()?;
            cycle.report(act)
        })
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

    /// Files: make every tracked document apply to this machine, then run the
    /// document engine under each file's mode.
    fn sync_files(&self, _node_name: &str) -> Result<()> {
        use super::{BindingRequest, EnvironmentAssignments, LibraryEdit, LibraryEditKind};
        let identity = EnvironmentIdentity::load(self.data_dir())?
            .context("Initialize the local environment first")?;
        let mut snapshot = self.status()?;
        if !snapshot.manifest.environments.contains_key(&identity.id) {
            snapshot = self.edit(LibraryEdit {
                expected_revision: snapshot.revision,
                change: LibraryEditKind::EnrollLocal,
            })?;
        }
        let environment = &snapshot.manifest.environments[&identity.id];
        let assigned: std::collections::BTreeSet<_> =
            environment.profiles.iter().copied().collect();
        let mut wanted = assigned.clone();
        // A named Hermes profile has to be matched to a local one by hand, so
        // only default destinations are set up automatically.
        let tracked: Vec<(uuid::Uuid, Harness)> = snapshot
            .manifest
            .profiles
            .iter()
            .filter(|(_, profile)| {
                !profile.documents.is_empty()
                    && !(profile.harness == Harness::Hermes && profile.name.contains('·'))
            })
            .map(|(id, profile)| (*id, profile.harness))
            .collect();
        let bindings = self.bindings()?;
        for (id, harness) in &tracked {
            let taken = bindings.values().any(|binding| {
                binding.profile != *id
                    && binding.selector.harness == *harness
                    && binding.selector.root == "default"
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
        for (id, _) in &tracked {
            if wanted.contains(id) && !bindings.contains_key(id) {
                // A harness that is not set up here simply stays unbound.
                let _ = self.bind(BindingRequest {
                    profile: *id,
                    root: "default".into(),
                    native_profile: None,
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
        self.sync_files(node_name)?;
        self.with_cycle(host, |cycle| cycle.report(true).map(drop))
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
        let call = |command: &str, body: serde_json::Value| -> Result<Exchange> {
            let (status, bytes) = registry.forward(node, command, serde_json::to_vec(&body)?)?;
            if status != 200 {
                let reason = serde_json::from_slice::<serde_json::Value>(&bytes)
                    .ok()
                    .and_then(|value| value["message"].as_str().map(str::to_owned))
                    .unwrap_or_else(|| format!("HTTP {status}"));
                anyhow::bail!("{reason}");
            }
            serde_json::from_slice(&bytes).context("Unexpected reply; is that machine up to date?")
        };
        let theirs = call(
            "library_export",
            serde_json::json!({ "have": self.status()?.revision }),
        )?;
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

    /// A request from the UI, with changes fetched from and delivered to the
    /// other machines around it.
    pub fn items_with_peers(
        &self,
        host: &Host<'_>,
        node_name: &str,
        request: ItemRequest,
    ) -> Result<ItemsResponse> {
        let registry = NodeRegistry::new(self.data_dir());
        if matches!(request, ItemRequest::List) {
            return Ok(ItemsResponse {
                report: self.items(host, node_name, request)?,
                peers: Vec::new(),
            });
        }
        self.ensure_local(node_name)?;
        self.sync_peers(&registry);
        let report = self.items(host, node_name, request)?;
        Ok(ItemsResponse {
            report,
            peers: self.sync_peers(&registry),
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
