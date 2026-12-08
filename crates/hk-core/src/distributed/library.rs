use super::{EnvironmentIdentity, Harness};
use crate::{git, sanitize};
use anyhow::{Context, Result, ensure};
use fs2::FileExt;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::path::{Path, PathBuf};
use uuid::Uuid;

const MANIFEST: &str = "harnesskit.json";
const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;

#[derive(Debug, Serialize)]
pub struct LibrarySnapshot {
    pub revision: String,
    pub manifest: LibraryManifest,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryManifest {
    pub version: u32,
    pub id: Uuid,
    #[serde(default)]
    pub profiles: BTreeMap<Uuid, ProfileDefinition>,
    #[serde(default)]
    pub environments: BTreeMap<Uuid, EnvironmentDefinition>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ProfileDefinition {
    pub name: String,
    pub harness: Harness,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct EnvironmentDefinition {
    pub name: String,
    #[serde(default)]
    pub profiles: Vec<Uuid>,
}

impl LibraryManifest {
    fn validate(&self) -> Result<()> {
        ensure!(
            self.version == 1,
            "Unsupported library version {}",
            self.version
        );
        ensure!(!self.id.is_nil(), "Library ID cannot be nil");
        for (id, profile) in &self.profiles {
            ensure!(
                !id.is_nil() && !profile.name.trim().is_empty(),
                "Invalid profile {id}"
            );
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

    /// Fetch and accept a validated fast-forward of the currently tracked branch.
    /// Keep the previous accepted revision if fetch or validation fails.
    pub fn refresh(&self) -> Result<LibrarySnapshot> {
        let _lock = self.lock()?;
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

    fn checkout(&self) -> PathBuf {
        self.data_dir.join("library")
    }

    fn lock(&self) -> Result<File> {
        fs::create_dir_all(&self.data_dir)?;
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(self.data_dir.join("library.lock"))?;
        FileExt::try_lock_exclusive(&file).context("Library is busy")?;
        Ok(file)
    }
}

fn validate_remote(remote: &str) -> Result<()> {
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
    let entry = git::run(Some(dir), &["ls-tree", &revision, "--", MANIFEST])?;
    ensure!(
        entry.starts_with("100644 blob "),
        "Expected a regular {MANIFEST} file in the library root"
    );
    let object = format!("{revision}:{MANIFEST}");
    let size: u64 = git::run(Some(dir), &["cat-file", "-s", &object])?.parse()?;
    ensure!(
        size <= MAX_MANIFEST_BYTES,
        "Library manifest exceeds {MAX_MANIFEST_BYTES} bytes"
    );
    let content = git::run(Some(dir), &["cat-file", "blob", &object])?;
    let manifest: LibraryManifest =
        serde_json::from_str(&content).context("Invalid library manifest")?;
    manifest.validate()?;
    Ok(LibrarySnapshot { revision, manifest })
}
