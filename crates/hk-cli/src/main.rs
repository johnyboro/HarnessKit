use anyhow::Result;
use clap::{Parser, Subcommand};
use colored::Colorize;
use comfy_table::{ContentArrangement, Table, presets::UTF8_FULL_CONDENSED};
use hk_core::{adapter, manager, models::*, scanner, service, store::Store};
use serde::Serialize;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

mod grouping;
use grouping::{ExtensionGroup, build_groups};

#[derive(Parser)]
#[command(
    name = "hk",
    about = "HarnessKit — manage your AI agent extensions",
    version
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Identify this environment and inspect its native configuration roots
    Environment {
        #[command(subcommand)]
        action: EnvironmentCommand,
    },
    /// Connect to and inspect a shared Git configuration library
    Library {
        #[command(subcommand)]
        action: LibraryCommand,
    },
    /// Show status overview
    Status,
    /// List extensions
    List {
        /// Filter by kind: skill, mcp, plugin, hook, cli
        #[arg(long)]
        kind: Option<ExtensionKind>,
        /// Filter by agent name
        #[arg(long)]
        agent: Option<String>,
        /// Filter by source pack (owner/repo)
        #[arg(long)]
        pack: Option<String>,
        /// Print extension inventory as JSON
        #[arg(long)]
        json: bool,
        /// List subcommand (e.g., "agents")
        sub: Option<String>,
    },
    /// Show extension details
    Info {
        /// Extension name
        name: String,
        /// Print extension details as JSON
        #[arg(long)]
        json: bool,
        /// Scope the extension is in: `global`, a project's name or its path
        #[arg(long)]
        scope: Option<String>,
    },
    /// Run security audit
    Audit {
        /// Audit a specific extension by name
        name: Option<String>,
        /// Filter by kind: skill, mcp, plugin, hook, cli
        #[arg(long)]
        kind: Option<ExtensionKind>,
        /// Only findings at or above this severity: low, medium, high, critical
        #[arg(long)]
        severity: Option<Severity>,
        /// Skip the scan and sync (use existing DB state)
        #[arg(long)]
        no_scan: bool,
    },
    /// Enable an extension (or all in a pack)
    Enable {
        /// Extension name
        name: Option<String>,
        /// Enable all extensions in a pack (owner/repo)
        #[arg(long)]
        pack: Option<String>,
        /// Scope the extension is in: `global`, a project's name or its path
        #[arg(long)]
        scope: Option<String>,
    },
    /// Disable an extension (or all in a pack)
    Disable {
        /// Extension name
        name: Option<String>,
        /// Disable all extensions in a pack (owner/repo)
        #[arg(long)]
        pack: Option<String>,
        /// Scope the extension is in: `global`, a project's name or its path
        #[arg(long)]
        scope: Option<String>,
    },
    /// Replace this program with the newest release
    Update {
        /// Only say whether a newer release exists
        #[arg(long)]
        check: bool,
        /// Take releases from this GitHub repository (owner/name) this time
        #[arg(long)]
        repo: Option<String>,
        /// Remember --repo for later updates
        #[arg(long)]
        save: bool,
    },
    /// Start the web UI server
    Serve {
        /// Port to listen on
        #[arg(long, default_value = "7070")]
        port: u16,

        /// Bind address (127.0.0.1 = local only, 0.0.0.0 = all interfaces)
        #[arg(long, default_value = "127.0.0.1")]
        host: String,

        /// Allow direct owner logins to manage access on a specific private --host IP.
        /// Also listens on loopback. Never use on an unprotected network.
        #[arg(long, conflicts_with_all = ["no_token", "node_host"])]
        allow_remote_owner: bool,

        /// Additional address for registered nodes only (for example a Tailscale IP).
        #[arg(long, conflicts_with = "no_token")]
        node_host: Option<std::net::IpAddr>,

        /// Access token. If omitted, a persistent token is auto-generated and
        /// stored at ~/.harnesskit/web-token (mode 0600). Prefer this over
        /// passing --token on shared hosts: command-line args are visible to
        /// other users via `ps`/`/proc/<pid>/cmdline`.
        #[arg(long)]
        token: Option<String>,

        /// Disable authentication entirely (no token). Only safe on a trusted
        /// single-user machine — on a shared host (e.g. an HPC login node)
        /// loopback is not isolated per-user, so any local user could connect.
        #[arg(long)]
        no_token: bool,

        /// Node label shown in the web UI (defaults to the machine hostname).
        /// Useful when opening multiple tabs against different remote nodes.
        #[arg(long)]
        name: Option<String>,
        /// Enable read-only peer status with a separate owner-only token file
        #[arg(long, conflicts_with = "no_token")]
        peer_token_file: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
enum EnvironmentCommand {
    /// Create a persistent local environment identity
    Init { name: String },
    /// Show the local identity, if initialized
    Status,
    /// List profile roots and candidate assets as JSON
    Discover,
    /// Register an additional existing native configuration root
    AddRoot {
        harness: hk_core::distributed::Harness,
        name: String,
        path: PathBuf,
    },
    /// Remove a root registration without deleting any files
    RemoveRoot {
        harness: hk_core::distributed::Harness,
        name: String,
    },
}

#[derive(Subcommand)]
enum LibraryCommand {
    /// Query an opted-in HarnessKit peer without contacting the Git remote
    PeerStatus {
        url: String,
        #[arg(long)]
        token_file: PathBuf,
    },
    /// Print a starter harnesskit.json with the existing local identity, if initialized
    Template,
    /// Connect to a Git branch containing harnesskit.json
    Connect {
        remote: String,
        #[arg(long, default_value = "main")]
        branch: String,
    },
    /// Read the last accepted library revision, even when offline
    Status,
    /// Fetch and validate the latest library metadata
    Refresh,
    /// Add this local identity to the shared environment registry
    Enroll {
        #[arg(long)]
        expected_revision: String,
    },
    /// Bind an assigned library profile to a local root
    Bind {
        profile: uuid::Uuid,
        #[arg(long, default_value = "default")]
        root: String,
        #[arg(long)]
        native_profile: Option<String>,
        // Accepted for bindings made with earlier versions. Bounded settings
        // now follow the effective mode without a second opt-in.
        #[arg(long, hide = true)]
        allow_publish: bool,
        /// Trust this tracked path for automatic deployment (repeatable)
        #[arg(long)]
        trust_document: Vec<String>,
        /// Allow this tracked path to publish automatically in Auto sync mode (repeatable)
        #[arg(long)]
        allow_document_publish: Vec<String>,
        /// Trust a followed repository's skill for automatic downloads, as URL#path (repeatable)
        #[arg(long)]
        trust_skill: Vec<hk_core::distributed::SkillReference>,
    },
    /// Show persistent local profile bindings
    Bindings,
    /// Remove a binding without modifying native files
    Unbind { profile: uuid::Uuid },
    /// Reconcile all locally bound profiles
    Sync {
        #[arg(long)]
        watch: bool,
        #[arg(long, default_value_t = 30, requires = "watch")]
        poll_seconds: u64,
    },
    /// Show recent Git changes to desired-state metadata
    AssignmentHistory,
    /// Show the desired-state diff for a full commit ID
    AssignmentDiff { revision: String },
    /// Replace an environment's profile and skill-group assignments in Git
    Assign {
        environment: uuid::Uuid,
        #[arg(long)]
        expected_revision: String,
        #[arg(long = "profile")]
        profiles: Vec<uuid::Uuid>,
        #[arg(long = "skill-group")]
        skill_groups: Vec<uuid::Uuid>,
    },
    /// Review or authorize a tracked native instruction, agent, or command file
    Document {
        profile: uuid::Uuid,
        path: String,
        #[arg(long, default_value = "default")]
        root: String,
        #[arg(long)]
        native_profile: Option<String>,
        #[arg(long, value_enum, conflicts_with_all = ["apply_sha256", "publish_sha256", "apply_merge_sha256"])]
        show: Option<DocumentSide>,
        #[arg(long, conflicts_with = "publish_sha256")]
        apply_sha256: Option<String>,
        #[arg(long)]
        publish_sha256: Option<String>,
        /// Deploy the exact clean three-way merge previously shown by --show merge
        #[arg(long, conflicts_with_all = ["apply_sha256", "publish_sha256"])]
        apply_merge_sha256: Option<String>,
    },
    /// Follow a skill repository using HarnessKit's existing repository cache
    FollowSkillRepository { remote: String },
    /// Fetch the latest revision of a followed skill repository
    RefreshSkillRepository { remote: String },
    /// Review persistent skill assignments or approve a specific skill revision
    Skills {
        profile: uuid::Uuid,
        #[arg(long, default_value = "default")]
        root: String,
        #[arg(long)]
        native_profile: Option<String>,
        #[arg(long, requires = "skill_path")]
        repository: Option<String>,
        #[arg(long, requires = "repository")]
        skill_path: Option<String>,
        #[arg(long, requires = "repository")]
        approve_sha256: Option<String>,
        /// Preview one text file inside the selected Git package
        #[arg(long, requires = "repository", conflicts_with = "approve_sha256")]
        show_file: Option<String>,
    },
    /// Export a single allowlisted Codex preference as native TOML
    ExportCodexPreference {
        #[arg(long, default_value = "default")]
        root: String,
    },
    /// Review, apply, or publish the tracked Codex preference for an assigned profile
    CodexPreference {
        profile: uuid::Uuid,
        #[arg(long, default_value = "default")]
        root: String,
        #[arg(long)]
        apply: bool,
        #[arg(long, conflicts_with = "apply")]
        publish: bool,
    },
    /// Fetch and reconcile one assigned Codex preference, optionally as a service
    SyncCodexPreference {
        profile: uuid::Uuid,
        #[arg(long, default_value = "default")]
        root: String,
        #[arg(long, hide = true)]
        allow_publish: bool,
        /// Stay in the foreground and watch for changes
        #[arg(long)]
        watch: bool,
        #[arg(long, default_value_t = 30, requires = "watch")]
        poll_seconds: u64,
    },
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum DocumentSide {
    Local,
    Incoming,
    Merge,
}

fn main() -> Result<()> {
    let cli = Cli::parse();

    if let Commands::Update { check, repo, save } = cli.command {
        return run_update(&hk_data_dir(), check, repo, save);
    }

    if let Commands::Serve {
        port,
        host,
        node_host,
        allow_remote_owner,
        token,
        no_token,
        name,
        peer_token_file,
    } = cli.command
    {
        let effective_token = resolve_serve_token(token, no_token);
        let peer_token = peer_token_file
            .as_deref()
            .map(load_peer_token)
            .transpose()?;

        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(hk_web::serve(hk_web::ServeOptions {
            port,
            host,
            node_host,
            allow_remote_owner,
            node_token: effective_token
                .as_ref()
                .map(|_| load_or_create_token("node-token")),
            token: effective_token,
            peer_token,
            name,
        }))?;
        return Ok(());
    }

    // Rust ignores SIGPIPE, so printing into a pipe whose reader has gone
    // (`hk list | head -1`) panics. The one-shot commands below end quietly
    // instead; `serve` has returned above and keeps ignoring the signal.
    #[cfg(unix)]
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_DFL);
    }

    if let Commands::Environment { action } = cli.command {
        use hk_core::distributed::{EnvironmentIdentity, discover};
        let output = match action {
            EnvironmentCommand::Init { name } => serde_json::to_string_pretty(
                &EnvironmentIdentity::initialize(&hk_data_dir(), &name)?,
            )?,
            EnvironmentCommand::Status => {
                serde_json::to_string_pretty(&EnvironmentIdentity::load(&hk_data_dir())?)?
            }
            EnvironmentCommand::Discover => serde_json::to_string_pretty(&discover()?)?,
            EnvironmentCommand::AddRoot {
                harness,
                name,
                path,
            } => serde_json::to_string_pretty(
                &hk_core::distributed::Library::new(hk_data_dir()).register_root(
                    &hk_core::home_dir(),
                    hk_core::distributed::RegisteredRoot {
                        harness,
                        name,
                        path,
                    },
                )?,
            )?,
            EnvironmentCommand::RemoveRoot { harness, name } => serde_json::json!({
                "removed": hk_core::distributed::Library::new(hk_data_dir()).unregister_root(
                    &hk_core::home_dir(), harness, &name,
                )?
            })
            .to_string(),
        };
        println!("{output}");
        return Ok(());
    }

    if let Commands::Library { action } = cli.command {
        let library = hk_core::distributed::Library::new(hk_data_dir());
        let snapshot = match action {
            LibraryCommand::PeerStatus { url, token_file } => {
                let token = load_peer_token(&token_file)?;
                let status = hk_core::distributed::query_peer(&url, &token)?;
                println!("{}", serde_json::to_string_pretty(&status)?);
                return Ok(());
            }
            LibraryCommand::Template => {
                println!("{}", serde_json::to_string_pretty(&library.template()?)?);
                return Ok(());
            }
            LibraryCommand::Connect { remote, branch } => library.connect(&remote, &branch)?,
            LibraryCommand::Status => library.status()?,
            LibraryCommand::Refresh => library.refresh()?,
            LibraryCommand::Enroll { expected_revision } => {
                library.edit(hk_core::distributed::LibraryEdit {
                    expected_revision,
                    change: hk_core::distributed::LibraryEditKind::EnrollLocal,
                })?
            }
            LibraryCommand::Bind {
                profile,
                root,
                native_profile,
                allow_publish: _,
                trust_document,
                allow_document_publish,
                trust_skill,
            } => {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&library.bind(
                        hk_core::distributed::BindingRequest {
                            profile,
                            root,
                            native_profile,
                            trusted_documents: trust_document.into_iter().collect(),
                            publish_documents: allow_document_publish.into_iter().collect(),
                            trusted_skills: trust_skill.into_iter().collect(),
                            modes: None,
                        }
                    )?)?
                );
                return Ok(());
            }
            LibraryCommand::Bindings => {
                println!("{}", serde_json::to_string_pretty(&library.bindings()?)?);
                return Ok(());
            }
            LibraryCommand::Unbind { profile } => {
                println!(
                    "{}",
                    serde_json::json!({"removed": library.unbind(profile)?})
                );
                return Ok(());
            }
            LibraryCommand::Sync {
                watch,
                poll_seconds,
            } => {
                if watch {
                    library.watch(std::time::Duration::from_secs(poll_seconds), |report| {
                        match report {
                            Ok(report) => match serde_json::to_string(&report) {
                                Ok(json) => println!("{json}"),
                                Err(error) => eprintln!("Library sync: {error}"),
                            },
                            Err(error) => eprintln!("Library sync: {error:#}"),
                        }
                    })?;
                } else {
                    println!("{}", serde_json::to_string_pretty(&library.reconcile()?)?);
                }
                return Ok(());
            }
            LibraryCommand::AssignmentHistory => {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&library.assignment_history()?)?
                );
                return Ok(());
            }
            LibraryCommand::AssignmentDiff { revision } => {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&library.assignment_diff(&revision)?)?
                );
                return Ok(());
            }
            LibraryCommand::Assign {
                environment,
                expected_revision,
                profiles,
                skill_groups,
            } => library.update_assignments(hk_core::distributed::EnvironmentAssignments {
                expected_revision,
                environment,
                profiles: profiles.into_iter().collect(),
                skill_groups: skill_groups.into_iter().collect(),
            })?,
            LibraryCommand::FollowSkillRepository { remote } => {
                println!("{}", library.follow_skill_repository(&remote)?);
                return Ok(());
            }
            LibraryCommand::RefreshSkillRepository { remote } => {
                library.refresh_skill_repository(&remote)?;
                println!("{}", serde_json::json!({"refreshed": remote}));
                return Ok(());
            }
            LibraryCommand::Skills {
                profile,
                root,
                native_profile,
                repository,
                skill_path,
                approve_sha256,
                show_file,
            } => {
                use hk_core::distributed::{SkillAction, SkillReference};
                let skill = repository
                    .zip(skill_path)
                    .map(|(repository, path)| SkillReference { repository, path });
                let action = match (
                    skill.as_ref(),
                    approve_sha256.as_deref(),
                    show_file.as_deref(),
                ) {
                    (Some(skill), Some(hash), _) => SkillAction::Approve(skill, hash),
                    (Some(skill), None, Some(path)) => SkillAction::ShowFile(skill, path),
                    (Some(skill), None, None) => SkillAction::Show(skill),
                    (None, _, _) => SkillAction::Plan,
                };
                println!(
                    "{}",
                    serde_json::to_string_pretty(&library.skill_groups(
                        profile,
                        &root,
                        native_profile.as_deref(),
                        action
                    )?)?
                );
                return Ok(());
            }
            LibraryCommand::Document {
                profile,
                path,
                root,
                native_profile,
                show,
                apply_sha256,
                publish_sha256,
                apply_merge_sha256,
            } => {
                use hk_core::distributed::{DocumentAction, DocumentReview};
                let action = match (
                    show,
                    apply_sha256.as_deref(),
                    publish_sha256.as_deref(),
                    apply_merge_sha256.as_deref(),
                ) {
                    (_, Some(hash), _, _) => DocumentAction::Apply(hash),
                    (_, _, Some(hash), _) => DocumentAction::Publish(hash),
                    (_, _, _, Some(hash)) => DocumentAction::ApplyMerge(hash),
                    (Some(DocumentSide::Local), _, _, _) => {
                        DocumentAction::Review(DocumentReview::Local)
                    }
                    (Some(DocumentSide::Incoming), _, _, _) => {
                        DocumentAction::Review(DocumentReview::Incoming)
                    }
                    (Some(DocumentSide::Merge), _, _, _) => {
                        DocumentAction::Review(DocumentReview::Merge)
                    }
                    _ => DocumentAction::Review(DocumentReview::Summary),
                };
                println!(
                    "{}",
                    serde_json::to_string_pretty(&library.document(
                        profile,
                        &path,
                        &root,
                        native_profile.as_deref(),
                        action,
                    )?)?
                );
                return Ok(());
            }
            LibraryCommand::ExportCodexPreference { root } => {
                print!(
                    "{}",
                    hk_core::distributed::Library::export_codex_preference(&root)?
                );
                return Ok(());
            }
            LibraryCommand::CodexPreference {
                profile,
                root,
                apply,
                publish,
            } => {
                use hk_core::distributed::PreferenceAction;
                let action = match (apply, publish) {
                    (true, _) => PreferenceAction::Apply,
                    (_, true) => PreferenceAction::Publish,
                    _ => PreferenceAction::Review,
                };
                println!(
                    "{}",
                    serde_json::to_string_pretty(
                        &library.codex_preference(profile, &root, action)?
                    )?
                );
                return Ok(());
            }
            LibraryCommand::SyncCodexPreference {
                profile,
                root,
                allow_publish: _,
                watch,
                poll_seconds,
            } => {
                use hk_core::distributed::PreferenceAction;
                let print = |report| -> Result<()> {
                    println!("{}", serde_json::to_string(&report)?);
                    Ok(())
                };
                if watch {
                    library.watch_codex_preference(
                        profile,
                        &root,
                        std::time::Duration::from_secs(poll_seconds),
                        |report| {
                            if let Err(error) = report.and_then(print) {
                                eprintln!("Library sync: {error:#}");
                            }
                        },
                    )?;
                } else {
                    print(library.codex_preference(profile, &root, PreferenceAction::Sync)?)?;
                }
                return Ok(());
            }
        };
        println!("{}", serde_json::to_string_pretty(&snapshot)?);
        return Ok(());
    }

    let data_dir = hk_data_dir();
    std::fs::create_dir_all(&data_dir)?;
    let store = Store::open(&data_dir.join("metadata.db"))?;
    let adapters = adapter::all_adapters();

    // Sync: scan all agents and upsert into store
    if !matches!(cli.command, Commands::Audit { no_scan: true, .. }) {
        let projects = store.list_project_tuples();
        store.sync_scan(&scanner::scan_all(&adapters, &projects))?;
    }
    // Read back from DB so we get backfilled fields (e.g. pack from install_url)
    let extensions = store.list_extensions(None, None)?;

    match cli.command {
        Commands::Status => cmd_status(&store, &adapters, &extensions),
        Commands::List {
            kind,
            agent,
            pack,
            json,
            sub,
        } => {
            if sub.as_deref() == Some("agents") {
                cmd_list_agents(&adapters, json)
            } else {
                cmd_list(
                    &store,
                    &adapters,
                    kind,
                    agent.as_deref(),
                    pack.as_deref(),
                    &extensions,
                    json,
                )
            }
        }
        Commands::Info { name, json, scope } => {
            cmd_info(&extensions, &name, scope.as_deref(), json)
        }
        Commands::Audit {
            name,
            kind,
            severity,
            ..
        } => cmd_audit(&store, &adapters, name.as_deref(), kind, severity),
        Commands::Enable { name, pack, scope } => cmd_toggle(
            &store,
            &extensions,
            name.as_deref(),
            pack.as_deref(),
            scope.as_deref(),
            true,
        ),
        Commands::Disable { name, pack, scope } => cmd_toggle(
            &store,
            &extensions,
            name.as_deref(),
            pack.as_deref(),
            scope.as_deref(),
            false,
        ),
        Commands::Serve { .. }
        | Commands::Update { .. }
        | Commands::Environment { .. }
        | Commands::Library { .. } => {
            unreachable!("handled above")
        }
    }
}

