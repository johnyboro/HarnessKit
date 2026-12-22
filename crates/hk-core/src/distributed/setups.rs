//! A "setup" is one harness's configuration (or one named Hermes profile). It
//! is the thing people share: its skills, MCP servers, settings and agent files
//! follow it, and single files can be shared differently.

use super::bindings::BindingRequest;
use super::library::{ProfileDefinition, SyncPolicy};
use super::merge::{self, Audience, FileWrite, SharedState};
use super::{
    DiscoveredRoot, DocumentAction, DocumentReview, DocumentStatus, Harness, Library, discover,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ShareKind {
    /// Kept out of the library.
    Local,
    All,
    Selected,
}

#[derive(Debug, Clone, Serialize)]
pub struct Share {
    pub kind: ShareKind,
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub machines: BTreeSet<Uuid>,
}

impl Share {
    pub(super) fn local() -> Self {
        Self {
            kind: ShareKind::Local,
            machines: BTreeSet::new(),
        }
    }

    pub(super) fn of(audience: &Audience) -> Self {
        match &audience.machines {
            Some(machines) => Self {
                kind: ShareKind::Selected,
                machines: machines.clone(),
            },
            None => Self {
                kind: ShareKind::All,
                machines: BTreeSet::new(),
            },
        }
    }

    pub(super) fn audience(kind: ShareKind, machines: BTreeSet<Uuid>) -> Result<Option<Audience>> {
        Ok(match kind {
            ShareKind::Local => None,
            ShareKind::All => Some(Audience { machines: None }),
            ShareKind::Selected => {
                ensure!(!machines.is_empty(), "Choose at least one machine");
                Some(Audience {
                    machines: Some(machines),
                })
            }
        })
    }
}

#[derive(Debug, Serialize)]
pub struct SetupView {
    pub id: String,
    pub harness: Harness,
    /// The Hermes profile, for a named one.
    pub profile: Option<String>,
    /// Whether this machine has it.
    pub present: bool,
    pub share: Share,
    pub mode: SyncPolicy,
}

#[derive(Debug, Serialize)]
pub struct FileView {
    /// `<setup>:<relative path>`.
    pub key: String,
    pub setup: String,
    pub path: String,
    /// Where it is on this machine.
    pub absolute: Option<PathBuf>,
    pub size: u64,
    /// Shared differently from its setup.
    pub own_share: bool,
    pub share: Share,
    pub own_mode: Option<SyncPolicy>,
    pub mode: SyncPolicy,
    /// A document status, `local` when it is not shared, or `error`.
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// What reviewing the file needs.
    pub library_profile: Option<Uuid>,
    pub root: String,
    pub native_profile: Option<String>,
}

fn harness_name(harness: Harness) -> &'static str {
    match harness {
        Harness::Claude => "claude",
        Harness::Codex => "codex",
        Harness::Opencode => "opencode",
        Harness::Hermes => "hermes",
        Harness::Antigravity => "antigravity",
    }
}

fn make_id(harness: Harness, native_profile: Option<&str>) -> String {
    match native_profile {
        Some(name) if harness == Harness::Hermes && name != "default" => {
            format!("hermes@{name}")
        }
        _ => harness_name(harness).into(),
    }
}

/// The setup a library profile describes. Hermes profiles are named
/// "Hermes · <profile>".
pub(super) fn setup_id(harness: Harness, library_name: &str) -> String {
    make_id(
        harness,
        library_name.split_once(" · ").map(|(_, name)| name),
    )
}

pub(super) fn parse_setup(id: &str) -> Result<(Harness, Option<&str>)> {
    Ok(match id.split_once('@') {
        Some(("hermes", name)) if crate::adapter::hermes::valid_profile_name(name) => {
            (Harness::Hermes, Some(name))
        }
        None => (id.parse()?, None),
        _ => anyhow::bail!("Unknown setup"),
    })
}

fn library_name(id: &str) -> Result<String> {
    let (harness, profile) = parse_setup(id)?;
    let base = match harness {
        Harness::Claude => "Claude Code",
        Harness::Codex => "Codex",
        Harness::Opencode => "OpenCode",
        Harness::Hermes => "Hermes",
        Harness::Antigravity => "Antigravity",
    };
    Ok(match profile {
        Some(profile) => format!("{base} · {profile}"),
        None => base.into(),
    })
}

/// The same on every machine, so two that share a setup before hearing from
/// each other end up with one list of its files.
fn profile_id(setup: &str) -> Uuid {
    let mut bytes = [0; 16];
    bytes.copy_from_slice(&Sha256::digest(format!("harnesskit setup {setup}"))[..16]);
    uuid::Builder::from_random_bytes(bytes).into_uuid()
}

