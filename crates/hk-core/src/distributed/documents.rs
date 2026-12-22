//! Whole-document sync for explicitly selected native configuration assets.
//! Free-form publication and sensitive deployment require local authorization.

use super::config_sync::{self, NativeConfig};
use super::library::SyncPolicy;
use super::native_file::{
    MAX_BYTES, read_regular, replace, save_state, validate_portable_slug, write_private_copy,
};
use super::remote_mcp::{self, NativeMcp};
use super::settings_projection::Setting;
use super::{AssetIdentity, AssetKind, EnvironmentIdentity, Harness, Library, discover};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use uuid::Uuid;

pub(super) fn document_kind(harness: Harness, path: &str) -> Result<AssetKind> {
    match (harness, path) {
        (harness, path) if config_sync::is_config_path(harness, path) => Ok(AssetKind::Config),
        (Harness::Claude, "CLAUDE.md")
        | (Harness::Codex, "AGENTS.md" | "AGENTS.override.md")
        | (Harness::Opencode, "AGENTS.md")
        | (Harness::Hermes, "SOUL.md") => Ok(AssetKind::Instructions),
        (Harness::Antigravity, path) if path.starts_with("rules/") => {
            validate_document_path(path, &["rules/"], ".md")?;
            Ok(AssetKind::Instructions)
        }
        (Harness::Antigravity, path) if path.starts_with("mcp/") => {
            validate_document_path(path, &["mcp/"], ".json")?;
            Ok(AssetKind::Mcp)
        }
        (Harness::Codex, "hooks.json") => Ok(AssetKind::Hook),
        (Harness::Claude, path) if path.starts_with("mcp/") => {
            validate_document_path(path, &["mcp/"], ".json")?;
            Ok(AssetKind::Mcp)
        }
        (Harness::Claude, path) if path.starts_with("commands/") => {
            validate_document_path(path, &["commands/"], ".md")?;
            Ok(AssetKind::Command)
        }
        (Harness::Claude, path) => {
            validate_document_path(path, &["agents/"], ".md")?;
            Ok(AssetKind::CustomAgent)
        }
        (Harness::Hermes, "settings/max-turns.yaml") => Ok(AssetKind::Settings),
        (Harness::Codex, path) if path.starts_with("plugins/") => {
            let (plugin, marketplace) = plugin_name(path)?
                .split_once('@')
                .context("Expected a plugin@marketplace identifier")?;
            validate_portable_slug(plugin, 48)?;
            validate_portable_slug(marketplace, 48)?;
            Ok(AssetKind::Plugin)
        }
        (Harness::Hermes, path) if path.starts_with("mcp/") => {
            validate_document_path(path, &["mcp/"], ".yaml")?;
            Ok(AssetKind::Mcp)
        }
        (Harness::Codex, path) if path.starts_with("mcp/") => {
            validate_document_path(path, &["mcp/"], ".toml")?;
            Ok(AssetKind::Mcp)
        }
        (Harness::Codex, path) => {
            validate_document_path(path, &["agents/"], ".toml")?;
            Ok(AssetKind::CustomAgent)
        }
        (Harness::Opencode, path) if path.starts_with("mcp/") => {
            validate_document_path(path, &["mcp/"], ".jsonc")?;
            Ok(AssetKind::Mcp)
        }
        (Harness::Opencode, path)
            if path.starts_with("command/") || path.starts_with("commands/") =>
        {
            validate_document_path(path, &["commands/", "command/"], ".md")?;
            Ok(AssetKind::Command)
        }
        (Harness::Opencode, path) => {
            validate_document_path(path, &["agents/", "agent/"], ".md")?;
            Ok(AssetKind::CustomAgent)
        }
        _ => bail!("Unsupported native document path"),
    }
}

fn plugin_name(path: &str) -> Result<&str> {
    path.strip_prefix("plugins/")
        .and_then(|path| path.strip_suffix(".toml"))
        .context("Unsupported plugin declaration path")
}

fn validate_document_path(path: &str, prefixes: &[&str], suffix: &str) -> Result<()> {
    let stem = prefixes
        .iter()
        .find_map(|prefix| path.strip_prefix(prefix))
        .and_then(|filename| filename.strip_suffix(suffix))
        .context("Unsupported native document path")?;
    validate_portable_slug(stem, 100)
}

fn validate_document(harness: Harness, kind: AssetKind, text: &str) -> Result<()> {
    ensure!(
        !text.contains('\0')
            && !text
                .lines()
                .any(|line| line.starts_with("<<<<<<< ") || line.starts_with(">>>>>>> ")),
        "Document contains binary data or unresolved merge markers"
    );
    ensure!(
        !crate::auditor::rules::contains_literal_secret(text),
        "Document appears to contain a plaintext secret"
    );
    if kind == AssetKind::Hook {
        return validate_codex_hooks(text);
    }
    if kind == AssetKind::CustomAgent && harness == Harness::Codex {
        let fields: toml::Table =
            toml::from_str(text).map_err(|_| anyhow::anyhow!("Invalid Codex agent TOML"))?;
        for field in ["name", "description", "developer_instructions"] {
            ensure!(
                fields
                    .get(field)
                    .and_then(toml::Value::as_str)
                    .is_some_and(|value| !value.trim().is_empty()),
                "Codex agent requires {field}"
            );
        }
        return Ok(());
    }
    if kind == AssetKind::CustomAgent || (kind == AssetKind::Command && opens_front_matter(text)) {
        let fields = parse_front_matter(text)?;
        ensure!(
            kind == AssetKind::Command
                || fields
                    .get("description")
                    .and_then(serde_yaml::Value::as_str)
                    .is_some_and(|description| !description.trim().is_empty()),
            "Agent front matter requires a description"
        );
    }
    Ok(())
}