fn hk_data_dir() -> PathBuf {
    hk_core::home_dir().join(".harnesskit")
}

/// Resolve the web access token for `hk serve`.
///
/// Secure-by-default: with neither `--token` nor `--no-token`, a persistent
/// token is loaded (or generated) from `~/.harnesskit/web-token` and enforced
/// even for `127.0.0.1` binds. On a shared host (HPC login node) the loopback
/// interface is not isolated per-user, so binding `127.0.0.1` alone does not
/// keep other local users out — only the token does.
fn resolve_serve_token(explicit: Option<String>, no_token: bool) -> Option<String> {
    if no_token {
        return None;
    }
    if let Some(token) = explicit {
        return Some(token);
    }
    Some(load_or_create_token("web-token"))
}

/// Generate a 128-bit random token rendered as 32 hex chars.
fn generate_token() -> String {
    use rand::Rng;
    let token_value: u128 = rand::rng().random();
    format!("{token_value:032x}")
}

/// Load the persisted token from `~/.harnesskit/web-token`, or create one.
///
/// The file is created/rewritten with mode `0600` (owner-only). An existing
/// file is reused only if it is non-empty and owner-only — if its permissions
/// are looser than `0600` (e.g. left world-readable by an older version or a
/// hostile pre-creation), the token is treated as compromised and regenerated.
/// Falls back to an in-memory token if the file cannot be persisted.
fn load_or_create_token(name: &str) -> String {
    let path = hk_data_dir().join(name);

    if let Some(token) = read_token_if_secure(&path) {
        return token;
    }

    let token = generate_token();
    if let Err(err) = write_token_0600(&path, &token) {
        eprintln!(
            "warning: could not persist web token to {}: {err}. Using a one-time token for this run.",
            path.display()
        );
    }
    token
}

