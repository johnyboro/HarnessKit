use super::library::{SyncPolicy, validate_remote};
use super::native_file::{read_regular, save_state, validate_portable_slug};
use super::skill_deployment::{install, live_digest};
use super::{EnvironmentIdentity, Harness, Library, discover};
use crate::auditor::{AuditInput, Auditor};
use crate::models::{AuditFinding, ExtensionKind, Source, SourceOrigin};
use crate::repositories::{self, RepositorySkill};
use crate::skill_package::{Package, PackageFile};
use crate::store::Store;
use anyhow::{Context, Result, ensure};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SkillReference {
    pub repository: String,
    pub path: String,
}

impl SkillReference {
    pub(super) fn validate(&self) -> Result<()> {
        validate_remote(&self.repository)?;
        ensure!(
            self.path == "."
                || self.path.split('/').all(|segment| {
                    !matches!(segment, "" | "." | "..")
                        && !segment.eq_ignore_ascii_case(".git")
                        && segment.bytes().all(|byte| {
                            byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.')
                        })
                }),
            "Invalid repository-relative skill path"
        );
        Ok(())
    }
}

impl std::str::FromStr for SkillReference {
    type Err = anyhow::Error;

    fn from_str(value: &str) -> Result<Self> {
        let (repository, path) = value
            .split_once('#')
            .context("Expected repository-url#skill-path")?;
        let skill = Self {
            repository: repository.to_owned(),
            path: path.to_owned(),
        };
        skill.validate()?;
        Ok(skill)
    }
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SkillGroup {
    pub name: String,
    #[serde(default)]
    pub members: BTreeSet<SkillReference>,
}

#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SkillSelection {
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub groups: BTreeSet<Uuid>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub include: BTreeSet<SkillReference>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub exclude: BTreeSet<SkillReference>,
}

impl SkillSelection {
    pub(super) fn is_empty(&self) -> bool {
        self.groups.is_empty() && self.include.is_empty() && self.exclude.is_empty()
    }

    pub(super) fn validate(&self, groups: &BTreeMap<Uuid, SkillGroup>) -> Result<()> {
        for id in &self.groups {
            ensure!(groups.contains_key(id), "Unknown skill group {id}");
        }
        for skill in self.include.iter().chain(&self.exclude) {
            skill.validate()?;
        }
        Ok(())
    }

    fn desired<'a>(
        &'a self,
        groups: &'a BTreeMap<Uuid, SkillGroup>,
    ) -> impl Iterator<Item = &'a SkillReference> {
        self.include
            .iter()
            .chain(self.groups.iter().flat_map(|id| &groups[id].members))
    }
}

fn effective_skills(
    profile: &SkillSelection,
    environment: &SkillSelection,
    groups: &BTreeMap<Uuid, SkillGroup>,
) -> BTreeSet<SkillReference> {
    let mut desired: BTreeSet<_> = profile.desired(groups).cloned().collect();
    desired.retain(|skill| !profile.exclude.contains(skill));
    desired.extend(environment.desired(groups).cloned());
    desired.retain(|skill| !environment.exclude.contains(skill));
    desired
}