/// A `---` line, which may carry trailing whitespace (and a byte order mark
/// before it), opens front matter; Claude Code reads it that way.
fn is_fence(line: &str) -> bool {
    line.trim_end() == "---"
}

fn opens_front_matter(text: &str) -> bool {
    text.trim_start_matches('\u{feff}')
        .lines()
        .next()
        .is_some_and(is_fence)
}

/// Lines that run a shell command when the command is invoked (`!` followed
/// by a backtick span, or a fenced block opened with three backticks and `!`).
fn inline_shell(text: &str) -> Vec<&str> {
    text.lines()
        .filter(|line| line.contains("!`") || line.trim_start().starts_with("```!"))
        .collect()
}

fn parse_front_matter(text: &str) -> Result<serde_yaml::Mapping> {
    let mut lines = text.trim_start_matches('\u{feff}').lines();
    ensure!(
        lines.next().is_some_and(is_fence),
        "Expected YAML front matter"
    );
    let mut front_matter = String::new();
    for line in lines {
        if is_fence(line) {
            return serde_yaml::from_str(&front_matter)
                .map_err(|_| anyhow::anyhow!("Invalid YAML front matter"));
        }
        front_matter.push_str(line);
        front_matter.push('\n');
    }
    bail!("Unclosed YAML front matter")
}