/// Return the stored token only if the file exists, is non-empty, and (on Unix)
/// is owner-only (`0600`). Returns `None` otherwise so the caller regenerates.
fn read_token_if_secure(path: &std::path::Path) -> Option<String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // Reject anything readable/writable by group or others.
        let metadata = std::fs::metadata(path).ok()?;
        if metadata.permissions().mode() & 0o077 != 0 {
            return None;
        }
    }
    let token = std::fs::read_to_string(path).ok()?;
    let token = token.trim().to_string();
    if token.is_empty() { None } else { Some(token) }
}

fn load_peer_token(path: &Path) -> Result<String> {
    let metadata = std::fs::symlink_metadata(path)?;
    anyhow::ensure!(
        metadata.file_type().is_file() && metadata.len() <= 512,
        "Peer token must be a regular owner-only file"
    );
    let token = read_token_if_secure(path)
        .ok_or_else(|| anyhow::anyhow!("Could not read the owner-only peer token file"))?;
    anyhow::ensure!(
        token.len() >= 32 && token.bytes().all(|byte| byte.is_ascii_graphic()),
        "Peer token must contain at least 32 non-space ASCII characters"
    );
    Ok(token)
}

/// Write the token with owner-only permissions, creating the data dir first.
fn write_token_0600(path: &std::path::Path, token: &str) -> std::io::Result<()> {
    use std::io::Write;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }

    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;

    // `OpenOptions::mode` is ignored when the file already exists, so set the
    // permissions explicitly to harden a pre-existing, looser-permissioned file.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    }

    file.write_all(token.as_bytes())?;
    Ok(())
}