/// The standard configuration folder of each setup on this machine.
pub(super) fn local_roots() -> Result<BTreeMap<String, DiscoveredRoot>> {
    Ok(discover()?
        .into_iter()
        .filter(|root| root.selector.root == "default")
        .map(|root| {
            (
                make_id(
                    root.selector.harness,
                    root.selector.native_profile.as_deref(),
                ),
                root,
            )
        })
        .collect())
}

fn trackable(root: &DiscoveredRoot) -> impl Iterator<Item = String> + '_ {
    root.assets
        .iter()
        .filter(|asset| asset.trackable_document)
        .filter_map(|asset| Some(asset.relative_path.to_str()?.replace('\\', "/")))
}

fn excluded_file(state: &SharedState, setup: &str, path: &str) -> bool {
    state.excluded.contains_key(&format!("file:{setup}:{path}"))
}

impl Library {
    pub(super) fn shared_now(&self) -> Result<SharedState> {
        let head = self.status()?.revision;
        merge::shared_state(&self.checkout(), &head)
    }

    /// Change what every machine shares, optionally removing library files.
    pub(super) fn edit_state(
        &self,
        message: &str,
        remove: &[String],
        edit: impl FnOnce(&mut SharedState) -> Result<()>,
    ) -> Result<()> {
        let _lock = self.lock()?;
        let head = self.status()?.revision;
        let dir = self.checkout();
        let mut state = merge::shared_state(&dir, &head)?;
        edit(&mut state)?;
        merge::commit(
            &dir,
            &head,
            &[FileWrite {
                path: merge::STATE.into(),
                content: serde_json::to_vec_pretty(&state)?,
                executable: false,
            }],
            remove,
            message,
        )?;
        Ok(())
    }

    /// Library profiles holding this setup's files, the fullest first: new
    /// files join the list that machines already use.
    fn profiles_of(&self, setup: &str) -> Result<Vec<Uuid>> {
        let profiles = self.status()?.manifest.profiles;
        let mut found: Vec<_> = profiles
            .iter()
            .filter(|(_, profile)| setup_id(profile.harness, &profile.name) == setup)
            .collect();
        found.sort_by_key(|(id, profile)| (std::cmp::Reverse(profile.documents.len()), **id));
        Ok(found.into_iter().map(|(id, _)| *id).collect())
    }

    /// Replace the list of files a setup tracks.
    fn set_documents(&self, id: Option<Uuid>, setup: &str, paths: BTreeSet<String>) -> Result<()> {
        let id = id.unwrap_or_else(|| profile_id(setup));
        let name = library_name(setup)?;
        let harness = parse_setup(setup)?.0;
        let revision = self.status()?.revision;
        self.update_manifest(&revision, "Change which files are shared", |manifest| {
            let profile = manifest
                .profiles
                .entry(id)
                .or_insert_with(|| ProfileDefinition::new(name, harness));
            let documents = paths
                .into_iter()
                .map(|path| {
                    let policy = profile.documents.get(&path).copied().flatten();
                    (path, policy)
                })
                .collect();
            if profile.documents == documents {
                return Ok(false);
            }
            profile.documents = documents;
            Ok(true)
        })?;
        Ok(())
    }

    /// Make sure every file of a shared setup is in the library's list.
    pub(super) fn track_setup_files(&self, this_machine: Uuid) -> Result<()> {
        // Files shared before setups existed make their setup a shared one.
        let snapshot = self.status()?;
        let state = self.shared_now()?;
        let adopt: BTreeSet<String> = snapshot
            .manifest
            .profiles
            .values()
            .filter(|profile| !profile.documents.is_empty())
            .map(|profile| setup_id(profile.harness, &profile.name))
            .filter(|setup| !state.setups.contains_key(setup))
            .collect();
        if !adopt.is_empty() {
            self.edit_state("Share existing setups", &[], |state| {
                for setup in adopt {
                    state.setups.entry(setup).or_default();
                }
                Ok(())
            })?;
        }
        let roots = local_roots()?;
        self.share_new_setups(roots.keys())?;
        let state = self.shared_now()?;
        for setup in state.setups.keys() {
            let Some(root) = roots.get(setup) else {
                continue;
            };
            if !state.setup_includes(setup, this_machine)
                || self.effective_mode(setup)? == SyncPolicy::Untracked
            {
                continue;
            }
            let profiles = self.profiles_of(setup)?;
            let manifest = self.status()?.manifest;
            let tracked: BTreeSet<&String> = profiles
                .iter()
                .flat_map(|id| manifest.profiles[id].documents.keys())
                .collect();
            let missing: Vec<String> = trackable(root)
                .filter(|path| !tracked.contains(path) && !excluded_file(&state, setup, path))
                .collect();
            if missing.is_empty() {
                continue;
            }
            let id = profiles.first().copied();
            let mut paths: BTreeSet<String> = id
                .map(|id| manifest.profiles[&id].documents.keys().cloned().collect())
                .unwrap_or_default();
            paths.extend(missing);
            self.set_documents(id, setup, paths)
                .with_context(|| format!("Adding the files of {setup}"))?;
        }
        Ok(())
    }

