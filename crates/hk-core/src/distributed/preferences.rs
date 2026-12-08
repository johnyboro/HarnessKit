//! A deliberately narrow projection of Codex's native config.toml. The
//! complete document stays on the machine, including comments and credentials.

use super::library::{SyncPolicy, TrackedAsset};
use super::{AssetIdentity, AssetKind, EnvironmentIdentity, Harness, Library, discover};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, TrySendError};
use std::time::{Duration, Instant};
use toml_edit::{DocumentMut, Item, Value};
use uuid::Uuid;

const KEY: &str = "model_reasoning_effort";
const MAX_NATIVE_BYTES: usize = 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Effort {
    None,
    Minimal,
    Low,
    Medium,
    High,
    Xhigh,
}

impl Effort {
    fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Minimal => "minimal",
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Xhigh => "xhigh",
        }
    }

    fn read(document: &DocumentMut) -> Result<Option<Self>> {
        let Some(value) = document.get(KEY) else {
            return Ok(None);
        };
        Ok(Some(match value.as_str() {
            Some("none") => Self::None,
            Some("minimal") => Self::Minimal,
            Some("low") => Self::Low,
            Some("medium") => Self::Medium,
            Some("high") => Self::High,
            Some("xhigh") => Self::Xhigh,
            _ => anyhow::bail!("Unsupported value for {KEY}"),
        }))
    }
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PreferenceStatus {
    MissingRoot,
    ReadyToApply,
    Applied,
    Current,
    LocalChange,
    Conflict,
    Published,
    Untracked,
}