/// Agents the user has switched on in HarnessKit (default: on). The same
/// projection the desktop applies before any list or count renders.
fn enabled_agent_set(
    store: &Store,
    adapters: &[Box<dyn adapter::AgentAdapter>],
) -> HashSet<String> {
    adapters
        .iter()
        .filter(|a| {
            store
                .get_agent_setting(a.name())
                .map(|(_, enabled)| enabled)
                .unwrap_or(true)
        })
        .map(|a| a.name().to_string())
        .collect()
}

#[derive(Serialize)]
struct ListJsonOutput<'a> {
    schema_version: u8,
    command: &'static str,
    semantics: &'static str,
    filters: ListJsonFilters<'a>,
    count: usize,
    rows: Vec<ListJsonRow<'a>>,
}

#[derive(Serialize)]
struct ListJsonFilters<'a> {
    kind: Option<&'static str>,
    agent: Option<&'a str>,
    pack: Option<&'a str>,
}

#[derive(Serialize)]
struct ListJsonRow<'a> {
    name: &'a str,
    kind: &'static str,
    scope: &'a ConfigScope,
    agents: &'a [&'a str],
    pack: Option<&'a str>,
    trust_score: Option<u8>,
    enabled: bool,
    status: &'static str,
}

#[derive(Serialize)]
struct InfoJsonOutput<'a> {
    schema_version: u8,
    command: &'static str,
    match_semantics: &'static str,
    extension: InfoJsonExtension<'a>,
}

#[derive(Serialize)]
struct InfoJsonExtension<'a> {
    id: &'a str,
    name: &'a str,
    kind: &'static str,
    agents: &'a [String],
    scope: &'a ConfigScope,
    enabled: bool,
    pack: Option<&'a str>,
    source: InfoJsonSource<'a>,
    source_path: Option<&'a str>,
    install_meta: Option<InfoJsonInstallMeta<'a>>,
    trust_score: Option<u8>,
    update_eligible: bool,
    update_reason: &'static str,
}

#[derive(Serialize)]
struct InfoJsonSource<'a> {
    origin: &'static str,
    url: Option<&'a str>,
    version: Option<&'a str>,
    commit_hash: Option<&'a str>,
    from_manifest: bool,
}

#[derive(Serialize)]
struct InfoJsonInstallMeta<'a> {
    install_type: &'a str,
    url: Option<&'a str>,
    url_resolved: Option<&'a str>,
    branch: Option<&'a str>,
    subpath: Option<&'a str>,
    revision: Option<&'a str>,
}

fn cmd_status(
    store: &Store,
    adapters: &[Box<dyn adapter::AgentAdapter>],
    extensions: &[Extension],
) -> Result<()> {
    // Count groups the same way the desktop does: grouped rows, minus the
    // ones that only exist on agents the user switched off.
    let agent_order: Vec<&str> = adapters.iter().map(|a| a.name()).collect();
    let enabled_agents = enabled_agent_set(store, adapters);
    let mut skills = 0u32;
    let mut mcps = 0u32;
    let mut plugins = 0u32;
    let mut hooks = 0u32;
    let mut clis = 0u32;

    let mut total = 0usize;
    for group in build_groups(extensions, &agent_order) {
        if !group.has_enabled_agent(&enabled_agents) {
            continue;
        }
        total += 1;
        match group.first().kind {
            ExtensionKind::Skill => skills += 1,
            ExtensionKind::Mcp => mcps += 1,
            ExtensionKind::Plugin => plugins += 1,
            ExtensionKind::Hook => hooks += 1,
            ExtensionKind::Cli => clis += 1,
        }
    }

    // Lead with the agents the user has switched on — the desktop Overview
    // number, and the projection the extension counts below already use.
    // The second line names what's installed here but switched off; agents
    // neither detected nor enabled have nothing to report.
    let enabled_names: Vec<&str> = adapters
        .iter()
        .map(|a| a.name())
        .filter(|n| enabled_agents.contains(*n))
        .collect();
    let disabled_names: Vec<&str> = adapters
        .iter()
        .filter(|a| a.detect())
        .map(|a| a.name())
        .filter(|n| !enabled_agents.contains(*n))
        .collect();

    println!();
    println!(
        "  {}        {} enabled ({})",
        "Agents".dimmed(),
        enabled_names.len(),
        enabled_names.join(" · ")
    );
    if !disabled_names.is_empty() {
        println!(
            "                {} disabled ({})",
            disabled_names.len(),
            disabled_names.join(" · ")
        );
    }
    println!(
        "  {}    {} total ({} skills · {} mcp · {} plugins · {} hooks · {} clis)",
        "Extensions".dimmed(),
        total,
        skills,
        mcps,
        plugins,
        hooks,
        clis
    );
    println!();
    Ok(())
}

fn cmd_list(
    store: &Store,
    adapters: &[Box<dyn adapter::AgentAdapter>],
    kind: Option<ExtensionKind>,
    agent: Option<&str>,
    pack: Option<&str>,
    extensions: &[Extension],
    json: bool,
) -> Result<()> {
    let agent_order: Vec<&str> = adapters.iter().map(|a| a.name()).collect();
    let enabled_agents = enabled_agent_set(store, adapters);
    let groups = build_groups(extensions, &agent_order);
    let mut rows = select_grouped_list_rows(&groups, kind, agent, pack, &enabled_agents);
    // Desktop default sort: name ascending, case-insensitive.
    rows.sort_by_key(|row| row.group.first().name.to_lowercase());

    if json {
        let output = build_list_json_output(kind, agent, pack, &rows);
        println!("{}", serde_json::to_string_pretty(&output)?);
        return Ok(());
    }

    print_list_table(&rows);
    Ok(())
}

/// A group plus its visible-agents projection, computed once for both the
/// `--agent` filter and the Agent column so they can never disagree.
struct ListRow<'a> {
    group: &'a ExtensionGroup<'a>,
    agents: Vec<&'a str>,
}