    /// Stop keeping some of a setup's files in the library.
    fn drop_files(&self, setup: &str, only: Option<&str>) -> Result<()> {
        for id in self.profiles_of(setup)? {
            let manifest = self.status()?.manifest;
            let current: BTreeSet<String> =
                manifest.profiles[&id].documents.keys().cloned().collect();
            let keep: BTreeSet<String> = current
                .iter()
                .filter(|path| only.is_some_and(|only| only != path.as_str()))
                .cloned()
                .collect();
            if keep.len() == current.len() {
                continue;
            }
            let removed: Vec<String> = current
                .difference(&keep)
                .map(|path| format!("profiles/{id}/{path}"))
                .collect();
            self.set_documents(Some(id), setup, keep)?;
            self.edit_state("Keep files on their own machine", &removed, |_| Ok(()))?;
        }
        Ok(())
    }

    pub(super) fn share_setup(&self, setup: &str, audience: Option<Audience>) -> Result<()> {
        parse_setup(setup)?;
        if let Some(audience) = audience {
            return self.edit_state(&format!("Share {setup}"), &[], |state| {
                state.setups.insert(setup.into(), audience);
                state
                    .excluded
                    .retain(|key, _| !key.starts_with(&format!("file:{setup}:")));
                Ok(())
            });
        }
        // Remove it from the setup list first, so it is not picked up again.
        let prefix = format!("{setup}:");
        let skills = vec![format!("skills/{setup}")];
        self.edit_state(&format!("Stop sharing {setup}"), &skills, |state| {
            state.setups.remove(setup);
            state.files.retain(|key, _| !key.starts_with(&prefix));
            state
                .items
                .retain(|key, _| key.split('/').nth(1).is_none_or(|agent| agent != setup));
            Ok(())
        })?;
        self.drop_files(setup, None)
    }

    /// `None` returns a file to its setup's sharing; `Some(None)` keeps it on
    /// this machine.
    pub(super) fn share_file(
        &self,
        setup: &str,
        path: &str,
        share: Option<Option<Audience>>,
    ) -> Result<()> {
        let (harness, _) = parse_setup(setup)?;
        super::documents::document_kind(harness, path)?;
        let key = format!("{setup}:{path}");
        let excluded = format!("file:{key}");
        let keep_local = matches!(share, Some(None));
        self.edit_state(&format!("Change who gets {key}"), &[], |state| {
            state.files.remove(&key);
            state.excluded.remove(&excluded);
            match share {
                Some(Some(audience)) => {
                    state.files.insert(key.clone(), audience);
                }
                Some(None) => {
                    state.excluded.insert(excluded.clone(), true);
                }
                None => {}
            }
            Ok(())
        })?;
        if keep_local {
            return self.drop_files(setup, Some(path));
        }
        // An explicitly shared file is tracked even when its setup is not.
        let profiles = self.profiles_of(setup)?;
        let manifest = self.status()?.manifest;
        if self.shared_now()?.files.contains_key(&key)
            && !profiles
                .iter()
                .any(|id| manifest.profiles[id].documents.contains_key(path))
        {
            let id = profiles.first().copied();
            let mut paths: BTreeSet<String> = id
                .map(|id| manifest.profiles[&id].documents.keys().cloned().collect())
                .unwrap_or_default();
            paths.insert(path.into());
            self.set_documents(id, setup, paths)?;
        }
        Ok(())
    }