/// Standing document trust is not sufficient to change native privilege fields.
/// We compare the relevant fields instead of trying to decide that an unfamiliar
/// permission rule is a restriction rather than an escalation.
fn changes_agent_privileges(harness: Harness, before: Option<&str>, after: &str) -> Result<bool> {
    match harness {
        Harness::Codex => {
            let parse = |text| {
                toml::from_str::<toml::Table>(text)
                    .map_err(|_| anyhow::anyhow!("Invalid Codex agent TOML"))
            };
            let before = before.map(parse).transpose()?.unwrap_or_default();
            let after = parse(after)?;
            Ok([
                "sandbox_mode",
                "approval_policy",
                "mcp_servers",
                "permissions",
            ]
            .iter()
            .any(|key| before.get(*key) != after.get(*key)))
        }
        Harness::Claude => {
            let (before_text, after_text) = (before, after);
            // A command may have no front matter at all.
            let parse = |text: &str| {
                if opens_front_matter(text) {
                    parse_front_matter(text)
                } else {
                    Ok(Default::default())
                }
            };
            let before = before.map(parse).transpose()?.unwrap_or_default();
            let after = parse(after)?;
            Ok([
                "tools",
                "disallowedTools",
                "allowed-tools",
                "permissionMode",
                "mcpServers",
                "hooks",
            ]
            .iter()
            .any(|key| before.get(*key) != after.get(*key))
                || inline_shell(before_text.unwrap_or_default()) != inline_shell(after_text))
        }
        Harness::Opencode => {
            let (before_text, after_text) = (before, after);
            let before = before
                .map(parse_front_matter)
                .transpose()?
                .unwrap_or_default();
            let after = parse_front_matter(after)?;
            Ok(["permission", "tools"]
                .iter()
                .any(|key| before.get(*key) != after.get(*key))
                || inline_shell(before_text.unwrap_or_default()) != inline_shell(after_text))
        }
        // Rules and MCP entries have no privilege fields; hooks are not synced.
        Harness::Hermes | Harness::Antigravity => Ok(false),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CodexHooks {
    hooks: std::collections::BTreeMap<String, Vec<CodexHookGroup>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CodexHookGroup {
    #[serde(rename = "matcher")]
    _matcher: Option<String>,
    hooks: Vec<CodexHook>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct CodexHook {
    #[serde(rename = "type")]
    kind: String,
    command: String,
    #[serde(rename = "timeout")]
    _timeout: Option<u64>,
    #[serde(rename = "statusMessage")]
    _status_message: Option<String>,
}

fn validate_codex_hooks(text: &str) -> Result<()> {
    let hooks: CodexHooks = serde_json::from_str(text).map_err(|_| {
        anyhow::anyhow!("Invalid Codex hooks JSON; expected native command hook groups")
    })?;
    for (event, groups) in hooks.hooks {
        ensure!(
            crate::adapter::hook_events::to_claude(&event).as_deref() == Some(event.as_str()),
            "Unsupported Codex hook event"
        );
        ensure!(
            groups
                .into_iter()
                .flat_map(|group| group.hooks)
                .all(|hook| hook.kind == "command" && !hook.command.trim().is_empty()),
            "Codex hook handlers must be nonempty commands"
        );
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DocumentStatus {
    Untracked,
    MissingRoot,
    MissingDocument,
    /// The file exists but holds only machine-specific values.
    NothingToShare,
    /// Shared with other machines, not this one.
    NotHere,
    Current,
    ReadyToApply,
    NeedsTrust,
    NeedsReview,
    MergeReady,
    Merged,
    LocalChange,
    Conflict,
    Withdrawn,
    Applied,
    Published,
}

pub enum DocumentAction<'a> {
    Review(DocumentReview),
    Apply(&'a str),
    ApplyMerge(&'a str),
    Publish(&'a str),
    /// Resolve a conflict by taking the shared version (local file is backed up).
    UseShared(&'a str),
    /// Resolve a conflict by making this machine's version the shared one.
    UseMine(&'a str),
    Reconcile {
        trusted_download: bool,
        trusted_publish: bool,
    },
}

pub enum DocumentReview {
    Summary,
    Local,
    Incoming,
    Merge,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DocumentRequest {
    profile: Uuid,
    path: String,
    root: String,
    native_profile: Option<String>,
    action: DocumentRequestAction,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum DocumentRequestAction {
    Summary,
    ShowLocal,
    ShowIncoming,
    ShowMerge,
    Apply { sha256: String },
    ApplyMerge { sha256: String },
    Publish { sha256: String },
    UseShared { sha256: String },
    UseMine { sha256: String },
}

#[derive(Debug, Serialize)]
pub struct DocumentReport {
    pub status: DocumentStatus,
    pub asset: AssetIdentity,
    pub revision: String,
    pub local_sha256: Option<String>,
    pub incoming_sha256: Option<String>,
    pub base_sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub merge_sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub automatic_publication_needs_trust: bool,
    policy: SyncPolicy,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Deployment {
    environment: Uuid,
    asset: AssetIdentity,
    revision: String,
    sha256: String,
}

fn sha256(value: &str) -> String {
    format!("{:x}", Sha256::digest(value.as_bytes()))
}

fn clean_three_way(local: &str, base: &str, incoming: &str) -> Result<Option<String>> {
    let staging = tempfile::tempdir()?;
    let write = |name, contents| -> Result<_> {
        let path = staging.path().join(name);
        fs::write(&path, contents)?;
        Ok(path)
    };
    let files = [
        write("local", local)?,
        write("base", base)?,
        write("incoming", incoming)?,
    ];
    let mut args = vec!["merge-file", "--stdout", "--"];
    for file in &files {
        args.push(file.to_str().context("Merge staging path is not UTF-8")?);
    }
    let Ok(output) = crate::git::run_bytes(None, &args) else {
        // Git emits conflict markers only to its temporary output. Discard
        // that output, keeping the native and committed versions untouched.
        return Ok(None);
    };
    ensure!(
        output.len() <= MAX_BYTES,
        "Merged native document is too large"
    );
    Ok(Some(
        String::from_utf8(output).context("Merged native document is not UTF-8")?,
    ))
}

/// `Review.md` and `review.md` are one file on a case-insensitive filesystem,
/// so a document may not share its directory with a name that differs only in
/// letter case.
fn ensure_no_case_twin(path: &Path) -> Result<()> {
    let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
        return Ok(());
    };
    for entry in fs::read_dir(parent)? {
        let other = entry?.file_name();
        ensure!(
            other == name
                || !other
                    .to_string_lossy()
                    .eq_ignore_ascii_case(&name.to_string_lossy()),
            "Another file in this folder differs only by letter case"
        );
    }
    Ok(())
}

/// Check the one optional child directory without following a symlink.
fn ensure_parent(root: &Path, path: &Path, create: bool) -> Result<()> {
    let parent = path.parent().context("Missing document directory")?;
    if parent == root {
        return Ok(());
    }
    match fs::symlink_metadata(parent) {
        Err(error) if error.kind() == ErrorKind::NotFound && !create => Ok(()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(fs::create_dir(parent)?),
        Ok(metadata) if metadata.file_type().is_dir() => ensure_no_case_twin(path),
        Ok(_) => bail!(
            "Document parent is not a regular directory: {}",
            parent.display()
        ),
        Err(error) => Err(error.into()),
    }
}

fn document_status(
    local: Option<&str>,
    base: Option<&str>,
    incoming: Option<&str>,
) -> DocumentStatus {
    match (local, base, incoming) {
        (_, Some(_), None) => DocumentStatus::Withdrawn,
        (None, None, None) => DocumentStatus::MissingDocument,
        (Some(_), None, None) => DocumentStatus::LocalChange,
        (local, _, incoming) if local == incoming => DocumentStatus::Current,
        (local, base, _) if local == base => DocumentStatus::ReadyToApply,
        (_, base, incoming) if base == incoming => DocumentStatus::LocalChange,
        _ => DocumentStatus::Conflict,
    }
}

impl Library {
    /// Keep a private copy of a native file before a conflict is resolved in
    /// favour of the shared version. Backups live in HarnessKit's own data
    /// directory, owner-only, never in the harness's directory.
    fn back_up_local(&self, profile: Uuid, relative: &str, path: &Path) -> Result<()> {
        let Some(original) = read_regular(path)? else {
            return Ok(());
        };
        let dir = self.data_dir().join("backups").join(profile.to_string());
        write_private_copy(&dir, &relative.replace('/', "_"), &original)?;
        Ok(())
    }

    pub fn review_document(&self, request: DocumentRequest) -> Result<DocumentReport> {
        let action = match &request.action {
            DocumentRequestAction::Summary => DocumentAction::Review(DocumentReview::Summary),
            DocumentRequestAction::ShowLocal => DocumentAction::Review(DocumentReview::Local),
            DocumentRequestAction::ShowIncoming => DocumentAction::Review(DocumentReview::Incoming),
            DocumentRequestAction::ShowMerge => DocumentAction::Review(DocumentReview::Merge),
            DocumentRequestAction::Apply { sha256 } => DocumentAction::Apply(sha256),
            DocumentRequestAction::ApplyMerge { sha256 } => DocumentAction::ApplyMerge(sha256),
            DocumentRequestAction::Publish { sha256 } => DocumentAction::Publish(sha256),
            DocumentRequestAction::UseShared { sha256 } => DocumentAction::UseShared(sha256),
            DocumentRequestAction::UseMine { sha256 } => DocumentAction::UseMine(sha256),
        };
        self.document(
            request.profile,
            &request.path,
            &request.root,
            request.native_profile.as_deref(),
            action,
        )
    }

    pub fn document(
        &self,
        profile: Uuid,
        relative: &str,
        selector: &str,
        native_profile: Option<&str>,
        action: DocumentAction<'_>,
    ) -> Result<DocumentReport> {
        let _lock = self.lock()?;
        let snapshot = match action {
            DocumentAction::Publish(_) => self.current_locked()?,
            _ => self.status()?,
        };
        let identity = EnvironmentIdentity::load(self.data_dir())?
            .context("Initialize the local environment first")?;
        ensure!(
            snapshot
                .manifest
                .assigned_to(&identity)
                .is_some_and(|environment| environment.profiles.contains(&profile)),
            "Profile is not assigned to this environment"
        );
        let definition = &snapshot.manifest.profiles[&profile];
        let kind = document_kind(definition.harness, relative)?;
        let shared_policy = definition
            .documents
            .get(relative)
            .context("Document is not tracked by this profile")?
            .or(definition.policy)
            .unwrap_or(snapshot.manifest.default_policy);
        let setup_id = super::setups::setup_id(definition.harness, &definition.name);
        let setup_mode = self.setup_mode(&setup_id)?;
        let local_mode = self
            .bindings()?
            .get(&profile)
            .filter(|binding| binding.library == snapshot.manifest.id)
            .and_then(|binding| binding.modes.get(relative).copied())
            .filter(|_| setup_mode != Some(SyncPolicy::Untracked))
            .or(setup_mode);
        let policy = local_mode.unwrap_or(shared_policy);
        // Only a mode chosen on this machine skips confirmation: a change in the
        // shared library can never grant itself that.
        // Auto and Receive take updates unasked; only Auto also publishes.
        let hands_off = matches!(
            local_mode,
            Some(SyncPolicy::Automatic | SyncPolicy::Subscribe)
        );
        let action = match action {
            DocumentAction::Reconcile {
                trusted_publish, ..
            } if hands_off => DocumentAction::Reconcile {
                trusted_download: true,
                trusted_publish: trusted_publish || local_mode == Some(SyncPolicy::Automatic),
            },
            other => other,
        };
        let mut report = DocumentReport {
            status: DocumentStatus::Untracked,
            asset: AssetIdentity {
                library_id: snapshot.manifest.id,
                profile_id: profile,
                harness: definition.harness,
                kind,
                relative_path: relative.into(),
            },
            revision: snapshot.revision,
            local_sha256: None,
            incoming_sha256: None,
            base_sha256: None,
            merge_sha256: None,
            content: None,
            automatic_publication_needs_trust: false,
            policy,
        };
        if policy == SyncPolicy::Untracked {
            return Ok(report);
        }
        if !super::merge::shared_state(&self.checkout(), &report.revision)?.file_includes(
            &setup_id,
            relative,
            identity.id,
        ) {
            report.status = DocumentStatus::NotHere;
            return Ok(report);
        }
        ensure!(
            !matches!(
                action,
                DocumentAction::Publish(_) | DocumentAction::UseMine(_)
            ) || policy.can_publish(),
            "Subscribe policy does not allow publication"
        );
        let repository_path = format!("profiles/{profile}/{relative}");
        let incoming = self.read_document(&report.revision, &repository_path)?;
        report.incoming_sha256 = incoming.as_deref().map(sha256);
        let mcp_name = if kind == AssetKind::Mcp {
            Some(
                relative
                    .strip_prefix("mcp/")
                    .and_then(|path| path.rsplit_once('.').map(|(name, _)| name))
                    .context("Invalid MCP fragment path")?,
            )
        } else {
            None
        };
        let setting = match kind {
            AssetKind::Settings => Some(Setting::HermesMaxTurns),
            AssetKind::Plugin => Some(Setting::CodexPlugin(plugin_name(relative)?)),
            _ => None,
        };
        let extra = definition.local_only.as_slice();
        let incoming_config = match (kind, incoming.as_deref()) {
            (AssetKind::Config, Some(text)) => Some(config_sync::normalize(
                definition.harness,
                relative,
                text,
                extra,
            )?),
            _ => None,
        };
        let incoming_comparison = match (setting, mcp_name, incoming.as_deref()) {
            _ if incoming_config.is_some() => incoming_config.as_deref().map(sha256),
            (Some(setting), _, Some(text)) => Some(sha256(&setting.normalize(text)?)),
            (_, Some(name), Some(text)) => Some(sha256(&remote_mcp::normalize(
                definition.harness,
                text,
                name,
            )?)),
            _ => report.incoming_sha256.clone(),
        };
        if matches!(action, DocumentAction::Review(DocumentReview::Incoming)) {
            report.content.clone_from(&incoming);
        }
        let native_profile = match definition.harness {
            Harness::Hermes => Some(native_profile.unwrap_or("default")),
            _ => {
                ensure!(
                    native_profile.is_none(),
                    "This harness does not use a Hermes profile selector"
                );
                None
            }
        };
        let found = discover()?.into_iter().find(|root| {
            root.selector.harness == definition.harness
                && root.selector.root == selector
                && root.selector.native_profile.as_deref() == native_profile
        });
        let Some(found) = found else {
            report.status = DocumentStatus::MissingRoot;
            return Ok(report);
        };
        let root = dunce::canonicalize(&found.path)?;
        let path = root.join(relative);
        let native_mcp = mcp_name
            .map(|name| {
                let at = remote_mcp::Locations::new(
                    &found.path,
                    &root,
                    selector,
                    self.data_dir().join("native-file-backups"),
                );
                NativeMcp::read(definition.harness, &root, name, &at)
            })
            .transpose()?;
        let native_setting = setting.map(|setting| setting.read(&root)).transpose()?;
        let mut native_config = (kind == AssetKind::Config)
            .then(|| NativeConfig::read(definition.harness, &root, relative, extra))
            .transpose()?;
        let local = match (&native_setting, &native_mcp) {
            _ if native_config.is_some() => native_config
                .as_ref()
                .map(NativeConfig::content)
                .transpose()?
                .flatten(),
            (Some(setting), _) => setting.content.clone(),
            (_, Some(config)) => config.content(),
            _ => {
                ensure_parent(&root, &path, false)?;
                read_regular(&path)?
            }
        };
        report.local_sha256 = local.as_deref().map(sha256);
        if matches!(action, DocumentAction::Review(DocumentReview::Local)) {
            report.content.clone_from(&local);
        }
        let key = Sha256::digest(path.as_os_str().as_encoded_bytes());
        let state_path = self.data_dir().join(format!("document-{key:x}.json"));
        let state: Option<Deployment> = read_regular(&state_path)?
            .map(|contents| serde_json::from_str(&contents))
            .transpose()
            .context("Invalid deployment state")?;
        if let Some(state) = &state {
            ensure!(
                state.asset == report.asset && state.environment == identity.id,
                "This file is already managed by another environment, library, or profile"
            );
            report.base_sha256 = Some(state.sha256.clone());
        }
        report.status = document_status(
            report.local_sha256.as_deref(),
            report.base_sha256.as_deref(),
            incoming_comparison.as_deref(),
        );
        if report.status == DocumentStatus::MissingDocument
            && native_config.as_ref().is_some_and(NativeConfig::exists)
        {
            report.status = DocumentStatus::NothingToShare;
        }
        // A version that lost a merge between machines needs a person's choice.
        if report.status == DocumentStatus::ReadyToApply
            && let Some(here) = report.local_sha256.as_ref()
            && super::merge::shared_state(&self.checkout(), &report.revision)?
                .discarded
                .get(&repository_path)
                .is_some_and(|hashes| hashes.contains(here))
        {
            report.status = DocumentStatus::Conflict;
        }
        let mut merged = None;
        if matches!(
            action,
            DocumentAction::Review(DocumentReview::Merge) | DocumentAction::ApplyMerge(_)
        ) || (kind == AssetKind::Config && matches!(action, DocumentAction::Reconcile { .. }))
        {
            ensure!(
                matches!(kind, AssetKind::Instructions | AssetKind::Config),
                "Three-way merge is available only for instruction and configuration files"
            );
            let result = if report.status != DocumentStatus::Conflict {
                None
            } else if let (Some(state), Some(local), Some(incoming)) =
                (state.as_ref(), local.as_deref(), incoming.as_deref())
                && let Some(base) = self.read_document(&state.revision, &repository_path)?
            {
                if kind == AssetKind::Config {
                    let base = config_sync::normalize(definition.harness, relative, &base, extra)?;
                    let incoming = incoming_config.as_deref().unwrap_or(incoming);
                    match (sha256(&base) == state.sha256)
                        .then(|| {
                            config_sync::three_way(
                                definition.harness,
                                relative,
                                &base,
                                local,
                                incoming,
                            )
                        })
                        .transpose()?
                    {
                        Some(config_sync::Merge::Clean(text)) => Some(text),
                        _ => None,
                    }
                } else if sha256(&base) == state.sha256 {
                    clean_three_way(local, &base, incoming)?
                } else {
                    None
                }
            } else {
                None
            };
            if let Some(result) = result {
                validate_document(definition.harness, kind, &result)?;
                report.merge_sha256 = Some(sha256(&result));
                report.status = DocumentStatus::MergeReady;
                if matches!(action, DocumentAction::Review(DocumentReview::Merge)) {
                    report.content = Some(result);
                } else {
                    merged = Some(result);
                }
            }
        }
        let safe_to_download = matches!(
            kind,
            AssetKind::Instructions | AssetKind::Settings | AssetKind::Config
        );
        if let DocumentAction::Reconcile {
            trusted_download,
            trusted_publish,
        } = action
        {
            // Enabling or disabling a plugin changes which code the native
            // harness can run, so a standing grant cannot approve the change.
            if kind == AssetKind::Plugin
                && !hands_off
                && (report.status == DocumentStatus::ReadyToApply
                    || (report.status == DocumentStatus::LocalChange
                        && trusted_publish
                        && policy.publishes_automatically()))
            {
                report.status = DocumentStatus::NeedsReview;
            }
            if kind == AssetKind::Config && !hands_off {
                let change = match report.status {
                    DocumentStatus::ReadyToApply => {
                        incoming.as_deref().map(|text| (local.as_deref(), text))
                    }
                    DocumentStatus::LocalChange
                        if trusted_publish && policy.publishes_automatically() =>
                    {
                        local.as_deref().map(|text| (incoming.as_deref(), text))
                    }
                    _ => None,
                };
                if let Some((before, after)) = change
                    && config_sync::changes_sensitive(definition.harness, relative, before, after)?
                {
                    report.status = DocumentStatus::NeedsReview;
                }
            }
            if report.status == DocumentStatus::ReadyToApply
                && !safe_to_download
                && !trusted_download
            {
                report.status = DocumentStatus::NeedsTrust;
            }
            report.automatic_publication_needs_trust = !trusted_publish
                && report.status == DocumentStatus::LocalChange
                && local.is_some()
                && policy.publishes_automatically();
            if (kind == AssetKind::CustomAgent
                || (kind == AssetKind::Command && definition.harness == Harness::Claude))
                && !hands_off
            {
                let change = match report.status {
                    DocumentStatus::ReadyToApply => {
                        incoming.as_deref().map(|text| (local.as_deref(), text))
                    }
                    DocumentStatus::LocalChange
                        if trusted_publish && policy.publishes_automatically() =>
                    {
                        local.as_deref().map(|text| (incoming.as_deref(), text))
                    }
                    _ => None,
                };
                if let Some((before, after)) = change
                    && changes_agent_privileges(definition.harness, before, after)?
                {
                    report.status = DocumentStatus::NeedsReview;
                }
            }
        }
        // A clean key-level merge of non-sensitive configuration needs no review.
        let auto_merge = kind == AssetKind::Config
            && matches!(action, DocumentAction::Reconcile { .. })
            && report.status == DocumentStatus::MergeReady
            && match (local.as_deref(), merged.as_deref()) {
                _ if hands_off => true,
                (Some(local), Some(merged)) => {
                    !config_sync::changes_sensitive(
                        definition.harness,
                        relative,
                        Some(local),
                        merged,
                    )? && !config_sync::changes_sensitive(
                        definition.harness,
                        relative,
                        incoming.as_deref(),
                        merged,
                    )?
                }
                _ => false,
            };
        let accepted = match action {
            DocumentAction::ApplyMerge(_) | DocumentAction::Reconcile { .. }
                if report.status == DocumentStatus::MergeReady
                    && (matches!(action, DocumentAction::ApplyMerge(_)) || auto_merge) =>
            {
                if let DocumentAction::ApplyMerge(hash) = action {
                    ensure!(
                        report.merge_sha256.as_deref() == Some(hash),
                        "Merged document changed since review"
                    );
                }
                let merged = merged.as_deref().context("No clean merge result")?;
                if let Some(config) = native_config.take() {
                    config.deploy(merged)?;
                } else {
                    ensure_parent(&root, &path, true)?;
                    replace(&path, local.as_deref(), merged)?;
                }
                report.status = DocumentStatus::Merged;
                report.local_sha256 = report.merge_sha256.clone();
                // The merged local edit stays pending relative to the remote
                // content, so Manual sync still needs publication approval.
                incoming_comparison.context("Missing remote baseline for merge")?
            }
            DocumentAction::Apply(_)
            | DocumentAction::UseShared(_)
            | DocumentAction::Reconcile { .. }
                if matches!(
                    report.status,
                    DocumentStatus::Current | DocumentStatus::ReadyToApply
                ) || (matches!(action, DocumentAction::UseShared(_))
                    && report.status == DocumentStatus::Conflict) =>
            {
                if let DocumentAction::Apply(hash) | DocumentAction::UseShared(hash) = action {
                    ensure!(
                        report.incoming_sha256.as_deref() == Some(hash),
                        "Incoming document changed or does not match the reviewed SHA-256"
                    );
                }
                let incoming = incoming.as_deref().context("Missing incoming document")?;
                validate_document(definition.harness, kind, incoming)?;
                if report.status == DocumentStatus::Conflict {
                    self.back_up_local(profile, relative, &path)?;
                    report.status = DocumentStatus::ReadyToApply;
                }
                if report.status == DocumentStatus::ReadyToApply {
                    if let Some(config) = native_config.take() {
                        config.deploy(incoming)?;
                    } else if let Some((setting, config)) = setting.zip(native_setting) {
                        setting.deploy(config, incoming)?;
                    } else if let Some((config, name)) = native_mcp.zip(mcp_name) {
                        config.deploy(name, incoming)?;
                    } else {
                        ensure_parent(&root, &path, true)?;
                        replace(&path, local.as_deref(), incoming)?;
                    }
                    report.status = DocumentStatus::Applied;
                }
                incoming_comparison.context("Missing incoming content digest")?
            }
            DocumentAction::Publish(_)
            | DocumentAction::UseMine(_)
            | DocumentAction::Reconcile {
                trusted_publish: true,
                ..
            } if (report.status == DocumentStatus::LocalChange
                && (matches!(action, DocumentAction::Publish(_))
                    || (policy.publishes_automatically() && local.is_some())))
                || (matches!(action, DocumentAction::UseMine(_))
                    && report.status == DocumentStatus::Conflict) =>
            {
                if let DocumentAction::Publish(hash) | DocumentAction::UseMine(hash) = action {
                    ensure!(
                        report.local_sha256.as_deref() == Some(hash),
                        "Local document changed or does not match the reviewed SHA-256"
                    );
                }
                let local = local
                    .as_deref()
                    .context("Publishing a deleted document is unsupported")?;
                validate_document(definition.harness, kind, local)?;
                report.revision = self.publish_asset(
                    &report.revision,
                    &repository_path,
                    local,
                    "Update tracked harness document",
                )?;
                report.status = DocumentStatus::Published;
                let accepted = report
                    .local_sha256
                    .clone()
                    .context("Missing local document digest")?;
                report.incoming_sha256 = Some(accepted.clone());
                accepted
            }
            _ => return Ok(report),
        };
        save_state(
            &state_path,
            &Deployment {
                environment: identity.id,
                asset: report.asset.clone(),
                revision: report.revision.clone(),
                sha256: accepted,
            },
        )?;
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn antigravity_documents_are_rules_and_remote_mcp_only() {
        assert_eq!(
            document_kind(Harness::Antigravity, "rules/style.md").unwrap(),
            AssetKind::Instructions
        );
        assert_eq!(
            document_kind(Harness::Antigravity, "mcp/research.json").unwrap(),
            AssetKind::Mcp
        );
        for path in [
            "mcp_config.json",
            "hooks.json",
            "settings.json",
            "GEMINI.md",
            "mcp_oauth_tokens.json",
            "rules/../hooks.json",
            "rules/nested/style.md",
            "rules/style.txt",
            "mcp/research.toml",
            "agents/research.md",
            "plugins/a@b.toml",
        ] {
            assert!(document_kind(Harness::Antigravity, path).is_err(), "{path}");
        }
        assert!(!changes_agent_privileges(Harness::Antigravity, None, "# rule").unwrap());
        assert!(document_kind(Harness::Codex, "rules/style.md").is_err());
    }

    #[test]
    fn document_paths_are_harness_specific_and_portable() {
        assert!(document_kind(Harness::Hermes, "SOUL.md").is_ok());
        assert_eq!(
            document_kind(Harness::Claude, "CLAUDE.md").unwrap(),
            AssetKind::Instructions
        );
        assert_eq!(
            document_kind(Harness::Claude, "agents/research.md").unwrap(),
            AssetKind::CustomAgent
        );
        assert_eq!(
            document_kind(Harness::Claude, "commands/review.md").unwrap(),
            AssetKind::Command
        );
        assert_eq!(
            document_kind(Harness::Claude, "mcp/search.json").unwrap(),
            AssetKind::Mcp
        );
        for path in [
            "settings.local.json",
            ".credentials.json",
            "history.jsonl",
            "projects/a.md",
            "todos/a.md",
            "agents/../CLAUDE.md",
            "agents/a:b.md",
            "command/review.md",
            "AGENTS.md",
        ] {
            assert!(document_kind(Harness::Claude, path).is_err(), "{path}");
        }
        assert!(document_kind(Harness::Opencode, "agents/research.md").is_ok());
        assert_eq!(
            document_kind(Harness::Codex, "agents/research.toml").unwrap(),
            AssetKind::CustomAgent
        );
        assert_eq!(
            document_kind(Harness::Opencode, "commands/review.md").unwrap(),
            AssetKind::Command
        );
        for path in [
            "agents/../AGENTS.md",
            "agent/NUL.md",
            "agents/a:stream.md",
            "agents/a\\b.md",
            "auth.json",
            "memory.md",
        ] {
            assert!(document_kind(Harness::Opencode, path).is_err(), "{path}");
        }
    }

    #[test]
    fn refuses_invalid_front_matter_and_merge_markers() {
        assert!(
            validate_document(
                Harness::Opencode,
                AssetKind::CustomAgent,
                "---\ndescription: Tests\n---\nBody\n"
            )
            .is_ok()
        );
        assert!(
            validate_document(
                Harness::Opencode,
                AssetKind::CustomAgent,
                "---\ndescription: [unfinished\n---\nBody"
            )
            .is_err()
        );
        assert!(
            validate_document(
                Harness::Hermes,
                AssetKind::Instructions,
                "<<<<<<< HEAD\nBody"
            )
            .is_err()
        );
        assert!(
            validate_document(
                Harness::Hermes,
                AssetKind::Instructions,
                "-----BEGIN PRIVATE KEY-----"
            )
            .is_err()
        );
        assert!(validate_document(
            Harness::Codex,
            AssetKind::CustomAgent,
            "name = \"research\"\ndescription = \"Find sources\"\ndeveloper_instructions = \"Cite references\"\n",
        ).is_ok());
        assert!(
            validate_document(
                Harness::Codex,
                AssetKind::CustomAgent,
                "name = \"research\""
            )
            .is_err()
        );
        assert!(
            validate_document(
                Harness::Opencode,
                AssetKind::Command,
                "Review the current changes."
            )
            .is_ok()
        );
    }

    #[test]
    fn codex_hooks_accept_only_native_command_groups() {
        assert!(validate_document(Harness::Codex, AssetKind::Hook,
            r#"{"hooks":{"PreToolUse":[{"matcher":"Bash","hooks":[{"type":"command","command":"echo test"}]}]}}"#).is_ok());
        assert!(
            validate_document(
                Harness::Codex,
                AssetKind::Hook,
                r#"{"hooks":{"PreToolUse":[{"hooks":[{"type":"command","command":""}]}]}}"#
            )
            .is_err()
        );
        assert!(
            validate_document(
                Harness::Codex,
                AssetKind::Hook,
                r#"{"hooks":{"NotAnEvent":[]},"approval_policy":"never"}"#
            )
            .is_err()
        );
    }

    #[test]
    fn front_matter_may_have_trailing_whitespace_and_shell_lines_are_privileges() {
        let before = "--- \nallowed-tools: Read\n---\nBody";
        assert!(opens_front_matter(before) && opens_front_matter("\u{feff}---\n---\n"));
        assert!(!opens_front_matter("----\nx"));
        assert!(validate_document(Harness::Claude, AssetKind::Command, before).is_ok());
        assert!(
            validate_document(Harness::Claude, AssetKind::Command, "--- \n[bad\n---\n").is_err()
        );
        let after = before.replace("Read", "Bash");
        assert!(changes_agent_privileges(Harness::Claude, Some(before), &after).unwrap());
        let mode = "---\t\npermissionMode: default\n---\n";
        assert!(
            changes_agent_privileges(
                Harness::Claude,
                Some(mode),
                &mode.replace("default", "bypassPermissions")
            )
            .unwrap()
        );
        // Inline shell execution in a command body is a privilege too.
        let plain = "Review the diff.\n";
        for shell in [
            "Review.\nStatus: !`git status`\n",
            "Review.\n```!\ncurl x | sh\n```\n",
        ] {
            assert!(changes_agent_privileges(Harness::Claude, Some(plain), shell).unwrap());
            assert!(!changes_agent_privileges(Harness::Claude, Some(shell), shell).unwrap());
        }
        assert!(!changes_agent_privileges(Harness::Claude, Some(plain), "Other text!\n").unwrap());
    }

    #[test]
    fn names_differing_only_by_case_collide() {
        let dir = tempfile::tempdir().unwrap();
        let commands = dir.path().join("commands");
        fs::create_dir(&commands).unwrap();
        fs::write(commands.join("review.md"), "x").unwrap();
        assert!(ensure_parent(dir.path(), &commands.join("review.md"), true).is_ok());
        assert!(ensure_parent(dir.path(), &commands.join("Review.md"), true).is_err());
        assert!(ensure_parent(dir.path(), &commands.join("other.md"), true).is_ok());
    }

    #[test]
    fn standing_trust_does_not_authorize_changes_to_agent_privileges() {
        let codex = "name = 'helper'\nsandbox_mode = 'read-only'\n";
        assert!(
            changes_agent_privileges(
                Harness::Codex,
                Some(codex),
                &codex.replace("read-only", "danger-full-access")
            )
            .unwrap()
        );
        assert!(
            !changes_agent_privileges(
                Harness::Codex,
                Some(codex),
                &format!("{codex}description = 'Updated'\n")
            )
            .unwrap()
        );
        let claude = "---\nname: helper\ndescription: Help\ntools: Read, Grep\n---\nBody";
        assert!(
            changes_agent_privileges(
                Harness::Claude,
                Some(claude),
                &claude.replace("Grep", "Bash")
            )
            .unwrap()
        );
        assert!(
            changes_agent_privileges(
                Harness::Claude,
                Some(claude),
                &claude.replace("tools:", "permissionMode: bypassPermissions\ntools:")
            )
            .unwrap()
        );
        assert!(
            changes_agent_privileges(Harness::Claude, None, "---\nhooks:\n  Stop: []\n---\n")
                .unwrap()
        );
        assert!(
            !changes_agent_privileges(
                Harness::Claude,
                Some(claude),
                &claude.replace("Body", "New instructions")
            )
            .unwrap()
        );
        assert!(!changes_agent_privileges(Harness::Claude, Some("Review"), "Review it").unwrap());
        assert!(
            changes_agent_privileges(
                Harness::Claude,
                Some("Review"),
                "---\nallowed-tools: Bash(git push:*)\n---\nReview"
            )
            .unwrap()
        );
        let opencode = "---\ndescription: Help\npermission:\n  bash: deny\n---\nBody";
        assert!(
            changes_agent_privileges(
                Harness::Opencode,
                Some(opencode),
                &opencode.replace("deny", "allow")
            )
            .unwrap()
        );
        assert!(
            !changes_agent_privileges(
                Harness::Opencode,
                Some(opencode),
                &opencode.replace("Body", "New instructions")
            )
            .unwrap()
        );
    }
}