/// Filter groups the way the desktop's `getCachedFiltered` does: drop
/// groups living only on switched-off agents, then apply kind / agent /
/// pack. The `--agent` filter matches the group's agents UNION, so a row
/// shared across agents is found under each of them — deduping before
/// filtering would silently lose those rows.
fn select_grouped_list_rows<'a>(
    groups: &'a [ExtensionGroup<'a>],
    kind: Option<ExtensionKind>,
    agent: Option<&str>,
    pack: Option<&str>,
    enabled_agents: &HashSet<String>,
) -> Vec<ListRow<'a>> {
    groups
        .iter()
        .filter(|g| g.has_enabled_agent(enabled_agents))
        .filter(|g| kind.is_none() || Some(g.first().kind) == kind)
        .map(|g| ListRow {
            group: g,
            agents: g.visible_agents(enabled_agents),
        })
        .filter(|row| agent.is_none() || row.agents.contains(&agent.unwrap()))
        .filter(|row| pack.is_none() || row.group.pack == pack)
        .collect()
}

fn build_list_json_output<'a>(
    kind: Option<ExtensionKind>,
    agent: Option<&'a str>,
    pack: Option<&'a str>,
    rows: &'a [ListRow<'a>],
) -> ListJsonOutput<'a> {
    let rows: Vec<ListJsonRow<'a>> = rows
        .iter()
        .map(|row| ListJsonRow {
            name: &row.group.first().name,
            kind: row.group.first().kind.as_str(),
            scope: &row.group.first().scope,
            agents: &row.agents,
            pack: row.group.pack,
            trust_score: row.group.trust_score,
            enabled: row.group.enabled,
            status: if row.group.enabled {
                "enabled"
            } else {
                "disabled"
            },
        })
        .collect();

    ListJsonOutput {
        schema_version: 1,
        command: "list",
        semantics: "grouped",
        filters: ListJsonFilters {
            kind: kind.map(|kind| kind.as_str()),
            agent,
            pack,
        },
        count: rows.len(),
        rows,
    }
}

/// The Scope column: `global`, or the project's name.
fn scope_label(scope: &ConfigScope) -> &str {
    match scope {
        ConfigScope::Global => "global",
        ConfigScope::Project { name, .. } => name,
    }
}

fn print_list_table(rows: &[ListRow<'_>]) {
    let mut table = Table::new();
    table.load_preset(UTF8_FULL_CONDENSED);
    table.set_content_arrangement(ContentArrangement::Dynamic);
    table.set_header(vec![
        "Name", "Kind", "Scope", "Agent", "Source", "Score", "Status",
    ]);

    for row in rows {
        let group = row.group;
        let score_str = group
            .trust_score
            .map(format_score)
            .unwrap_or_else(|| "—".dimmed().to_string());
        let status = if group.enabled {
            "enabled".green().to_string()
        } else {
            "disabled".red().to_string()
        };
        table.add_row(vec![
            &group.display_name(),
            group.first().kind.as_str(),
            scope_label(&group.first().scope),
            &row.agents.join(", "),
            group.pack.unwrap_or("—"),
            &score_str,
            &status,
        ]);
    }
    println!(
        "\n  {} {}",
        rows.len().to_string().bold(),
        "results".dimmed()
    );
    println!("{table}");
}

#[derive(Serialize)]
struct ListAgentsJsonOutput<'a> {
    schema_version: u8,
    command: &'static str,
    count: usize,
    rows: Vec<ListAgentsJsonRow<'a>>,
}

#[derive(Serialize)]
struct ListAgentsJsonRow<'a> {
    name: &'a str,
    detected: bool,
}

fn build_list_agents_json_output(
    adapters: &[Box<dyn adapter::AgentAdapter>],
) -> ListAgentsJsonOutput<'_> {
    let rows: Vec<_> = adapters
        .iter()
        .map(|adapter| ListAgentsJsonRow {
            name: adapter.name(),
            detected: adapter.detect(),
        })
        .collect();
    ListAgentsJsonOutput {
        schema_version: 1,
        command: "list agents",
        count: rows.len(),
        rows,
    }
}

fn cmd_list_agents(adapters: &[Box<dyn adapter::AgentAdapter>], json: bool) -> Result<()> {
    if json {
        let output = build_list_agents_json_output(adapters);
        println!("{}", serde_json::to_string_pretty(&output)?);
        return Ok(());
    }

    let mut table = Table::new();
    table.load_preset(UTF8_FULL_CONDENSED);
    table.set_header(vec!["Agent", "Detected"]);
    for adapter in adapters {
        let status = if adapter.detect() {
            "yes".green().to_string()
        } else {
            "no".red().to_string()
        };
        table.add_row(vec![adapter.name(), &status]);
    }
    println!("{table}");
    Ok(())
}

fn cmd_info(extensions: &[Extension], name: &str, scope: Option<&str>, json: bool) -> Result<()> {
    let ext = select_by_name(extensions, name, scope)?;

    if json {
        let output = build_info_json_output(ext);
        println!("{}", serde_json::to_string_pretty(&output)?);
        return Ok(());
    }

    println!();
    println!("  {} {}", "Name:".dimmed(), ext.name.bold());
    println!("  {} {}", "Kind:".dimmed(), ext.kind.as_str());
    println!("  {} {}", "Agents:".dimmed(), ext.agents.join(", "));
    println!("  {} {}", "Scope:".dimmed(), scope_label(&ext.scope));
    println!("  {} {}", "Enabled:".dimmed(), ext.enabled);
    println!("  {} {}", "Source:".dimmed(), ext.source.origin.as_str());
    if let Some(url) = &ext.source.url {
        println!("  {} {}", "URL:".dimmed(), url);
    }
    println!(
        "  {} {}",
        "Installed:".dimmed(),
        ext.installed_at.format("%Y-%m-%d %H:%M")
    );
    if let Some(score) = ext.trust_score {
        println!("  {} {}", "Trust Score:".dimmed(), format_score(score));
    }
    println!();
    Ok(())
}

/// Whether `scope` is the one `--scope` names: `global`, or a project by
/// its name or path. A path may be relative or reach the project through a
/// symlink.
fn scope_matches(scope: &ConfigScope, wanted: &str) -> bool {
    match scope {
        ConfigScope::Global => wanted.eq_ignore_ascii_case("global"),
        ConfigScope::Project { name, path } => {
            name == wanted || hk_core::paths_equal(Path::new(path), Path::new(wanted))
        }
    }
}

/// The extension a name refers to: the first copy with that name in one
/// scope. The name, narrowed by `--scope` when given, must point at a single
/// scope, since nothing else says which copy the caller means.
fn select_by_name<'a>(
    extensions: &'a [Extension],
    name: &str,
    scope: Option<&str>,
) -> Result<&'a Extension> {
    let named: Vec<&Extension> = extensions.iter().filter(|e| e.name == name).collect();
    if named.is_empty() {
        return Err(anyhow::anyhow!("Extension not found: {name}"));
    }
    let candidates: Vec<&Extension> = named
        .into_iter()
        .filter(|e| scope.is_none_or(|wanted| scope_matches(&e.scope, wanted)))
        .collect();
    let Some(first) = candidates.first() else {
        let wanted = scope.unwrap_or_default();
        return Err(anyhow::anyhow!(
            "Extension not found in scope '{wanted}': {name}"
        ));
    };
    let mut scopes: Vec<&ConfigScope> = Vec::new();
    for ext in &candidates {
        if !scopes
            .iter()
            .any(|s| s.scope_key() == ext.scope.scope_key())
        {
            scopes.push(&ext.scope);
        }
    }
    if scopes.len() > 1 {
        let listed: Vec<String> = scopes
            .iter()
            .map(|scope| match scope {
                ConfigScope::Global => "global".to_string(),
                ConfigScope::Project { name, path } => format!("{name} ({path})"),
            })
            .collect();
        let hint = match scope {
            Some(_) => "Pass a project's path to --scope.",
            None => "Pick one with --scope.",
        };
        return Err(anyhow::anyhow!(
            "'{name}' exists in several scopes: {}. {hint}",
            listed.join(", ")
        ));
    }
    Ok(first)
}