    pub(super) fn set_file_mode(
        &self,
        setup: &str,
        path: &str,
        mode: Option<SyncPolicy>,
    ) -> Result<()> {
        let manifest = self.status()?.manifest;
        let id = self
            .profiles_of(setup)?
            .into_iter()
            .find(|id| manifest.profiles[id].documents.contains_key(path))
            .context("Share this file first")?;
        let previous = self.bindings()?.remove(&id);
        let (selector_root, native_profile) = match &previous {
            Some(binding) => (
                binding.selector.root.clone(),
                binding.selector.native_profile.clone(),
            ),
            None => ("default".into(), parse_setup(setup)?.1.map(str::to_owned)),
        };
        let mut modes = previous
            .as_ref()
            .map(|binding| binding.modes.clone())
            .unwrap_or_default();
        match mode {
            Some(mode) => modes.insert(path.into(), mode),
            None => modes.remove(path),
        };
        let previous = previous.as_ref();
        self.bind(BindingRequest {
            profile: id,
            root: selector_root,
            native_profile,
            trusted_documents: previous
                .map(|binding| binding.trusted_documents.clone())
                .unwrap_or_default(),
            publish_documents: previous
                .map(|binding| binding.publish_documents.clone())
                .unwrap_or_default(),
            trusted_skills: previous
                .map(|binding| binding.trusted_skills.clone())
                .unwrap_or_default(),
            modes: Some(modes),
        })?;
        Ok(())
    }

    /// Every setup and file that is here or shared.
    pub(super) fn setup_views(&self) -> Result<(Vec<SetupView>, Vec<FileView>)> {
        let snapshot = self.status()?;
        let state = self.shared_now()?;
        let roots = local_roots()?;
        let bindings = self.bindings()?;

        let ids: BTreeSet<String> = roots.keys().chain(state.setups.keys()).cloned().collect();
        let mut setups = Vec::new();
        let mut files = Vec::new();
        for id in ids {
            let Ok((harness, profile)) = parse_setup(&id) else {
                continue;
            };
            let share = state.setups.get(&id).map_or_else(Share::local, Share::of);
            let mode = self.effective_mode(&id)?;
            let root = roots.get(&id);

            // Path -> the library profile that holds it.
            let mut paths: BTreeMap<String, Option<Uuid>> = root
                .map(|root| trackable(root).map(|path| (path, None)).collect())
                .unwrap_or_default();
            for library_profile in self.profiles_of(&id)? {
                for path in snapshot.manifest.profiles[&library_profile]
                    .documents
                    .keys()
                {
                    paths.insert(path.clone(), Some(library_profile));
                }
            }
            for (path, library_profile) in paths {
                let key = format!("{id}:{path}");
                let excluded = excluded_file(&state, &id, &path);
                let own = state.files.get(&key);
                let effective = match (excluded, own) {
                    (true, _) => Share::local(),
                    (false, Some(audience)) => Share::of(audience),
                    (false, None) => share.clone(),
                };
                let binding = library_profile.and_then(|id| bindings.get(&id));
                let own_mode = binding.and_then(|binding| binding.modes.get(&path).copied());
                let native_profile =
                    (harness == Harness::Hermes).then(|| profile.unwrap_or("default").to_owned());
                let (status, error) = match (library_profile, binding) {
                    (None, _) => ("local".into(), None),
                    (Some(_), None) => ("missing_root".into(), None),
                    (Some(library_profile), Some(binding)) => match self.document(
                        library_profile,
                        &path,
                        &binding.selector.root,
                        binding.selector.native_profile.as_deref(),
                        DocumentAction::Review(DocumentReview::Summary),
                    ) {
                        // Nothing to compare with: it has yet to be shared.
                        Ok(report)
                            if report.status == DocumentStatus::LocalChange
                                && report.incoming_sha256.is_none() =>
                        {
                            ("not_sent".into(), None)
                        }
                        Ok(report) => (status_name(report.status), None),
                        Err(error) => ("error".into(), Some(format!("{error:#}"))),
                    },
                };
                let absolute = root
                    .map(|root| root.path.join(&path))
                    .filter(|path| path.is_file());
                files.push(FileView {
                    size: absolute
                        .as_ref()
                        .and_then(|path| path.metadata().ok())
                        .map_or(0, |metadata| metadata.len()),
                    absolute,
                    own_share: excluded || own.is_some(),
                    share: effective,
                    own_mode,
                    mode: if mode == SyncPolicy::Untracked {
                        mode
                    } else {
                        own_mode.unwrap_or(mode)
                    },
                    status,
                    error,
                    library_profile,
                    root: binding
                        .map(|binding| binding.selector.root.clone())
                        .unwrap_or_else(|| "default".into()),
                    native_profile,
                    setup: id.clone(),
                    path,
                    key,
                });
            }
            setups.push(SetupView {
                harness,
                profile: profile.map(str::to_owned),
                present: root.is_some(),
                share,
                mode,
                id,
            });
        }
        Ok((setups, files))
    }
}

fn status_name(status: DocumentStatus) -> String {
    serde_json::to_value(status)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_else(|| "error".into())
}
