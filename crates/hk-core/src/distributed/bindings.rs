//! Locally authorized profile destinations and headless reconciliation.

use super::library::TrackedAsset;
use super::native_file::{read_regular, save_state};
use super::{
    DocumentAction, DocumentReport, DocumentReview, EnvironmentIdentity, Harness, Library,
    PreferenceAction, PreferenceReport, RootSelector, SkillAction, SkillGroupPlan, discover,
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
    pub allow_publish: bool,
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

    pub fn bind(
        &self,
        profile: Uuid,
        root: &str,
        native_profile: Option<String>,
        allow_publish: bool,
    ) -> Result<Binding> {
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
        let harness = snapshot.manifest.profiles[&profile].harness;
        let override_root = match harness {
            Harness::Codex => "codex_home",
            Harness::Opencode => "opencode_config_dir",
            Harness::Hermes => "hermes_home",
        };
        ensure!(
            root == "default" || root == override_root,
            "Unknown root selector for this harness"
        );
        ensure!(
            !allow_publish || harness == Harness::Codex,
            "Automatic publication currently supports only the bounded Codex preference"
        );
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
        let binding = Binding {
            library: snapshot.manifest.id,
            profile,
            selector: RootSelector {
                harness,
                root: root.to_owned(),
                native_profile,
            },
            allow_publish,
        };
        let mut bindings = self.bindings()?;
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
            });
            let mut profile = ProfileReconciliation {
                profile: id,
                pending_binding: binding.is_none(),
                preference: None,
                documents: BTreeMap::new(),
                skills: None,
            };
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
                        PreferenceAction::Reconcile {
                            authorize_automatic: binding.allow_publish,
                        }
                    };
                    profile.preference = Some(
                        self.codex_preference(id, &selector.root, action)
                            .map_err(|error| error.to_string()),
                    );
                }
                for path in definition.documents.keys() {
                    let result = self
                        .document(
                            id,
                            path,
                            &selector.root,
                            native_profile,
                            DocumentAction::Review(DocumentReview::Summary),
                        )
                        .map_err(|error| error.to_string());
                    profile.documents.insert(path.clone(), result);
                }
                if !definition.skills.is_empty() || !environment.skills.is_empty() {
                    profile.skills = Some(
                        self.skill_groups(id, &selector.root, native_profile, SkillAction::Plan)
                            .map_err(|error| error.to_string()),
                    );
                }
            }
            profiles.push(profile);
        }
        Ok(Reconciliation {
            fetched_revision: snapshot.revision,
            fetch_error,
            profiles,
        })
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
                                | "opencode.json"
                                | "opencode.jsonc"
                                | "hooks.json"
                                | "bindings.json"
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