fn build_info_json_output(ext: &Extension) -> InfoJsonOutput<'_> {
    let install_meta = ext.install_meta.as_ref().map(|meta| InfoJsonInstallMeta {
        install_type: &meta.install_type,
        url: meta.url.as_deref(),
        url_resolved: meta.url_resolved.as_deref(),
        branch: meta.branch.as_deref(),
        subpath: meta.subpath.as_deref(),
        revision: meta.revision.as_deref(),
    });

    InfoJsonOutput {
        schema_version: 1,
        command: "info",
        match_semantics: "first_name_match",
        extension: InfoJsonExtension {
            id: &ext.id,
            name: &ext.name,
            kind: ext.kind.as_str(),
            agents: &ext.agents,
            scope: &ext.scope,
            enabled: ext.enabled,
            pack: ext.pack.as_deref(),
            source: InfoJsonSource {
                origin: ext.source.origin.as_str(),
                url: ext.source.url.as_deref(),
                version: ext.source.version.as_deref(),
                commit_hash: ext.source.commit_hash.as_deref(),
                from_manifest: ext.source.from_manifest,
            },
            source_path: ext.source_path.as_deref(),
            install_meta,
            trust_score: ext.trust_score,
            update_eligible: service::is_update_eligible(ext),
            update_reason: update_reason(ext),
        },
    }
}

fn update_reason(ext: &Extension) -> &'static str {
    if ext.kind != ExtensionKind::Skill {
        return "not_skill";
    }

    match &ext.scope {
        ConfigScope::Global => "global_skill",
        ConfigScope::Project { .. } if ext.install_meta.is_some() => {
            "project_skill_with_install_meta"
        }
        ConfigScope::Project { .. } => "project_skill_without_install_meta",
    }
}

fn cmd_audit(
    store: &Store,
    adapters: &[Box<dyn adapter::AgentAdapter>],
    name: Option<&str>,
    kind: Option<ExtensionKind>,
    min_severity: Option<Severity>,
) -> Result<()> {
    let results = service::run_full_audit(store, adapters)?;
    let extensions = store.list_extensions(None, None)?;

    // Merge audit results into the same rows the desktop shows: results of
    // one group fold together, and groups living only on switched-off
    // agents drop out.
    let agent_order: Vec<&str> = adapters.iter().map(|a| a.name()).collect();
    let enabled_agents = enabled_agent_set(store, adapters);
    let groups = build_groups(&extensions, &agent_order);
    let group_idx_by_id: std::collections::HashMap<&str, usize> = groups
        .iter()
        .enumerate()
        .flat_map(|(i, g)| g.instances.iter().map(move |e| (e.id.as_str(), i)))
        .collect();

    struct GroupedAudit {
        name: String,
        project: Option<String>,
        trust_score: u8,
        findings: Vec<AuditFinding>,
    }
    let mut merged: std::collections::HashMap<usize, GroupedAudit> =
        std::collections::HashMap::new();

    for result in &results {
        let idx = match group_idx_by_id.get(result.extension_id.as_str()) {
            Some(i) => *i,
            None => continue,
        };
        if !groups[idx].has_enabled_agent(&enabled_agents)
            || kind.is_some_and(|kind| groups[idx].first().kind != kind)
        {
            continue;
        }
        let group = merged.entry(idx).or_insert_with(|| GroupedAudit {
            name: groups[idx].first().name.clone(),
            project: match &groups[idx].first().scope {
                ConfigScope::Global => None,
                ConfigScope::Project { name, .. } => Some(name.clone()),
            },
            trust_score: result.trust_score,
            findings: Vec::new(),
        });
        // Use the minimum trust score across agents
        group.trust_score = group.trust_score.min(result.trust_score);
        // Merge findings, dedup by message+location
        let mut seen: std::collections::HashSet<String> = group
            .findings
            .iter()
            .map(|f| format!("{}\0{}", f.message, f.location))
            .collect();
        for finding in &result.findings {
            let key = format!("{}\0{}", finding.message, finding.location);
            if seen.insert(key) {
                group.findings.push(finding.clone());
            }
        }
    }

    // Sort by trust score ascending (worst first)
    let mut sorted: Vec<_> = merged.into_values().collect();
    sorted.sort_by(|a, b| a.trust_score.cmp(&b.trust_score));

    // Filter by name if specified
    if let Some(n) = name {
        sorted.retain(|g| g.name == n);
    }
    if let Some(min) = min_severity {
        for group in &mut sorted {
            group.findings.retain(|f| f.severity >= min);
        }
        sorted.retain(|g| !g.findings.is_empty());
    }

    // Summary
    let total = sorted.len();
    let safe = sorted.iter().filter(|g| g.trust_score >= 80).count();
    let low_risk = sorted
        .iter()
        .filter(|g| g.trust_score >= 60 && g.trust_score < 80)
        .count();
    let needs_review = sorted.iter().filter(|g| g.trust_score < 60).count();
    println!();
    println!(
        "  {} {} ({} {} · {} {} · {} {})",
        total.to_string().bold(),
        "extensions scanned".dimmed(),
        safe.to_string().green(),
        "safe".green(),
        low_risk.to_string().yellow(),
        "low risk".yellow(),
        needs_review.to_string().red(),
        "needs review".red(),
    );

    for group in &sorted {
        println!();
        let project = group
            .project
            .as_ref()
            .map(|p| format!(" ({p})"))
            .unwrap_or_default();
        println!(
            "  {}{} Trust Score: {}",
            group.name.bold(),
            project.dimmed(),
            format_score(group.trust_score)
        );
        if group.findings.is_empty() {
            println!("  {}", "No issues found".green());
        }
        for finding in &group.findings {
            let sev_str = match finding.severity {
                Severity::Critical => "CRITICAL".red().bold().to_string(),
                Severity::High => "HIGH".yellow().bold().to_string(),
                Severity::Medium => "MEDIUM".yellow().to_string(),
                Severity::Low => "LOW".dimmed().to_string(),
            };
            println!("  {} {}", sev_str, finding.message);
            if !finding.location.is_empty() {
                println!("       {} {}", "└─".dimmed(), finding.location.dimmed());
            }
        }
    }
    println!();
    Ok(())
}

fn cmd_toggle(
    store: &Store,
    extensions: &[Extension],
    name: Option<&str>,
    pack: Option<&str>,
    scope: Option<&str>,
    enabled: bool,
) -> Result<()> {
    if let Some(pack_name) = pack {
        let targets: Vec<&Extension> = extensions
            .iter()
            .filter(|e| e.pack.as_deref() == Some(pack_name))
            .filter(|e| scope.is_none_or(|wanted| scope_matches(&e.scope, wanted)))
            .collect();
        if targets.is_empty() {
            let place = scope
                .map(|s| format!(" in scope '{s}'"))
                .unwrap_or_default();
            return Err(anyhow::anyhow!(
                "No extensions found with source{place}: {pack_name}"
            ));
        }
        for ext in &targets {
            manager::toggle_extension(store, &ext.id, enabled)?;
        }
        let action = if enabled { "Enabled" } else { "Disabled" };
        println!(
            "{} {} extensions from source '{}'",
            action.green(),
            targets.len(),
            pack_name
        );
        return Ok(());
    }

    let name = name.ok_or_else(|| anyhow::anyhow!("Either --pack or a name is required"))?;
    let ext = select_by_name(extensions, name, scope)?;
    manager::toggle_extension(store, &ext.id, enabled)?;
    let action = if enabled { "Enabled" } else { "Disabled" };
    println!("{} {}", action.green(), name);
    Ok(())
}

