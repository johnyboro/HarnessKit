//! Locally authorized profile destinations and headless reconciliation.

use super::library::SyncPolicy;
use super::library::TrackedAsset;
use super::native_file::{read_regular, save_state};
use super::{
    DocumentAction, DocumentReport, DocumentReview, EnvironmentIdentity, Harness, Library,
    PreferenceAction, PreferenceReport, RootSelector, SkillAction, SkillGroupPlan, SkillReference,
    discover,
};
use anyhow::{Context, Result, ensure};
use notify::{Event, RecursiveMode, Watcher};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};
use uuid::Uuid;

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Binding {
    pub library: Uuid,
    pub profile: Uuid,
    pub selector: RootSelector,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root_path: Option<PathBuf>,
    #[serde(default, rename = "allow_publish", skip_serializing)]
    _previous_allow_publish: bool,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub trusted_documents: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub publish_documents: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub trusted_skills: BTreeSet<SkillReference>,
    /// This machine's own sync mode per document. It overrides the library's
    /// default, and choosing Auto sync here is this machine's consent to apply
    /// and publish that document without asking.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub modes: BTreeMap<String, SyncPolicy>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BindingRequest {
    pub profile: Uuid,
    pub root: String,
    pub native_profile: Option<String>,
    #[serde(default)]
    pub trusted_documents: BTreeSet<String>,
    #[serde(default)]
    pub publish_documents: BTreeSet<String>,
    #[serde(default)]
    pub trusted_skills: BTreeSet<SkillReference>,
    /// Omitted keeps the modes already chosen on this machine.
    #[serde(default)]
    pub modes: Option<BTreeMap<String, SyncPolicy>>,
}

#[derive(Debug, Serialize)]
pub struct Reconciliation {
    pub fetched_revision: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fetch_error: Option<String>,
    pub profiles: Vec<ProfileReconciliation>,
}

#[derive(Debug, Serialize)]
pub struct ProfileReconciliation {
    pub profile: Uuid,
    pub pending_binding: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preference: Option<Result<PreferenceReport, String>>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub documents: BTreeMap<String, Result<DocumentReport, String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skills: Option<Result<SkillGroupPlan, String>>,
}

impl Library {
    fn binding_path(&self) -> PathBuf {
        self.data_dir().join("bindings.json")
    }

    pub fn bindings(&self) -> Result<BTreeMap<Uuid, Binding>> {
        match read_regular(&self.binding_path())? {
            Some(contents) => serde_json::from_str(&contents).context("Invalid local bindings"),
            None => Ok(BTreeMap::new()),
        }
    }