#[derive(Debug, Serialize)]
pub struct SkillGroupPlan {
    pub revision: String,
    pub profile: Uuid,
    pub missing_root: bool,
    pub shared_directory: bool,
    pub items: Vec<SkillPlanItem>,
    pub policy: SyncPolicy,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SkillStatus {
    MissingRoot,
    RepositoryNotFollowed,
    MissingSkill,
    BundleNeedsManualInstall,
    NeedsApproval,
    AuditBlocked,
    DestinationConflict,
    Current,
    Installed,
    Error,
}

#[derive(Debug, Serialize)]
pub struct SkillPlanItem {
    pub skill: SkillReference,
    pub status: SkillStatus,
    pub repository_revision: Option<String>,
    pub sha256: Option<String>,
    pub destination: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reviewed_file: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<PackageFile>,
    pub executable_content: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub findings: Vec<AuditFinding>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

pub enum SkillAction<'a> {
    Plan,
    Show(&'a SkillReference),
    ShowFile(&'a SkillReference, &'a str),
    Approve(&'a SkillReference, &'a str),
    Reconcile(&'a BTreeSet<SkillReference>),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SkillReviewRequest {
    profile: Uuid,
    root: String,
    native_profile: Option<String>,
    action: SkillReviewAction,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum SkillReviewAction {
    Plan,
    Show {
        skill: SkillReference,
    },
    ShowFile {
        skill: SkillReference,
        file: String,
    },
    Approve {
        skill: SkillReference,
        sha256: String,
    },
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ManagedSkill {
    library: Uuid,
    environment: Uuid,
    skill: SkillReference,
    sha256: String,
    repository_revision: String,
}

struct SkillTarget {
    root: PathBuf,
    folders: &'static [&'static str],
    shared: bool,
}

impl SkillTarget {
    fn inspect(&self, name: Option<&str>, create: bool) -> Result<Option<PathBuf>> {
        let mut path = self.root.clone();
        for part in self.folders.iter().copied().chain(name) {
            path.push(part);
            match fs::symlink_metadata(&path) {
                Ok(metadata) if metadata.file_type().is_dir() => {}
                Ok(_) => anyhow::bail!(
                    "Skill destination component is not a regular directory: {}",
                    path.display()
                ),
                Err(error) if error.kind() == ErrorKind::NotFound && !create => return Ok(None),
                Err(error) if error.kind() == ErrorKind::NotFound => fs::create_dir(&path)?,
                Err(error) => return Err(error.into()),
            }
        }
        Ok(Some(path))
    }

    fn destination(&self, name: &str) -> PathBuf {
        self.folders
            .iter()
            .fold(self.root.clone(), |path, part| path.join(part))
            .join(name)
            .join("SKILL.md")
    }
}

fn target(
    harness: Harness,
    selector: &str,
    native_profile: Option<&str>,
) -> Result<Option<SkillTarget>> {
    ensure!(
        native_profile.is_none() || harness == Harness::Hermes,
        "Only Hermes uses a named native profile here"
    );
    let native_profile = (harness == Harness::Hermes).then(|| native_profile.unwrap_or("default"));
    let Some(root) = discover()?.into_iter().find(|root| {
        root.selector.harness == harness
            && root.selector.root == selector
            && root.selector.native_profile.as_deref() == native_profile
    }) else {
        return Ok(None);
    };
    let (root, folders, shared): (PathBuf, &[&str], bool) = match harness {
        Harness::Claude => (root.path, &["skills"], false),
        Harness::Codex => (crate::home_dir(), &[".agents", "skills"], true),
        Harness::Opencode => (root.path, &["skills"], false),
        Harness::Hermes => (root.path, &["skills", "local"], false),
        Harness::Antigravity => (root.path, &["skills"], false),
    };
    Ok(Some(SkillTarget {
        root: dunce::canonicalize(root)?,
        folders,
        shared,
    }))
}

fn read_skill_name(text: &str) -> Result<String> {
    let name = crate::scanner::parse_skill_frontmatter(text)
        .map(|(name, _, _)| name)
        .context("Skill front matter must contain a name")?;
    validate_portable_slug(&name, 80).context("Invalid skill installation name")?;
    Ok(name)
}

impl Library {
    pub fn review_skills(&self, request: SkillReviewRequest) -> Result<SkillGroupPlan> {
        let action = match &request.action {
            SkillReviewAction::Plan => SkillAction::Plan,
            SkillReviewAction::Show { skill } => SkillAction::Show(skill),
            SkillReviewAction::ShowFile { skill, file } => SkillAction::ShowFile(skill, file),
            SkillReviewAction::Approve { skill, sha256 } => SkillAction::Approve(skill, sha256),
        };
        self.skill_groups(
            request.profile,
            &request.root,
            request.native_profile.as_deref(),
            action,
        )
    }

    pub fn skill_groups(
        &self,
        profile: Uuid,
        selector: &str,
        native_profile: Option<&str>,
        action: SkillAction<'_>,
    ) -> Result<SkillGroupPlan> {
        let _lock = self.lock()?;
        let snapshot = if matches!(action, SkillAction::Approve(_, _)) {
            self.refresh_locked()?
        } else {
            self.status()?
        };
        let identity = EnvironmentIdentity::load(self.data_dir())?
            .context("Initialize the local environment first")?;
        let environment = snapshot
            .manifest
            .assigned_to(&identity)
            .filter(|definition| definition.profiles.contains(&profile))
            .context("Profile is not assigned to this environment")?;
        let definition = &snapshot.manifest.profiles[&profile];
        let policy = definition
            .policy
            .unwrap_or(snapshot.manifest.default_policy);
        let mut plan = SkillGroupPlan {
            revision: snapshot.revision,
            profile,
            missing_root: false,
            shared_directory: false,
            items: Vec::new(),
            policy,
        };
        if policy == SyncPolicy::Untracked {
            return Ok(plan);
        }
        let skills = effective_skills(
            &definition.skills,
            &environment.skills,
            &snapshot.manifest.skill_groups,
        );
        if let SkillAction::Show(skill)
        | SkillAction::ShowFile(skill, _)
        | SkillAction::Approve(skill, _) = &action
        {
            ensure!(
                skills.contains(skill),
                "Skill is not assigned to this profile"
            );
        }
        let target = target(definition.harness, selector, native_profile)?;
        let store = Mutex::new(Store::open(&self.data_dir().join("metadata.db"))?);
        let repositories = store.lock().list_repositories()?;
        plan.missing_root = target.is_none();
        plan.shared_directory = target.as_ref().is_some_and(|target| target.shared);
        let mut approvals = Vec::new();
        let mut refresh_errors = BTreeMap::new();
        for skill in skills {
            let mut item = SkillPlanItem {
                skill: skill.clone(),
                status: SkillStatus::MissingRoot,
                repository_revision: None,
                sha256: None,
                destination: None,
                content: None,
                reviewed_file: None,
                files: Vec::new(),
                executable_content: false,
                findings: Vec::new(),
                error: None,
            };
            if let Some(target) = &target {
                let repo = repositories
                    .iter()
                    .find(|repo| repo.url == skill.repository);
                let context = SkillContext {
                    store: &store,
                    data_dir: self.data_dir(),
                    target,
                    library: snapshot.manifest.id,
                    environment: identity.id,
                };
                if let (SkillAction::Reconcile(trusted), Some(repo)) = (&action, repo)
                    && trusted.contains(&skill)
                {
                    // Coalesce fetches across skills in the same repository,
                    // even when an editor triggers multiple reconciliation cycles.
                    let error = refresh_errors.entry(&repo.id).or_insert_with(|| {
                        let due = repo.last_synced_at.is_none_or(|last| {
                            chrono::Utc::now() - last >= chrono::Duration::seconds(30)
                        });
                        if !due {
                            return None;
                        }
                        repositories::sync_repository(
                            &store,
                            &self.data_dir().join("repos"),
                            &repo.id,
                        )
                        .err()
                        .map(|error| error.to_string())
                    });
                    if let Some(error) = error {
                        item.status = SkillStatus::Error;
                        item.error = Some(error.clone());
                        plan.items.push(item);
                        continue;
                    }
                }
                match context.inspect(&mut item, repo.map(|repo| repo.id.as_str()), &action) {
                    Ok(Some(approval)) => approvals.push((plan.items.len(), approval)),
                    Ok(None) => {}
                    Err(error) => {
                        item.status = SkillStatus::Error;
                        item.error = Some(error.to_string());
                    }
                }
            }
            plan.items.push(item);
        }
        // Compare by case-insensitive spelling so plans do not disagree across
        // case-sensitive and case-insensitive targets for a common name.
        let mut destinations = BTreeMap::<String, usize>::new();
        for item in &plan.items {
            if let Some(path) = &item.destination {
                *destinations
                    .entry(path.to_string_lossy().to_lowercase())
                    .or_default() += 1;
            }
        }
        for item in &mut plan.items {
            if let Some(path) = &item.destination
                && destinations[&path.to_string_lossy().to_lowercase()] > 1
            {
                item.status = SkillStatus::DestinationConflict;
            }
        }
        if let Some(target) = &target {
            for (index, approval) in approvals {
                let item = &mut plan.items[index];
                if matches!(
                    item.status,
                    SkillStatus::NeedsApproval | SkillStatus::Current
                ) {
                    match approval.deploy(target) {
                        Ok(true) => item.status = SkillStatus::Installed,
                        Ok(false) => item.status = SkillStatus::Current,
                        Err(error) => {
                            item.status = SkillStatus::Error;
                            item.error = Some(error.to_string());
                        }
                    }
                }
            }
        }
        Ok(plan)
    }

    /// Explicit local approval to follow a repository using the existing cache.
    pub fn follow_skill_repository(&self, url: &str) -> Result<String> {
        validate_remote(url)?;
        fs::create_dir_all(self.data_dir())?;
        let store = Mutex::new(Store::open(&self.data_dir().join("metadata.db"))?);
        let id = repositories::add_repository(&store, &self.data_dir().join("repos"), url)?;
        let url = store
            .lock()
            .get_repository(&id)?
            .context("Followed repository disappeared")?
            .url;
        Ok(url)
    }

    pub fn refresh_skill_repository(&self, url: &str) -> Result<()> {
        validate_remote(url)?;
        let store = Mutex::new(Store::open(&self.data_dir().join("metadata.db"))?);
        let repository = store
            .lock()
            .list_repositories()?
            .into_iter()
            .find(|repository| repository.url == url)
            .context("Repository is not followed locally")?;
        Ok(repositories::sync_repository(
            &store,
            &self.data_dir().join("repos"),
            &repository.id,
        )?)
    }
}

struct SkillContext<'a> {
    store: &'a Mutex<Store>,
    data_dir: &'a Path,
    target: &'a SkillTarget,
    library: Uuid,
    environment: Uuid,
}

struct Approval {
    name: String,
    original: Option<String>,
    package: Package,
    managed: ManagedSkill,
    state_path: PathBuf,
}

impl Approval {
    fn deploy(self, target: &SkillTarget) -> Result<bool> {
        let parent = target
            .inspect(None, true)?
            .context("Missing skill directory")?;
        let directory = parent.join(&self.name);
        let changed = self.original.as_deref() != Some(&self.managed.sha256);
        if changed {
            install(
                &self.package,
                &target.root,
                &directory,
                self.original.as_deref(),
            )?;
        }
        save_state(&self.state_path, &self.managed)?;
        Ok(changed)
    }
}

impl SkillContext<'_> {
    fn inspect(
        &self,
        item: &mut SkillPlanItem,
        repo_id: Option<&str>,
        action: &SkillAction<'_>,
    ) -> Result<Option<Approval>> {
        let Some(repo_id) = repo_id else {
            item.status = SkillStatus::RepositoryNotFollowed;
            return Ok(None);
        };
        let (commit, package) = match repositories::skill_package_at_path(
            self.store,
            &self.data_dir.join("repos"),
            repo_id,
            &item.skill.path,
        )? {
            RepositorySkill::Missing => {
                item.status = SkillStatus::MissingSkill;
                return Ok(None);
            }
            RepositorySkill::BundleNeedsManualInstall => {
                item.status = SkillStatus::BundleNeedsManualInstall;
                return Ok(None);
            }
            RepositorySkill::Available { commit, package } => (commit, package),
        };
        let content = package.markdown()?;
        let name = read_skill_name(content)?;
        let hash = package.digest();
        item.executable_content = package.executable_content();
        let reviewed_file = match action {
            SkillAction::Show(skill) if **skill == item.skill => Some("SKILL.md"),
            SkillAction::ShowFile(skill, file) if **skill == item.skill => Some(*file),
            _ => None,
        };
        if reviewed_file.is_some() {
            item.files = package.manifest();
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        if package.files.len() > 1 {
            item.status = SkillStatus::BundleNeedsManualInstall;
            return Ok(None);
        }
        item.repository_revision = Some(commit.clone());
        item.sha256 = Some(hash.clone());
        let destination = self.target.destination(&name);
        item.destination = Some(destination.clone());
        let existing_dir = self.target.inspect(Some(&name), false)?;
        let original = match &existing_dir {
            Some(directory) => {
                if fs::symlink_metadata(directory.join("SKILL.md.disabled")).is_ok() {
                    item.status = SkillStatus::DestinationConflict;
                    return Ok(None);
                }
                match live_digest(directory) {
                    Ok(digest) => digest,
                    Err(error) => {
                        item.status = SkillStatus::DestinationConflict;
                        item.error = Some(error.to_string());
                        return Ok(None);
                    }
                }
            }
            None => None,
        };
        let key = Sha256::digest(destination.as_os_str().as_encoded_bytes());
        let state_path = self.data_dir.join(format!("skill-{key:x}.json"));
        let state: Option<ManagedSkill> = read_regular(&state_path)?
            .map(|text| serde_json::from_str(&text))
            .transpose()
            .context("Invalid skill deployment state")?;
        let owned = state.as_ref().is_some_and(|state| {
            state.skill == item.skill
                && state.library == self.library
                && state.environment == self.environment
        });
        let matches = original.as_deref() == Some(hash.as_str());
        let local_unchanged = owned
            && state
                .as_ref()
                .is_some_and(|state| original.as_deref() == Some(state.sha256.as_str()));
        item.status = if state.is_some() && !owned {
            SkillStatus::DestinationConflict
        } else if matches && owned {
            SkillStatus::Current
        } else if matches || (existing_dir.is_none() && state.is_none()) || local_unchanged {
            SkillStatus::NeedsApproval
        } else {
            SkillStatus::DestinationConflict
        };
        let auto_install = item.status == SkillStatus::NeedsApproval
            && !item.executable_content
            && matches!(action, SkillAction::Reconcile(trusted) if trusted.contains(&item.skill));
        if auto_install
            || reviewed_file.is_some()
            || matches!(action, SkillAction::Approve(skill, _) if **skill == item.skill)
        {
            let now = chrono::Utc::now();
            let input = AuditInput {
                extension_id: format!("{}:{}", item.skill.repository, item.skill.path),
                kind: ExtensionKind::Skill,
                name: name.clone(),
                content: String::new(),
                raw_config: String::new(),
                source: Source {
                    origin: SourceOrigin::Git,
                    url: Some(item.skill.repository.clone()),
                    version: None,
                    commit_hash: Some(commit.clone()),
                    from_manifest: false,
                },
                file_path: item.skill.path.clone(),
                mcp_command: None,
                mcp_args: vec![],
                mcp_env: Default::default(),
                installed_at: now,
                updated_at: now,
                permissions: vec![],
                cli_parent_id: None,
                cli_meta: None,
                child_permissions: vec![],
                pack: None,
            };
            let auditor = Auditor::new();
            item.findings = package
                .text_files()
                .flat_map(|(path, text)| {
                    auditor
                        .audit(&AuditInput {
                            content: text.to_owned(),
                            file_path: format!("{}/{path}", item.skill.path),
                            ..input.clone()
                        })
                        .findings
                })
                .collect();
        }
        if let Some(path) = reviewed_file {
            let file = package
                .files
                .get(path)
                .context("Selected file is not part of this package")?;
            item.reviewed_file = Some(path.to_owned());
            if file.bytes.len() <= 256 * 1024
                && let Ok(text) = std::str::from_utf8(&file.bytes)
                && !text.contains('\0')
            {
                item.content = Some(text.to_owned());
            }
            return Ok(None);
        }
        if let SkillAction::Approve(skill, approved) = action
            && **skill == item.skill
        {
            ensure!(
                *approved == hash,
                "Skill changed or does not match the reviewed SHA-256"
            );
        } else if !auto_install {
            return Ok(None);
        }
        if auto_install
            && item.findings.iter().any(|finding| {
                matches!(
                    finding.severity,
                    crate::models::Severity::High | crate::models::Severity::Critical
                )
            })
        {
            item.status = SkillStatus::AuditBlocked;
            return Ok(None);
        }
        ensure!(
            !package
                .text_files()
                .any(|(_, text)| crate::auditor::rules::contains_literal_secret(text)),
            "Skill appears to contain a plaintext secret"
        );
        ensure!(
            !content.contains('\0')
                && !package.text_files().any(|(_, text)| text
                    .lines()
                    .any(|line| line.starts_with("<<<<<<< ") || line.starts_with(">>>>>>> "))),
            "Skill contains binary data or merge markers"
        );
        Ok(Some(Approval {
            name,
            original,
            package,
            managed: ManagedSkill {
                library: self.library,
                environment: self.environment,
                skill: item.skill.clone(),
                sha256: hash,
                repository_revision: commit,
            },
            state_path,
        }))
    }
}
