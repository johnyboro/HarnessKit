use super::skill_groups::{SkillGroup, SkillSelection};
use super::{DiscoveredRoot, EnvironmentIdentity, Harness, inventory::discover_at};
use crate::{HkError, git, sanitize};
use anyhow::{Context, Result, ensure};
use fs2::FileExt;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use uuid::Uuid;

const MANIFEST: &str = "harnesskit.json";
const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;

#[derive(Debug, Serialize)]
pub struct LibrarySnapshot {
    pub revision: String,
    pub manifest: LibraryManifest,
}

#[derive(Debug, Serialize)]
pub struct EnvironmentOverview {
    pub local: Option<EnvironmentIdentity>,
    pub roots: Vec<DiscoveredRoot>,
    pub library: Option<LibrarySnapshot>,
    pub bindings: BTreeMap<Uuid, super::Binding>,
    pub registered_roots: Vec<super::RegisteredRoot>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EnvironmentAssignments {
    pub expected_revision: String,
    pub environment: Uuid,
    pub profiles: BTreeSet<Uuid>,
    pub skill_groups: BTreeSet<Uuid>,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum LibrarySetup {
    Initialize { name: String },
    Connect { remote: String, branch: String },
    RegisterRoot { root: super::RegisteredRoot },
    UnregisterRoot { harness: Harness, name: String },
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryEdit {
    pub expected_revision: String,
    pub change: LibraryEditKind,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum LibraryEditKind {
    EnrollLocal,
    DefaultPolicy {
        policy: SyncPolicy,
    },
    SkillGroup {
        id: Option<Uuid>,
        name: String,
        members: BTreeSet<super::SkillReference>,
    },
    Profile {
        id: Option<Uuid>,
        name: String,
        harness: Harness,
        policy: Option<SyncPolicy>,
        documents: BTreeSet<String>,
        reasoning_effort: bool,
        document_policies: Option<BTreeMap<String, Option<SyncPolicy>>>,
        asset_policies: Option<BTreeMap<TrackedAsset, SyncPolicy>>,
    },
}

#[derive(Debug, Serialize)]
pub struct LibraryHistoryEntry {
    pub revision: String,
    pub date: String,
    pub subject: String,
}

#[derive(Debug, Serialize)]
pub struct LibraryDiff {
    pub revision: String,
    pub text: String,
    pub truncated: bool,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryManifest {
    pub version: u32,
    pub id: Uuid,
    #[serde(default, skip_serializing_if = "SyncPolicy::is_manual")]
    pub default_policy: SyncPolicy,
    #[serde(default)]
    pub profiles: BTreeMap<Uuid, ProfileDefinition>,
    #[serde(default)]
    pub environments: BTreeMap<Uuid, EnvironmentDefinition>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub skill_groups: BTreeMap<Uuid, SkillGroup>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ProfileDefinition {
    pub name: String,
    pub harness: Harness,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy: Option<SyncPolicy>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub assets: Vec<TrackedAsset>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub asset_policies: BTreeMap<TrackedAsset, SyncPolicy>,
    /// Exact native relative paths; no globs or project paths.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub documents: BTreeMap<String, Option<SyncPolicy>>,
    /// Extra dotted key patterns (`*` matches one segment) that stay local in
    /// whole-config documents, in addition to the built-in credential rules.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub local_only: Vec<String>,
    #[serde(default, skip_serializing_if = "SkillSelection::is_empty")]
    pub skills: SkillSelection,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncPolicy {
    Untracked,
    Subscribe,
    #[default]
    #[serde(alias = "manual_sync")]
    Manual,
    #[serde(alias = "auto_sync")]
    Automatic,
}

impl SyncPolicy {
    fn is_manual(&self) -> bool {
        *self == Self::Manual
    }

    pub(super) fn can_publish(self) -> bool {
        matches!(self, Self::Manual | Self::Automatic)
    }

    pub(super) fn publishes_automatically(self) -> bool {
        self == Self::Automatic
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TrackedAsset {
    CodexReasoningEffort,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct EnvironmentDefinition {
    pub name: String,
    #[serde(default)]
    pub profiles: Vec<Uuid>,
    #[serde(default, skip_serializing_if = "SkillSelection::is_empty")]
    pub skills: SkillSelection,
}

impl LibraryManifest {
    fn validate(&self) -> Result<()> {
        ensure!(
            self.version == 1,
            "Unsupported library version {}",
            self.version
        );
        ensure!(!self.id.is_nil(), "Library ID cannot be nil");
        for (id, group) in &self.skill_groups {
            ensure!(
                !id.is_nil() && !group.name.trim().is_empty(),
                "Invalid skill group {id}"
            );
            for skill in &group.members {
                skill.validate()?;
            }
        }
        for (id, profile) in &self.profiles {
            ensure!(
                !id.is_nil() && !profile.name.trim().is_empty(),
                "Invalid profile {id}"
            );
            ensure!(
                profile.assets.is_empty()
                    || (profile.harness == Harness::Codex
                        && profile.assets == [TrackedAsset::CodexReasoningEffort]),
                "Unsupported or repeated assets for profile {id}"
            );
            ensure!(
                profile
                    .asset_policies
                    .keys()
                    .all(|asset| profile.assets.contains(asset)),
                "Policy override for an untracked asset in profile {id}"
            );
            for path in profile.documents.keys() {
                super::documents::document_kind(profile.harness, path)
                    .with_context(|| format!("Unsupported document in profile {id}"))?;
            }
            for pattern in &profile.local_only {
                super::config_sync::validate_pattern(pattern)
                    .with_context(|| format!("Invalid local_only entry in profile {id}"))?;
            }
            // A whole-config document owns the file, so narrower fragments of
            // the same file would have two competing owners.
            if profile
                .documents
                .keys()
                .any(|path| super::config_sync::is_config_path(profile.harness, path))
            {
                ensure!(
                    profile.assets.is_empty()
                        && profile.documents.keys().all(|path| {
                            super::config_sync::is_config_path(profile.harness, path)
                                || !(path.starts_with("mcp/")
                                    || path.starts_with("plugins/")
                                    || path.starts_with("settings/"))
                        }),
                    "Profile {id} tracks a whole configuration file and cannot also track fragments of it"
                );
            }
            profile.skills.validate(&self.skill_groups)?;
        }
        for (id, environment) in &self.environments {
            ensure!(
                !id.is_nil() && !environment.name.trim().is_empty(),
                "Invalid environment {id}"
            );
            for profile in &environment.profiles {
                ensure!(
                    self.profiles.contains_key(profile),
                    "Environment {id} refers to unknown profile {profile}"
                );
            }
            environment.skills.validate(&self.skill_groups)?;
        }
        Ok(())
    }

    pub fn assigned_to(&self, identity: &EnvironmentIdentity) -> Option<&EnvironmentDefinition> {
        self.environments.get(&identity.id)
    }
}

/// A dedicated clone, kept separate from both native roots and skill caches.
/// The metadata reader never checks out files from an incoming revision.
pub struct Library {
    data_dir: PathBuf,
}

impl Library {
    pub fn new(data_dir: PathBuf) -> Self {
        Self { data_dir }
    }

    pub fn setup(&self, home: &Path, setup: LibrarySetup) -> Result<EnvironmentOverview> {
        match setup {
            LibrarySetup::Initialize { name } => {
                EnvironmentIdentity::initialize(&self.data_dir, &name)?;
            }
            LibrarySetup::Connect { remote, branch } => {
                self.connect(&remote, &branch)?;
            }
            LibrarySetup::RegisterRoot { root } => {
                self.register_root(home, root)?;
            }
            LibrarySetup::UnregisterRoot { harness, name } => {
                self.unregister_root(home, harness, &name)?;
            }
        }
        self.overview(home)
    }

    pub fn template(&self) -> Result<LibraryManifest> {
        let mut environments = BTreeMap::new();
        if let Some(identity) = EnvironmentIdentity::load(&self.data_dir)? {
            environments.insert(
                identity.id,
                EnvironmentDefinition {
                    name: identity.name,
                    profiles: Vec::new(),
                    skills: SkillSelection::default(),
                },
            );
        }
        Ok(LibraryManifest {
            version: 1,
            id: Uuid::new_v4(),
            default_policy: SyncPolicy::Manual,
            profiles: BTreeMap::new(),
            environments,
            skill_groups: BTreeMap::new(),
        })
    }

    pub fn connect(&self, remote: &str, branch: &str) -> Result<LibrarySnapshot> {
        validate_remote(remote)?;
        ensure!(
            !branch.starts_with('-') && !branch.starts_with('@') && !branch.is_empty(),
            "Expected a branch name"
        );
        git::run(None, &["check-ref-format", &format!("refs/heads/{branch}")])?;
        let _lock = self.lock()?;
        let dir = self.checkout();
        ensure!(!dir.exists(), "A library is already connected");
        let staging = tempfile::tempdir_in(&self.data_dir)?;
        let path = staging.path().join("checkout");
        let target = path.to_str().context("Library path is not UTF-8")?;
        let hooks = format!("core.hooksPath={}/disabled-hooks", staging.path().display());
        git::run(
            None,
            &["-c", &hooks, "clone", "--no-checkout", "--no-local", "--single-branch", "--no-tags",
                "--branch", branch, "--", remote, target],
        ).map_err(|_| anyhow::anyhow!("Could not clone that library branch; check the remote, branch and Git authentication"))?;
        let head = git::run(Some(&path), &["symbolic-ref", "HEAD"])
            .context("The requested library ref must be a branch")?;
        ensure!(
            head == format!("refs/heads/{branch}"),
            "Unexpected library branch"
        );
        let snapshot = read_snapshot(&path, "HEAD")?;
        fs::rename(path, dir)?;
        Ok(snapshot)
    }

    /// Reads the last accepted local revision, including when offline.
    pub fn status(&self) -> Result<LibrarySnapshot> {
        read_snapshot(&self.checkout(), "HEAD")
    }

    /// Recent desired-state changes in the accepted local Git history.
    pub fn assignment_history(&self) -> Result<Vec<LibraryHistoryEntry>> {
        let snapshot = self.status()?;
        let dir = self.checkout();
        let log = git::run(
            Some(&dir),
            &[
                "log",
                "--first-parent",
                "-n",
                "25",
                "--format=%H%x09%aI%x09%<(120,trunc)%s",
                &snapshot.revision,
                "--",
                MANIFEST,
            ],
        )?;
        Ok(log
            .lines()
            .filter_map(|line| {
                let mut fields = line.splitn(3, '\t');
                Some(LibraryHistoryEntry {
                    revision: fields.next()?.to_owned(),
                    date: fields.next()?.to_owned(),
                    subject: fields.next()?.trim_end().to_owned(),
                })
            })
            .collect())
    }

    pub fn assignment_diff(&self, revision: &str) -> Result<LibraryDiff> {
        ensure!(
            matches!(revision.len(), 40 | 64)
                && revision.bytes().all(|byte| byte.is_ascii_hexdigit()),
            "Expected a full Git commit ID"
        );
        let snapshot = self.status()?;
        let dir = self.checkout();
        git::run(
            Some(&dir),
            &["merge-base", "--is-ancestor", revision, &snapshot.revision],
        )
        .context("Revision is outside the accepted library history")?;
        // Bound both sides before running diff: even historical revisions may
        // contain large or non-regular objects we would never accept today.
        let parent_line = git::run(Some(&dir), &["rev-list", "--parents", "-n", "1", revision])?;
        for commit in parent_line.split_whitespace().take(2) {
            self.read_document(commit, MANIFEST)?;
        }
        let text = git::run_bytes(
            Some(&dir),
            &[
                "show",
                "--format=",
                "--diff-merges=first-parent",
                "--no-ext-diff",
                "--no-textconv",
                "--no-color",
                "--no-renames",
                revision,
                "--",
                MANIFEST,
            ],
        )?;
        let text = String::from_utf8_lossy(&text);
        const LIMIT: usize = 64 * 1024;
        let mut end = text.len().min(LIMIT);
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        Ok(LibraryDiff {
            revision: revision.to_owned(),
            text: text[..end].to_owned(),
            truncated: text.len() > LIMIT,
        })
    }

    pub fn overview(&self, home: &Path) -> Result<EnvironmentOverview> {
        let library = match fs::symlink_metadata(self.checkout()) {
            Ok(_) => Some(self.status()?),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(error.into()),
        };
        Ok(EnvironmentOverview {
            local: EnvironmentIdentity::load(&self.data_dir)?,
            roots: discover_at(home)?,
            library,
            bindings: self.bindings()?,
            registered_roots: super::roots::registered(home)?,
        })
    }

    /// Change desired assignments in Git. The target environment need not be
    /// online. The editor must have reviewed the current library revision.
    pub fn update_assignments(
        &self,
        change: EnvironmentAssignments,
    ) -> Result<LibrarySnapshot, HkError> {
        self.update_manifest(
            &change.expected_revision,
            "Update environment assignments",
            |manifest| {
                let environment = manifest
                    .environments
                    .get_mut(&change.environment)
                    .ok_or_else(|| HkError::NotFound("Environment is not registered".into()))?;
                let profiles: Vec<_> = change.profiles.into_iter().collect();
                if profiles == environment.profiles
                    && change.skill_groups == environment.skills.groups
                {
                    return Ok(false);
                }
                environment.profiles = profiles;
                environment.skills.groups = change.skill_groups;
                Ok(true)
            },
        )
    }

    pub fn edit(&self, edit: LibraryEdit) -> Result<LibrarySnapshot, HkError> {
        self.update_manifest(
            &edit.expected_revision,
            "Edit HarnessKit library",
            |manifest| {
                match edit.change {
                    LibraryEditKind::EnrollLocal => {
                        use std::collections::btree_map::Entry;
                        let identity = EnvironmentIdentity::load(self.data_dir())
                            .map_err(|error| HkError::Internal(error.to_string()))?
                            .ok_or_else(|| {
                                HkError::Validation("Initialize the local environment first".into())
                            })?;
                        if let Entry::Vacant(slot) = manifest.environments.entry(identity.id) {
                            slot.insert(EnvironmentDefinition {
                                name: identity.name,
                                profiles: Vec::new(),
                                skills: SkillSelection::default(),
                            });
                        } else {
                            return Ok(false);
                        }
                    }
                    LibraryEditKind::DefaultPolicy { policy } => {
                        if manifest.default_policy == policy {
                            return Ok(false);
                        }
                        manifest.default_policy = policy;
                    }
                    LibraryEditKind::SkillGroup { id, name, members } => {
                        let group = SkillGroup {
                            name: name.trim().to_owned(),
                            members,
                        };
                        if let Some(id) = id {
                            let current = manifest.skill_groups.get_mut(&id).ok_or_else(|| {
                                HkError::NotFound("Skill group does not exist".into())
                            })?;
                            if current.name == group.name && current.members == group.members {
                                return Ok(false);
                            }
                            *current = group;
                        } else {
                            manifest.skill_groups.insert(Uuid::new_v4(), group);
                        }
                    }
                    LibraryEditKind::Profile {
                        id,
                        name,
                        harness,
                        policy,
                        documents,
                        reasoning_effort,
                        document_policies,
                        asset_policies,
                    } => {
                        if name.trim().is_empty() {
                            return Err(HkError::Validation("Profile name cannot be empty".into()));
                        }
                        let mut current = if let Some(id) = id {
                            let profile = manifest.profiles.remove(&id).ok_or_else(|| {
                                HkError::NotFound("Profile does not exist".into())
                            })?;
                            if profile.harness != harness {
                                return Err(HkError::Validation(
                                    "An existing profile cannot change harness type".into(),
                                ));
                            }
                            profile
                        } else {
                            ProfileDefinition {
                                name: String::new(),
                                harness,
                                policy: None,
                                assets: Vec::new(),
                                asset_policies: BTreeMap::new(),
                                documents: BTreeMap::new(),
                                local_only: Vec::new(),
                                skills: SkillSelection::default(),
                            }
                        };
                        let name = name.trim().to_owned();
                        let assets = if reasoning_effort {
                            vec![TrackedAsset::CodexReasoningEffort]
                        } else {
                            Vec::new()
                        };
                        let id = id.unwrap_or_else(Uuid::new_v4);
                        let asset_policies = asset_policies.unwrap_or_else(|| {
                            current
                                .asset_policies
                                .iter()
                                .filter(|(asset, _)| assets.contains(asset))
                                .map(|(asset, policy)| (*asset, *policy))
                                .collect()
                        });
                        if document_policies.as_ref().is_some_and(|policies| {
                            policies.keys().any(|path| !documents.contains(path))
                        }) {
                            return Err(HkError::Validation(
                                "Policy override for an untracked document".into(),
                            ));
                        }
                        let documents: BTreeMap<_, _> = documents
                            .into_iter()
                            .map(|path| {
                                let policy = document_policies
                                    .as_ref()
                                    .and_then(|values| values.get(&path))
                                    .or_else(|| current.documents.get(&path))
                                    .copied()
                                    .flatten();
                                (path, policy)
                            })
                            .collect();
                        if current.name == name
                            && current.policy == policy
                            && current.assets == assets
                            && current.asset_policies == asset_policies
                            && current.documents == documents
                        {
                            manifest.profiles.insert(id, current);
                            return Ok(false);
                        }
                        current.name = name;
                        current.policy = policy;
                        current.assets = assets;
                        current.asset_policies = asset_policies;
                        current.documents = documents;
                        manifest.profiles.insert(id, current);
                    }
                }
                Ok(true)
            },
        )
    }

    fn update_manifest(
        &self,
        expected_revision: &str,
        message: &str,
        edit: impl FnOnce(&mut LibraryManifest) -> Result<bool, HkError>,
    ) -> Result<LibrarySnapshot, HkError> {
        let internal = |error: anyhow::Error| HkError::Internal(format!("{error:#}"));
        let _lock = self.lock().map_err(internal)?;
        let mut snapshot = self.refresh_locked().map_err(internal)?;
        if snapshot.revision != expected_revision {
            return Err(HkError::Conflict(
                "Library changed; reload it and try again".into(),
            ));
        }
        if !edit(&mut snapshot.manifest)? {
            return Ok(snapshot);
        }
        snapshot
            .manifest
            .validate()
            .map_err(|error| HkError::Validation(error.to_string()))?;
        let manifest = serde_json::to_string_pretty(&snapshot.manifest)?;
        if manifest.len() as u64 + 1 > MAX_MANIFEST_BYTES {
            return Err(HkError::Validation(
                "Updated library manifest is too large".into(),
            ));
        }
        snapshot.revision = self
            .publish_asset(
                &snapshot.revision,
                MANIFEST,
                &format!("{manifest}\n"),
                message,
            )
            .map_err(internal)?;
        Ok(snapshot)
    }

    /// Fetch and accept a validated fast-forward of the currently tracked branch.
    /// Keep the previous accepted revision if fetch or validation fails.
    pub fn refresh(&self) -> Result<LibrarySnapshot> {
        let _lock = self.lock()?;
        self.refresh_locked()
    }

    pub(super) fn refresh_locked(&self) -> Result<LibrarySnapshot> {
        let dir = self.checkout();
        let previous = read_snapshot(&dir, "HEAD")?;
        let hooks = format!("core.hooksPath={}/disabled-hooks", self.data_dir.display());
        git::run(Some(&dir), &["-c", &hooks, "fetch", "--no-tags", "origin"]).map_err(|_| {
            anyhow::anyhow!(
                "Could not fetch the library; the last accepted revision is still available"
            )
        })?;
        let next = read_snapshot(&dir, "@{upstream}")?;
        ensure!(
            next.manifest.id == previous.manifest.id,
            "Library ID changed"
        );
        git::run(
            Some(&dir),
            &[
                "merge-base",
                "--is-ancestor",
                &previous.revision,
                &next.revision,
            ],
        )
        .context("Library history diverged; refusing to replace the accepted revision")?;
        git::run(
            Some(&dir),
            &[
                "-c",
                &hooks,
                "update-ref",
                "HEAD",
                &next.revision,
                &previous.revision,
            ],
        )?;
        Ok(next)
    }

    pub(super) fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    fn checkout(&self) -> PathBuf {
        self.data_dir.join("library")
    }

    pub(super) fn read_asset(&self, revision: &str, path: &str) -> Result<String> {
        read_blob(&self.checkout(), revision, path, MAX_MANIFEST_BYTES)
    }

    pub(super) fn read_document(&self, revision: &str, path: &str) -> Result<Option<String>> {
        let dir = self.checkout();
        let entry = git::run(Some(&dir), &["ls-tree", revision, "--", path])?;
        if entry.is_empty() {
            return Ok(None);
        }
        read_blob(&dir, revision, path, MAX_MANIFEST_BYTES).map(Some)
    }

    /// Publish one validated blob without checking out repository files or
    /// applying Git attribute filters.
    pub(super) fn publish_asset(
        &self,
        parent: &str,
        path: &str,
        content: &str,
        message: &str,
    ) -> Result<String> {
        use std::io::Write;
        let dir = self.checkout();
        let run = |args: &[&str]| git::run(Some(&dir), args);
        let branch = run(&["symbolic-ref", "HEAD"])?;
        ensure!(
            branch.starts_with("refs/heads/"),
            "Expected a library branch"
        );
        let mut file = tempfile::NamedTempFile::new_in(&self.data_dir)?;
        file.write_all(content.as_bytes())?;
        file.flush()?;
        let file_path = file.path().to_str().context("Library path is not UTF-8")?;
        let blob = run(&["hash-object", "-w", "--no-filters", "--", file_path])?;
        // The private index is covered by the library lock and rebuilt on retry.
        run(&["read-tree", parent])?;
        run(&[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("100644,{blob},{path}"),
        ])?;
        let tree = run(&["write-tree"])?;
        // Containers and fresh servers often have no Git identity. Library
        // commits then use a neutral one rather than refusing to publish.
        let configured = |key: &str| run(&["config", "--get", key]).is_ok_and(|v| !v.is_empty());
        let mut commit_args = Vec::new();
        if !(configured("user.name") && configured("user.email")) {
            commit_args.extend([
                "-c",
                "user.name=HarnessKit",
                "-c",
                "user.email=harnesskit@localhost",
            ]);
        }
        commit_args.extend(["commit-tree", &tree, "-p", parent, "-m", message]);
        let commit = run(&commit_args)
            .context("Could not create library commit; check your Git author configuration")?;
        let hooks = format!("core.hooksPath={}/disabled-hooks", self.data_dir.display());
        // The commit is a direct child of parent. The explicit lease also
        // rejects a remote branch that was rewound or deleted since fetch.
        run(&["-c", &hooks, "push", &format!("--force-with-lease={branch}:{parent}"), "origin", &format!("{commit}:{branch}")])
            .map_err(|_| anyhow::anyhow!("Could not publish the library update; retry after checking connectivity, permissions, and remote changes"))?;
        run(&["-c", &hooks, "update-ref", "HEAD", &commit, parent])
            .context("Git accepted the push, but the local revision did not advance; refresh before retrying")?;
        Ok(commit)
    }

    pub(super) fn lock(&self) -> Result<File> {
        fs::create_dir_all(&self.data_dir)?;
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(self.data_dir.join("library.lock"))?;
        // Background sync and UI requests share this lock, so wait for the
        // current holder instead of failing the caller outright.
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            match FileExt::try_lock_exclusive(&file) {
                Ok(()) => return Ok(file),
                Err(_) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(50));
                }
                Err(error) => return Err(error).context("Library is busy"),
            }
        }
    }
}

pub(super) fn validate_remote(remote: &str) -> Result<()> {
    let invalid = || {
        anyhow::anyhow!("Expected a transport URL without embedded credentials or query parameters")
    };
    sanitize::validate_git_url(remote).map_err(|_| invalid())?;
    if let Some((scheme, rest)) = remote.split_once("://") {
        let authority = rest.split('/').next().unwrap_or_default();
        ensure!(
            !authority.contains('@') || (scheme == "ssh" && !authority.contains(':')),
            "{}",
            invalid()
        );
    }
    ensure!(
        !remote.contains(['?', '#']) && !remote.chars().any(char::is_control),
        "{}",
        invalid()
    );
    Ok(())
}

fn read_snapshot(dir: &Path, reference: &str) -> Result<LibrarySnapshot> {
    ensure!(
        fs::symlink_metadata(dir).is_ok_and(|metadata| metadata.file_type().is_dir())
            && fs::symlink_metadata(dir.join(".git"))
                .is_ok_and(|metadata| metadata.file_type().is_dir()),
        "No connected library checkout"
    );
    let revision = git::run(
        Some(dir),
        &["rev-parse", "--verify", &format!("{reference}^{{commit}}")],
    )?;
    let content = read_blob(dir, &revision, MANIFEST, MAX_MANIFEST_BYTES)?;
    let manifest: LibraryManifest =
        serde_json::from_str(&content).context("Invalid library manifest")?;
    manifest.validate()?;
    Ok(LibrarySnapshot { revision, manifest })
}

fn read_blob(dir: &Path, revision: &str, path: &str, max_bytes: u64) -> Result<String> {
    let entry = git::run(Some(dir), &["ls-tree", revision, "--", path])?;
    ensure!(
        entry.starts_with("100644 blob "),
        "Expected a regular non-executable library file: {path}"
    );
    let object = format!("{revision}:{path}");
    let size: u64 = git::run(Some(dir), &["cat-file", "-s", &object])?.parse()?;
    ensure!(
        size <= max_bytes,
        "Library file {path} exceeds {max_bytes} bytes"
    );
    String::from_utf8(git::run_bytes(Some(dir), &["cat-file", "blob", &object])?)
        .with_context(|| format!("Library file {path} is not valid UTF-8"))
}