    pub fn bind(&self, request: BindingRequest) -> Result<Binding> {
        let BindingRequest {
            profile,
            root,
            native_profile,
            trusted_documents,
            publish_documents,
            trusted_skills,
            modes,
        } = request;
        let _lock = self.lock()?;
        let snapshot = self.status()?;
        let identity = EnvironmentIdentity::load(self.data_dir())?
            .context("Initialize the local environment first")?;
        ensure!(
            snapshot
                .manifest
                .assigned_to(&identity)
                .is_some_and(|desired| desired.profiles.contains(&profile)),
            "Profile is not assigned to this environment"
        );
        let definition = &snapshot.manifest.profiles[&profile];
        let harness = definition.harness;
        ensure!(
            super::roots::builtin_root(harness, &root)
                || super::roots::registered(&crate::home_dir())?
                    .iter()
                    .any(|entry| entry.harness == harness && entry.name == root),
            "Unknown root selector for this harness"
        );
        ensure!(
            trusted_documents
                .iter()
                .chain(&publish_documents)
                .all(|path| definition.documents.contains_key(path)),
            "Only documents already tracked by this profile can be trusted"
        );
        for skill in &trusted_skills {
            skill.validate()?;
        }
        let native_profile = match harness {
            Harness::Hermes => {
                let name = native_profile.unwrap_or_else(|| "default".to_owned());
                ensure!(
                    crate::adapter::hermes::valid_profile_name(&name),
                    "Invalid Hermes profile name"
                );
                Some(name)
            }
            _ => {
                ensure!(
                    native_profile.is_none(),
                    "This harness does not use a Hermes profile selector"
                );
                None
            }
        };
        let selector = RootSelector {
            harness,
            root,
            native_profile,
        };
        let root_path = discover()?
            .into_iter()
            .find(|candidate| candidate.selector == selector)
            .map(|candidate| dunce::canonicalize(candidate.path))
            .transpose()?;
        ensure!(
            root_path.is_some()
                || (trusted_documents.is_empty()
                    && publish_documents.is_empty()
                    && trusted_skills.is_empty()),
            "Discover the native root before granting standing trust"
        );
        let mut bindings = self.bindings()?;
        let modes = modes.unwrap_or_else(|| {
            bindings
                .get(&profile)
                .filter(|previous| previous.library == snapshot.manifest.id)
                .map(|previous| previous.modes.clone())
                .unwrap_or_default()
        });
        ensure!(
            modes
                .keys()
                .all(|path| definition.documents.contains_key(path)),
            "Only documents already tracked by this profile can have a sync mode"
        );
        let binding = Binding {
            library: snapshot.manifest.id,
            profile,
            selector,
            root_path,
            _previous_allow_publish: false,
            trusted_documents,
            publish_documents,
            trusted_skills,
            modes,
        };
        ensure!(
            !bindings.values().any(|entry| entry.profile != profile
                && entry.library == binding.library
                && entry.selector == binding.selector),
            "A different profile is already bound to this local destination"
        );
        bindings.insert(profile, binding.clone());
        save_state(&self.binding_path(), &bindings)?;
        Ok(binding)
    }

    pub fn unbind(&self, profile: Uuid) -> Result<bool> {
        let _lock = self.lock()?;
        let mut bindings = self.bindings()?;
        let removed = bindings.remove(&profile).is_some();
        if removed {
            save_state(&self.binding_path(), &bindings)?;
        }
        Ok(removed)
    }

    pub fn reconcile(&self) -> Result<Reconciliation> {
        let (snapshot, fetch_error) = match self.refresh() {
            Ok(snapshot) => (snapshot, None),
            Err(error) => (self.status()?, Some(format!("{error:#}"))),
        };
        let identity = EnvironmentIdentity::load(self.data_dir())?
            .context("Initialize the local environment first")?;
        let environment = snapshot
            .manifest
            .assigned_to(&identity)
            .context("Local environment is not registered in the library")?;
        let bindings = self.bindings()?;
        let discovered = discover()?;
        let mut profiles = Vec::new();
        for id in environment
            .profiles
            .iter()
            .copied()
            .collect::<BTreeSet<_>>()
        {
            let definition = &snapshot.manifest.profiles[&id];
            let binding = bindings.get(&id).filter(|binding| {
                binding.library == snapshot.manifest.id
                    && binding.selector.harness == definition.harness
                    && binding.root_path.as_ref().is_none_or(|expected| {
                        discovered
                            .iter()
                            .find(|root| root.selector == binding.selector)
                            .is_none_or(|root| {
                                dunce::canonicalize(&root.path)
                                    .as_ref()
                                    .is_ok_and(|path| path == expected)
                            })
                    })
            });
            let mut profile = ProfileReconciliation {
                profile: id,
                pending_binding: binding.is_none(),
                preference: None,
                documents: BTreeMap::new(),
                skills: None,
            };
            let setup = super::setups::setup_id(definition.harness, &definition.name);
            if self.effective_mode(&setup)? == super::library::SyncPolicy::Untracked {
                profiles.push(profile);
                continue;
            }
            if let Some(binding) = binding {
                let selector = &binding.selector;
                let native_profile = selector.native_profile.as_deref();
                if definition
                    .assets
                    .contains(&TrackedAsset::CodexReasoningEffort)
                {
                    let action = if fetch_error.is_some() {
                        PreferenceAction::Review
                    } else {
                        PreferenceAction::Reconcile
                    };
                    profile.preference = Some(
                        self.codex_preference(id, &selector.root, action)
                            .map_err(|error| error.to_string()),
                    );
                }
                for path in definition.documents.keys() {
                    let action = if fetch_error.is_some() {
                        DocumentAction::Review(DocumentReview::Summary)
                    } else {
                        DocumentAction::Reconcile {
                            trusted_download: binding.trusted_documents.contains(path),
                            trusted_publish: binding.publish_documents.contains(path),
                        }
                    };
                    let result = self
                        .document(id, path, &selector.root, native_profile, action)
                        .map_err(|error| error.to_string());
                    profile.documents.insert(path.clone(), result);
                }
                if !definition.skills.is_empty() || !environment.skills.is_empty() {
                    let action = if fetch_error.is_some() {
                        SkillAction::Plan
                    } else {
                        SkillAction::Reconcile(&binding.trusted_skills)
                    };
                    profile.skills = Some(
                        self.skill_groups(id, &selector.root, native_profile, action)
                            .map_err(|error| error.to_string()),
                    );
                }
            }
            profiles.push(profile);
        }
        let report = Reconciliation {
            fetched_revision: snapshot.revision,
            fetch_error,
            profiles,
        };
        self.record_sync(&report)?;
        Ok(report)
    }