fn format_score(score: u8) -> String {
    let tier = TrustTier::from_score(score);
    match tier {
        TrustTier::Safe => format!("{score}").green().to_string(),
        TrustTier::LowRisk => format!("{score}").yellow().to_string(),
        TrustTier::NeedsReview => format!("{score}").truecolor(255, 165, 0).to_string(),
    }
}

#[cfg(test)]
mod cli_json_tests {
    use super::*;
    use clap::Parser;
    use serde_json::{Value, json};

    fn extension(id: &str, name: &str) -> Extension {
        serde_json::from_value(json!({
            "id": id,
            "kind": "skill",
            "name": name,
            "description": "test extension",
            "source": {
                "origin": "git",
                "url": "https://github.com/acme/tools.git",
                "version": "1.2.3",
                "commit_hash": "abc123",
                "from_manifest": true
            },
            "agents": ["codex"],
            "tags": [],
            "pack": "acme/tools",
            "permissions": [],
            "enabled": true,
            "trust_score": 91,
            "installed_at": "2026-01-02T03:04:05Z",
            "updated_at": "2026-01-03T03:04:05Z",
            "source_path": "/tmp/acme-tools",
            "cli_parent_id": null,
            "cli_meta": null,
            "install_meta": null,
            "scope": { "type": "global" }
        }))
        .unwrap()
    }

    fn install_meta() -> InstallMeta {
        serde_json::from_value(json!({
            "install_type": "git",
            "url": "https://github.com/acme/tools.git",
            "url_resolved": "https://github.com/acme/tools.git",
            "branch": "main",
            "subpath": "skills/demo",
            "revision": "abc123",
            "remote_revision": "def456",
            "checked_at": "2026-02-03T04:05:06Z",
            "check_error": "network timeout"
        }))
        .unwrap()
    }

    fn as_value<T: Serialize>(value: &T) -> Value {
        serde_json::to_value(value).unwrap()
    }

    #[test]
    fn parse_list_json_flag() {
        let cli = Cli::try_parse_from(["hk", "list", "--json"]).unwrap();

        match cli.command {
            Commands::List { json, .. } => assert!(json),
            _ => panic!("expected list command"),
        }
    }

    #[test]
    fn parse_list_agents_json_flag() {
        let cli = Cli::try_parse_from(["hk", "list", "agents", "--json"]).unwrap();

        match cli.command {
            Commands::List { sub, json, .. } => {
                assert_eq!(sub.as_deref(), Some("agents"));
                assert!(json);
            }
            _ => panic!("expected list command"),
        }
    }

    #[test]
    fn parse_info_json_flag() {
        let cli = Cli::try_parse_from(["hk", "info", "demo", "--json"]).unwrap();

        match cli.command {
            Commands::Info { json, .. } => assert!(json),
            _ => panic!("expected info command"),
        }
    }

    const AGENT_ORDER: &[&str] = &["claude", "codex"];

    fn all_enabled() -> HashSet<String> {
        AGENT_ORDER.iter().map(|a| a.to_string()).collect()
    }

    #[test]
    fn list_json_uses_grouped_table_semantics() {
        let first = extension("first", "demo");
        let mut duplicate = extension("duplicate", "demo");
        duplicate.agents = vec!["claude".into()];
        let second = extension("second", "other");
        let extensions = vec![first, duplicate, second];

        let groups = build_groups(&extensions, AGENT_ORDER);
        let rows = select_grouped_list_rows(&groups, None, None, None, &all_enabled());
        let output = build_list_json_output(None, None, None, &rows);
        let value = as_value(&output);

        assert_eq!(value["schema_version"], 1);
        assert_eq!(value["command"], "list");
        assert_eq!(value["semantics"], "grouped");
        assert_eq!(value["count"], 2);
        assert_eq!(value["rows"][0]["name"], "demo");
        // The union of both instances' agents, in canonical display order —
        // never just the first-seen instance's agents.
        assert_eq!(value["rows"][0]["agents"], json!(["claude", "codex"]));
        assert_eq!(value["rows"][0]["scope"], json!({ "type": "global" }));
        assert_eq!(value["rows"][1]["name"], "other");
    }