#[derive(Debug, Serialize)]
pub struct PreferenceReport {
    pub status: PreferenceStatus,
    pub asset: AssetIdentity,
    pub asset_path: String,
    pub revision: String,
    local: Option<Effort>,
    base: Option<Effort>,
    incoming: Option<Effort>,
    policy: SyncPolicy,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PreferenceAction {
    Review,
    Apply,
    Publish,
    Sync { authorize_automatic: bool },
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Deployment {
    environment: Uuid,
    library: Uuid,
    profile: Uuid,
    revision: String,
    applied: Effort,
}

struct NativeConfig {
    path: PathBuf,
    original: Option<String>,
    document: DocumentMut,
}

fn codex_root(selector: &str) -> Result<Option<PathBuf>> {
    ensure!(
        matches!(selector, "default" | "codex_home"),
        "Unknown Codex root selector"
    );
    let roots = discover()?;
    Ok(roots
        .into_iter()
        .find(|root| root.selector.harness == Harness::Codex && root.selector.root == selector)
        .map(|root| root.path))
}

impl NativeConfig {
    fn read(root: &Path) -> Result<Self> {
        let path = root.join("config.toml");
        let original = read_regular(&path)?;
        let document = parse(original.as_deref().unwrap_or_default())?;
        Ok(Self {
            path,
            original,
            document,
        })
    }

    fn deploy(mut self, incoming: Effort) -> Result<()> {
        let mut value = Value::from(incoming.as_str());
        if let Some(old) = self.document.get(KEY).and_then(Item::as_value) {
            *value.decor_mut() = old.decor().clone();
        }
        self.document[KEY] = Item::Value(value);
        let rendered = self.document.to_string();
        ensure!(
            Effort::read(&parse(&rendered)?)? == Some(incoming),
            "Could not render {KEY}"
        );
        let parent = self.path.parent().context("Missing native config parent")?;
        let mut pending = tempfile::NamedTempFile::new_in(parent)?;
        pending.write_all(rendered.as_bytes())?;
        if self.original.is_some() {
            pending
                .as_file()
                .set_permissions(fs::symlink_metadata(&self.path)?.permissions())?;
        }
        pending.as_file().sync_all()?;
        ensure!(
            read_regular(&self.path)? == self.original,
            "Native configuration changed during deployment; retry"
        );
        match self.original {
            Some(_) => {
                pending.persist(&self.path)?;
            }
            None => {
                pending.persist_noclobber(&self.path)?;
            }
        }
        Ok(())
    }
}

fn read_regular(path: &Path) -> Result<Option<String>> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    ensure!(
        metadata.file_type().is_file(),
        "Expected a regular file: {}",
        path.display()
    );
    let mut contents = String::new();
    fs::File::open(path)?
        .take((MAX_NATIVE_BYTES + 1) as u64)
        .read_to_string(&mut contents)
        .context("Could not read the configuration as UTF-8")?;
    ensure!(
        contents.len() <= MAX_NATIVE_BYTES,
        "Configuration is too large"
    );
    Ok(Some(contents))
}

fn parse(contents: &str) -> Result<DocumentMut> {
    // Parser diagnostics may include the source line and its credentials.
    contents
        .parse()
        .map_err(|_| anyhow::anyhow!("Invalid TOML configuration"))
}

impl Library {
    /// Run in the foreground for a service manager. Notifications reduce the
    /// delay after local edits; polling covers remote changes and missed events.
    pub fn watch_codex_preference(
        &self,
        profile: Uuid,
        selector: &str,
        authorize_automatic: bool,
        interval: Duration,
        mut report: impl FnMut(Result<PreferenceReport>),
    ) -> Result<()> {
        use notify::{Event, RecursiveMode, Watcher};
        ensure!(
            interval >= Duration::from_secs(1),
            "Poll interval must be at least one second"
        );
        let (sender, events) = mpsc::sync_channel(1);
        let mut watcher = notify::recommended_watcher(move |event: notify::Result<Event>| {
            if event.is_ok_and(|event| {
                !event.kind.is_access()
                    && event.paths.iter().any(|path| path.ends_with("config.toml"))
            }) {
                match sender.try_send(()) {
                    Ok(()) | Err(TrySendError::Full(_) | TrySendError::Disconnected(_)) => {}
                }
            }
        })
        .ok();
        let mut watched: Option<PathBuf> = None;
        // Polling remains active without notifications or a discovered root.
        loop {
            let root = codex_root(selector).ok().flatten();
            if root != watched {
                if let Some(watcher) = &mut watcher {
                    if let Some(old) = watched.take() {
                        let _ = watcher.unwatch(&old);
                    }
                    if let Some(path) = root
                        && watcher.watch(&path, RecursiveMode::NonRecursive).is_ok()
                    {
                        watched = Some(path);
                    }
                }
            }
            report(self.codex_preference(
                profile,
                selector,
                PreferenceAction::Sync {
                    authorize_automatic,
                },
            ));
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

    /// Export only the explicitly supported value, in native TOML. The caller
    /// reviews it and stages it in an ordinary authoring clone.
    pub fn export_codex_preference(selector: &str) -> Result<String> {
        let root = codex_root(selector)?.context("Selected Codex root was not discovered")?;
        let config = NativeConfig::read(&root)?;
        let effort =
            Effort::read(&config.document)?.with_context(|| format!("{KEY} is not set"))?;
        Ok(render(effort))
    }

    pub fn codex_preference(
        &self,
        profile: Uuid,
        selector: &str,
        action: PreferenceAction,
    ) -> Result<PreferenceReport> {
        let _lock = self.lock()?;
        let snapshot = if matches!(
            action,
            PreferenceAction::Publish | PreferenceAction::Sync { .. }
        ) {
            self.refresh_locked()?
        } else {
            self.status()?
        };
        let identity = EnvironmentIdentity::load(self.data_dir())?
            .context("Initialize the local environment first")?;
        let assignment = snapshot
            .manifest
            .assigned_to(&identity)
            .context("Local environment is not registered in the library")?;
        ensure!(
            assignment.profiles.contains(&profile),
            "Profile is not assigned to this environment"
        );
        let definition = &snapshot.manifest.profiles[&profile];
        ensure!(
            definition
                .assets
                .contains(&TrackedAsset::CodexReasoningEffort),
            "Profile does not track the Codex reasoning effort"
        );

        let policy = definition
            .asset_policies
            .get(&TrackedAsset::CodexReasoningEffort)
            .copied()
            .or(definition.policy)
            .unwrap_or(snapshot.manifest.default_policy);
        let asset_path = format!("profiles/{profile}/config.toml");
        let mut report = PreferenceReport {
            status: PreferenceStatus::Untracked,
            asset: AssetIdentity {
                library_id: snapshot.manifest.id,
                profile_id: profile,
                harness: Harness::Codex,
                kind: AssetKind::Settings,
                relative_path: "config.toml".into(),
            },
            asset_path,
            revision: snapshot.revision,
            local: None,
            base: None,
            incoming: None,
            policy,
        };
        if policy == SyncPolicy::Untracked {
            return Ok(report);
        }
        ensure!(
            action != PreferenceAction::Publish || policy != SyncPolicy::Subscribe,
            "Subscribe policy does not allow publication"
        );
        let document = parse(&self.read_asset(&report.revision, &report.asset_path)?)?;
        ensure!(document.len() == 1, "Library config may contain only {KEY}");
        let incoming =
            Effort::read(&document)?.with_context(|| format!("Library config must set {KEY}"))?;
        report.incoming = Some(incoming);
        report.status = PreferenceStatus::MissingRoot;

        let Some(root) = codex_root(selector)? else {
            return Ok(report);
        };
        let root = dunce::canonicalize(root)?;
        let config = NativeConfig::read(&root)?;
        let local = Effort::read(&config.document)?;
        // A deployment is scoped to the canonical destination; a different
        // profile cannot reuse the original profile's baseline.
        let digest = Sha256::digest(root.as_os_str().as_encoded_bytes());
        let state_path = self.data_dir().join(format!("codex-{digest:x}.json"));
        let state: Option<Deployment> = read_regular(&state_path)?
            .map(|contents| serde_json::from_str(&contents))
            .transpose()
            .context("Invalid local deployment state")?;
        if let Some(state) = &state {
            ensure!(
                state.environment == identity.id
                    && state.library == snapshot.manifest.id
                    && state.profile == profile,
                "This root was previously managed by another environment, library, or profile"
            );
        }
        let base = state.as_ref().map(|state| state.applied);
        report.local = local;
        report.base = base;
        report.status = if local == Some(incoming) {
            PreferenceStatus::Current
        } else if local == base {
            PreferenceStatus::ReadyToApply
        } else if base == Some(incoming) {
            PreferenceStatus::LocalChange
        } else {
            PreferenceStatus::Conflict
        };
        let accepted = match action {
            PreferenceAction::Apply | PreferenceAction::Sync { .. }
                if matches!(
                    report.status,
                    PreferenceStatus::ReadyToApply | PreferenceStatus::Current
                ) =>
            {
                if report.status == PreferenceStatus::ReadyToApply {
                    config.deploy(incoming)?;
                    report.status = PreferenceStatus::Applied;
                }
                incoming
            }
            PreferenceAction::Publish
            | PreferenceAction::Sync {
                authorize_automatic: true,
            } if report.status == PreferenceStatus::LocalChange
                && (action == PreferenceAction::Publish
                    || (policy == SyncPolicy::Automatic && local.is_some())) =>
            {
                let local = local.context("Publishing a deleted preference is unsupported")?;
                report.revision =
                    self.publish_asset(&report.revision, &report.asset_path, &render(local))?;
                report.status = PreferenceStatus::Published;
                local
            }
            _ => return Ok(report),
        };
        let deployment = Deployment {
            environment: identity.id,
            library: snapshot.manifest.id,
            profile,
            revision: report.revision.clone(),
            applied: accepted,
        };
        let mut pending = tempfile::NamedTempFile::new_in(self.data_dir())?;
        serde_json::to_writer_pretty(&mut pending, &deployment)?;
        pending.as_file().sync_all()?;
        pending.persist(state_path)?;
        Ok(report)
    }
}

fn render(effort: Effort) -> String {
    format!("{KEY} = \"{}\"\n", effort.as_str())
}