    pub fn watch(
        &self,
        interval: Duration,
        mut report: impl FnMut(Result<Reconciliation>),
    ) -> Result<()> {
        watch_loop(
            interval,
            || self.watch_directories(),
            |path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| {
                        matches!(
                            name,
                            "config.toml"
                                | "config.yaml"
                                | "opencode.json"
                                | "opencode.jsonc"
                                | "settings.json"
                                | "hooks.json"
                                | "mcp_config.json"
                                | "bindings.json"
                                | "native-roots.json"
                        ) || name.ends_with(".md")
                            || name.ends_with(".toml")
                    })
            },
            || report(self.reconcile()),
        )
    }

    fn watch_directories(&self) -> Result<BTreeSet<PathBuf>> {
        let bindings = self.bindings()?;
        let mut paths = BTreeSet::from([self.data_dir().to_owned()]);
        for root in discover()?.into_iter().filter(|root| {
            bindings
                .values()
                .any(|binding| binding.selector == root.selector)
        }) {
            for name in ["agents", "agent", "commands", "command"] {
                let subdirectory = root.path.join(name);
                if std::fs::symlink_metadata(&subdirectory)
                    .is_ok_and(|metadata| metadata.file_type().is_dir())
                {
                    paths.insert(subdirectory);
                }
            }
            paths.insert(root.path);
        }
        Ok(paths)
    }
}

pub(super) fn watch_loop(
    interval: Duration,
    mut directories: impl FnMut() -> Result<BTreeSet<PathBuf>>,
    matches_path: impl Fn(&Path) -> bool + Send + 'static,
    mut reconcile: impl FnMut(),
) -> Result<()> {
    ensure!(
        interval >= Duration::from_secs(1),
        "Poll interval must be at least one second"
    );
    let (sender, events) = mpsc::sync_channel(1);
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<Event>| {
        if event.is_ok_and(|event| {
            !event.kind.is_access() && event.paths.iter().any(|path| matches_path(path))
        }) {
            let _ = sender.try_send(());
        }
    })
    .ok();
    let mut watched = BTreeSet::new();
    loop {
        if let Some(watcher) = &mut watcher {
            let wanted = directories().unwrap_or_default();
            for directory in watched.difference(&wanted) {
                let _ = watcher.unwatch(directory);
            }
            let mut next: BTreeSet<_> = watched.intersection(&wanted).cloned().collect();
            for directory in wanted.difference(&watched) {
                if watcher
                    .watch(directory, RecursiveMode::NonRecursive)
                    .is_ok()
                {
                    next.insert(directory.clone());
                }
            }
            watched = next;
        }
        reconcile();
        let started = Instant::now();
        match events.recv_timeout(interval) {
            Ok(()) => {
                std::thread::sleep(Duration::from_millis(500));
                let _ = events.try_recv();
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                std::thread::sleep(interval.saturating_sub(started.elapsed()));
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
    }
}