    #[test]
    fn list_agent_filter_matches_the_grouped_union() {
        // "demo" lives on claude (seen first) and codex. Filtering by codex
        // must still find it: the filter runs on the grouped union, not on
        // whichever instance happened to claim the group first.
        let mut first = extension("first", "demo");
        first.agents = vec!["claude".into()];
        let mut second = extension("second", "demo");
        second.agents = vec!["codex".into()];
        let extensions = vec![first, second];

        let groups = build_groups(&extensions, AGENT_ORDER);
        let rows = select_grouped_list_rows(&groups, None, Some("codex"), None, &all_enabled());

        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].agents, vec!["claude", "codex"]);
    }

    #[test]
    fn list_drops_groups_living_only_on_disabled_agents() {
        let mut on_disabled_agent = extension("first", "demo");
        on_disabled_agent.agents = vec!["claude".into()];
        let second = extension("second", "other");
        let extensions = vec![on_disabled_agent, second];

        let groups = build_groups(&extensions, AGENT_ORDER);
        let codex_only: HashSet<String> = ["codex".to_string()].into();
        let rows = select_grouped_list_rows(&groups, None, None, None, &codex_only);

        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].group.first().name, "other");
    }

    #[test]
    fn list_json_omits_instance_level_fields() {
        let extensions = vec![extension("first", "demo")];
        let groups = build_groups(&extensions, AGENT_ORDER);
        let rows = select_grouped_list_rows(&groups, None, None, None, &all_enabled());
        let output = build_list_json_output(None, None, None, &rows);
        let value = as_value(&output);
        let row = value["rows"][0].as_object().unwrap();

        for forbidden in [
            "id",
            "source_path",
            "source",
            "install_meta",
            "update_eligible",
            "update_reason",
            "remote_revision",
            "checked_at",
            "check_error",
            "instances",
        ] {
            assert!(!row.contains_key(forbidden), "row leaked {forbidden}");
        }
    }

    #[test]
    fn audit_rejects_a_kind_or_severity_it_does_not_know() {
        let parsed = Cli::try_parse_from(["hk", "audit", "--kind", "mcp", "--severity", "HIGH"]);
        assert!(matches!(
            parsed.map(|cli| cli.command),
            Ok(Commands::Audit {
                kind: Some(ExtensionKind::Mcp),
                severity: Some(Severity::High),
                ..
            })
        ));
        assert!(Cli::try_parse_from(["hk", "audit", "--kind", "bogus"]).is_err());
        assert!(Cli::try_parse_from(["hk", "audit", "--severity", "bogus"]).is_err());
    }

    #[test]
    fn list_agents_json_names_each_agent_and_whether_it_is_detected() {
        let adapters = adapter::all_adapters();
        let output = serde_json::to_value(build_list_agents_json_output(&adapters)).unwrap();

        assert_eq!(output["command"], "list agents");
        assert_eq!(output["count"], adapters.len());
        assert_eq!(output["rows"][0]["name"], adapters[0].name());
        assert!(output["rows"][0]["detected"].is_boolean());
    }

    #[test]
    fn info_json_uses_first_name_match() {
        let first = extension("first", "demo");
        let second = extension("second", "demo");
        let extensions = vec![first, second];
        let selected = select_by_name(&extensions, "demo", None).unwrap();
        let output = build_info_json_output(selected);
        let value = as_value(&output);

        assert_eq!(value["match_semantics"], "first_name_match");
        assert_eq!(value["extension"]["id"], "first");
    }

    fn in_project(mut ext: Extension, name: &str) -> Extension {
        ext.scope = ConfigScope::Project {
            name: name.into(),
            path: format!("/work/{name}"),
        };
        ext
    }

    #[test]
    fn a_name_in_several_scopes_needs_scope_to_pick_one() {
        let extensions = vec![
            extension("global-copy", "demo"),
            in_project(extension("project-copy", "demo"), "web"),
        ];

        let error = select_by_name(&extensions, "demo", None).unwrap_err();

        assert_eq!(
            error.to_string(),
            "'demo' exists in several scopes: global, web (/work/web). Pick one with --scope."
        );
    }

    #[test]
    fn scope_picks_the_copy_by_global_project_name_or_path() {
        let extensions = vec![
            extension("global-copy", "demo"),
            in_project(extension("project-copy", "demo"), "web"),
        ];
        let pick = |scope| select_by_name(&extensions, "demo", Some(scope)).map(|e| e.id.as_str());

        assert_eq!(pick("global").unwrap(), "global-copy");
        assert_eq!(pick("web").unwrap(), "project-copy");
        assert_eq!(pick("/work/web").unwrap(), "project-copy");
        assert!(pick("api").is_err());
    }

    #[test]
    fn a_scope_name_shared_by_two_projects_asks_for_a_path() {
        let mut elsewhere = in_project(extension("other-copy", "demo"), "web");
        elsewhere.scope = ConfigScope::Project {
            name: "web".into(),
            path: "/elsewhere/web".into(),
        };
        let extensions = vec![
            in_project(extension("project-copy", "demo"), "web"),
            elsewhere,
        ];

        let error = select_by_name(&extensions, "demo", Some("web")).unwrap_err();

        assert_eq!(
            error.to_string(),
            "'demo' exists in several scopes: web (/work/web), web (/elsewhere/web). \
             Pass a project's path to --scope."
        );
        let by_path = select_by_name(&extensions, "demo", Some("/elsewhere/web")).unwrap();
        assert_eq!(by_path.id, "other-copy");
    }

    #[test]
    fn scope_accepts_a_project_path_written_another_way() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("web");
        std::fs::create_dir(&project).unwrap();
        let scope = ConfigScope::Project {
            name: "web".into(),
            path: project.to_string_lossy().into_owned(),
        };
        let trailing_slash = format!("{}/", project.display());
        let through_parent = project.join("..").join("web");

        assert!(scope_matches(&scope, &trailing_slash));
        assert!(scope_matches(&scope, &through_parent.to_string_lossy()));
        assert!(!scope_matches(&scope, &dir.path().to_string_lossy()));
    }

    #[test]
    fn info_json_includes_provenance_without_update_status() {
        let mut ext = extension("first", "demo");
        ext.install_meta = Some(install_meta());
        let output = build_info_json_output(&ext);
        let value = as_value(&output);
        let extension = value["extension"].as_object().unwrap();
        let source = value["extension"]["source"].as_object().unwrap();
        let install_meta = value["extension"]["install_meta"].as_object().unwrap();

        assert_eq!(value["schema_version"], 1);
        assert_eq!(value["command"], "info");
        assert_eq!(source["origin"], "git");
        assert_eq!(source["url"], "https://github.com/acme/tools.git");
        assert_eq!(source["version"], "1.2.3");
        assert_eq!(source["commit_hash"], "abc123");
        assert_eq!(source["from_manifest"], true);
        assert_eq!(install_meta["install_type"], "git");
        assert_eq!(install_meta["url"], "https://github.com/acme/tools.git");
        assert_eq!(
            install_meta["url_resolved"],
            "https://github.com/acme/tools.git"
        );
        assert_eq!(install_meta["branch"], "main");
        assert_eq!(install_meta["subpath"], "skills/demo");
        assert_eq!(install_meta["revision"], "abc123");
        assert_eq!(extension["update_eligible"], true);
        assert_eq!(extension["update_reason"], "global_skill");

        for forbidden in [
            "remote_revision",
            "checked_at",
            "check_error",
            "status",
            "installed_at",
            "updated_at",
        ] {
            assert!(
                !extension.contains_key(forbidden),
                "extension leaked {forbidden}"
            );
            assert!(
                !install_meta.contains_key(forbidden),
                "install_meta leaked {forbidden}"
            );
        }
    }

    #[test]
    fn info_json_marks_non_skill_as_not_update_eligible() {
        let mut ext = extension("first", "demo");
        ext.kind = ExtensionKind::Mcp;

        let output = build_info_json_output(&ext);
        let value = as_value(&output);

        assert_eq!(value["extension"]["update_eligible"], false);
        assert_eq!(value["extension"]["update_reason"], "not_skill");
    }

    #[test]
    fn update_reason_global_skill() {
        let ext = extension("first", "demo");

        assert_eq!(update_reason(&ext), "global_skill");
    }

    #[test]
    fn update_reason_project_skill_with_install_meta() {
        let mut ext = extension("first", "demo");
        ext.scope = ConfigScope::Project {
            name: "Repo".into(),
            path: "/tmp/repo".into(),
        };
        ext.install_meta = Some(install_meta());

        assert_eq!(update_reason(&ext), "project_skill_with_install_meta");
    }

    #[test]
    fn update_reason_project_skill_without_install_meta() {
        let mut ext = extension("first", "demo");
        ext.scope = ConfigScope::Project {
            name: "Repo".into(),
            path: "/tmp/repo".into(),
        };

        assert_eq!(update_reason(&ext), "project_skill_without_install_meta");
    }

    #[test]
    fn update_reason_not_skill() {
        let mut ext = extension("first", "demo");
        ext.kind = ExtensionKind::Mcp;

        assert_eq!(update_reason(&ext), "not_skill");
    }
}

#[cfg(test)]
mod token_persistence_tests {
    use super::{read_token_if_secure, write_token_0600};

    /// Write persists the token and read reads it back; on Unix the file is
    /// owner-only (0600).
    #[test]
    fn write_persists_token_owner_only() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("web-token");

        write_token_0600(&path, "deadbeef").unwrap();

        assert_eq!(read_token_if_secure(&path).as_deref(), Some("deadbeef"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600, "token file must be owner-only");
        }
    }

    /// A token file readable by group or others is refused, so the caller
    /// regenerates rather than trusting a token other users could have read.
    #[cfg(unix)]
    #[test]
    fn read_rejects_group_or_world_readable_token() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("web-token");
        std::fs::write(&path, "deadbeef").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();

        assert_eq!(read_token_if_secure(&path), None);
    }

    /// Overwriting an existing token file resets its permissions to owner-only,
    /// even if it was previously group/world-readable.
    #[cfg(unix)]
    #[test]
    fn write_rehardens_preexisting_loose_file() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("web-token");
        std::fs::write(&path, "old").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();

        write_token_0600(&path, "new").unwrap();

        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        assert_eq!(read_token_if_secure(&path).as_deref(), Some("new"));
    }
}

fn run_update(data_dir: &Path, only_check: bool, repo: Option<String>, save: bool) -> Result<()> {
    use hk_core::update;
    if let Some(repo) = &repo {
        anyhow::ensure!(
            update::valid_repo(repo),
            "Use the form owner/name, not {repo:?}"
        );
    }
    if save {
        let repo = repo
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("--save needs --repo owner/name"))?;
        update::save_source(data_dir, repo)?;
        println!("Updates will come from {repo}");
    }
    let repo = repo.unwrap_or_else(|| update::source(data_dir));
    println!("Looking for the newest release of {repo}…");
    let found = update::check(&repo)?;
    if !found.available {
        println!("No newer compatible release (latest tag: {}).", found.tag);
    } else if only_check {
        println!("{} is available. Run `hk update` to install it.", found.tag);
    } else {
        println!("Downloading {}…", found.tag);
        update::install(&found)?;
        println!(
            "Updated to {}. Restart `hk serve` (or its service) to use it.",
            found.tag
        );
    }
    Ok(())
}
