use super::{AssetKind, Harness, RootSelector};
use crate::adapter::{AgentAdapter, hermes::HermesAdapter};
use anyhow::{Context, Result};
use serde::Serialize;
use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

#[derive(Debug, Serialize)]
pub struct DiscoveredRoot {
    pub selector: RootSelector,
    pub path: PathBuf,
    pub assets: Vec<DiscoveredAsset>,
}

/// Inventory candidates have not been approved for tracking or checked for
/// secrets. In particular, settings can contain credentials and commands.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct DiscoveredAsset {
    pub kind: AssetKind,
    pub relative_path: PathBuf,
    pub trackable_document: bool,
}

pub fn discover() -> Result<Vec<DiscoveredRoot>> {
    discover_at(&crate::home_dir())
}

pub(super) fn discover_at(home: &Path) -> Result<Vec<DiscoveredRoot>> {
    let absolute_override = |name| {
        std::env::var_os(name)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    let mut roots = discover_roots(
        home,
        absolute_override("CODEX_HOME"),
        absolute_override("CLAUDE_CONFIG_DIR"),
        absolute_override("XDG_CONFIG_HOME"),
        absolute_override("OPENCODE_CONFIG_DIR"),
        absolute_override("HERMES_HOME"),
    )?;
    for root in super::roots::registered(home)? {
        if root.harness == Harness::Hermes {
            add_hermes(&mut roots, home, &root.name, root.path)?;
        } else {
            add_root(&mut roots, root.harness, &root.name, None, root.path)?;
        }
    }
    Ok(roots)
}

fn discover_roots(
    home: &Path,
    codex_home: Option<PathBuf>,
    claude_config_dir: Option<PathBuf>,
    xdg_config_home: Option<PathBuf>,
    opencode_dir: Option<PathBuf>,
    hermes_home: Option<PathBuf>,
) -> Result<Vec<DiscoveredRoot>> {
    let mut roots = vec![];
    let codex = home.join(".codex");
    let opencode = xdg_config_home
        .unwrap_or_else(|| home.join(".config"))
        .join("opencode");
    add_root(
        &mut roots,
        Harness::Claude,
        "default",
        None,
        home.join(".claude"),
    )?;
    if let Some(path) = claude_config_dir {
        add_root(&mut roots, Harness::Claude, "claude_config_dir", None, path)?;
    }
    add_root(&mut roots, Harness::Codex, "default", None, codex)?;
    if let Some(path) = codex_home {
        add_root(&mut roots, Harness::Codex, "codex_home", None, path)?;
    }
    add_root(&mut roots, Harness::Opencode, "default", None, opencode)?;
    if let Some(path) = opencode_dir {
        add_root(
            &mut roots,
            Harness::Opencode,
            "opencode_config_dir",
            None,
            path,
        )?;
    }
    // The shared customization root of the App, IDE and CLI. Siblings such as
    // antigravity-cli (settings, OAuth tokens) and the Gemini CLI files in
    // ~/.gemini stay outside the root.
    let antigravity = home.join(".gemini").join("config");
    add_root(
        &mut roots,
        Harness::Antigravity,
        "default",
        None,
        antigravity,
    )?;
    let default_hermes = home.join(".hermes");
    let selected_hermes = hermes_home.map(|path| match path.parent() {
        Some(parent) if parent.ends_with("profiles") => {
            parent.parent().map(Path::to_owned).unwrap_or(path)
        }
        _ => path,
    });
    add_hermes(&mut roots, home, "default", default_hermes)?;
    if let Some(path) = selected_hermes {
        add_hermes(&mut roots, home, "hermes_home", path)?;
    }
    Ok(roots)
}

fn add_hermes(
    roots: &mut Vec<DiscoveredRoot>,
    home: &Path,
    root_name: &str,
    path: PathBuf,
) -> Result<()> {
    if !add_root(
        roots,
        Harness::Hermes,
        root_name,
        Some("default".into()),
        path.clone(),
    )? {
        return Ok(());
    }
    let hermes = HermesAdapter::at_root(home.to_owned(), path.clone());
    for (name, adapter) in hermes
        .named_profiles()
        .with_context(|| format!("Discovering Hermes profiles under {}", path.display()))?
    {
        add_root(
            roots,
            Harness::Hermes,
            root_name,
            Some(name),
            adapter.base_dir(),
        )?;
    }
    Ok(())
}

fn add_root(
    roots: &mut Vec<DiscoveredRoot>,
    harness: Harness,
    root: &str,
    native_profile: Option<String>,
    path: PathBuf,
) -> Result<bool> {
    if !metadata(&path)?.is_some_and(|metadata| metadata.file_type().is_dir())
        || roots.iter().any(|entry| {
            entry.selector.harness == harness && crate::paths_equal(&entry.path, &path)
        })
    {
        return Ok(false);
    }
    roots.push(DiscoveredRoot {
        selector: RootSelector {
            harness,
            root: root.into(),
            native_profile,
        },
        assets: discover_assets(harness, &path)?,
        path,
    });
    Ok(true)
}

fn metadata(path: &Path) -> Result<Option<fs::Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => Ok(Some(metadata)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).with_context(|| format!("Inspecting {}", path.display())),
    }
}

fn discover_assets(harness: Harness, root: &Path) -> Result<Vec<DiscoveredAsset>> {
    use AssetKind::{Command, Config, CustomAgent, Instructions};

    let (files, directories): (&[(&str, AssetKind)], &[(&str, &str, AssetKind)]) = match harness {
        Harness::Claude => (
            &[("settings.json", Config), ("CLAUDE.md", Instructions)],
            &[("agents", "md", CustomAgent), ("commands", "md", Command)],
        ),
        Harness::Codex => (
            &[
                ("config.toml", Config),
                ("hooks.json", AssetKind::Hook),
                ("AGENTS.md", Instructions),
                ("AGENTS.override.md", Instructions),
            ],
            &[("agents", "toml", CustomAgent)],
        ),
        Harness::Opencode => (
            &[
                ("opencode.json", Config),
                ("opencode.jsonc", Config),
                ("AGENTS.md", Instructions),
            ],
            &[
                ("agents", "md", CustomAgent),
                ("agent", "md", CustomAgent),
                ("commands", "md", Command),
                ("command", "md", Command),
            ],
        ),
        Harness::Hermes => (&[("config.yaml", Config), ("SOUL.md", Instructions)], &[]),
        Harness::Antigravity => (&[], &[("rules", "md", Instructions)]),
    };

    let mut assets = Vec::new();
    for &(path, kind) in files {
        if metadata(&root.join(path))?.is_some_and(|metadata| metadata.file_type().is_file()) {
            assets.push(DiscoveredAsset {
                kind,
                relative_path: path.into(),
                trackable_document: super::documents::document_kind(harness, path).is_ok(),
            });
        }
    }
    for &(directory, extension, kind) in directories {
        let path = root.join(directory);
        if !metadata(&path)?.is_some_and(|metadata| metadata.file_type().is_dir()) {
            continue;
        }
        for entry in fs::read_dir(&path)
            .and_then(|entries| entries.collect::<io::Result<Vec<_>>>())
            .with_context(|| format!("Listing {}", path.display()))?
        {
            let filename = entry.file_name();
            if entry.file_type()?.is_file()
                && filename.to_str().is_some_and(|name| !name.starts_with('.'))
                && Path::new(&filename)
                    .extension()
                    .is_some_and(|ext| ext == extension)
            {
                let relative_path = Path::new(directory).join(&filename);
                let trackable_document = filename.to_str().is_some_and(|filename| {
                    super::documents::document_kind(harness, &format!("{directory}/{filename}"))
                        .is_ok()
                });
                assets.push(DiscoveredAsset {
                    kind,
                    relative_path,
                    trackable_document,
                });
            }
        }
    }
    assets.sort_by(|left, right| left.relative_path.cmp(&right.relative_path));
    // Names differing only by letter case would overwrite each other on a
    // case-insensitive filesystem, so none of them is offered for sync.
    let lowered: Vec<_> = assets
        .iter()
        .map(|asset| asset.relative_path.to_string_lossy().to_ascii_lowercase())
        .collect();
    for (asset, name) in assets.iter_mut().zip(&lowered) {
        if lowered.iter().filter(|other| *other == name).count() > 1 {
            asset.trackable_document = false;
        }
    }
    Ok(assets)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn touch(home: &Path, relative: &str) {
        let path = home.join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "").unwrap();
    }

    #[test]
    fn names_differing_only_by_case_are_not_trackable() {
        let temp = tempfile::tempdir().unwrap();
        for path in [
            "commands/Review.md",
            "commands/review.md",
            "commands/ship.md",
        ] {
            touch(temp.path(), path);
        }
        let assets = discover_assets(Harness::Claude, temp.path()).unwrap();
        let trackable: Vec<_> = assets
            .iter()
            .filter(|asset| asset.trackable_document)
            .map(|asset| asset.relative_path.to_string_lossy().into_owned())
            .collect();
        assert_eq!(trackable, ["commands/ship.md"]);
        assert_eq!(assets.len(), 3);
    }

    #[test]
    fn hermes_profiles_are_distinct_and_runtime_markers_are_not_assets() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        for path in [
            ".hermes/SOUL.md",
            ".hermes/profiles/work/config.yaml",
            ".hermes/profiles/research/.env",
            ".hermes/profiles/research/SOUL.md",
            ".hermes/profiles/research/memories/MEMORY.md",
            ".hermes/profiles/research/sessions/session.json",
            ".hermes/profiles/research/auth.json",
            ".hermes/profiles/ghost/logs/error.log",
            ".hermes/profiles/gone/config.yaml",
            ".hermes/profiles/.deleted/gone",
        ] {
            touch(home, path);
        }
        let roots = discover_roots(
            home,
            None,
            None,
            None,
            None,
            Some(home.join(".hermes/profiles/work")),
        )
        .unwrap();
        let names: Vec<_> = roots
            .iter()
            .map(|root| root.selector.native_profile.as_deref().unwrap())
            .collect();
        assert_eq!(names, ["default", "research", "work"]);
        assert_eq!(
            roots[1].assets,
            [DiscoveredAsset {
                kind: AssetKind::Instructions,
                relative_path: "SOUL.md".into(),
                trackable_document: true,
            }]
        );
        assert_eq!(roots[2].path, home.join(".hermes/profiles/work"));
    }

    #[test]
    fn alternate_roots_and_opencode_agents_are_discovered_without_project_files() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        for path in [
            ".codex/config.toml",
            "codex-work/config.toml",
            "codex-work/auth.json",
            "xdg/opencode/opencode.jsonc",
            "extra/agents/research.md",
            "extra/agent/build.md",
            "extra/commands/test.md",
            "extra/agents/.temporary.md",
            "extra/agents/nested/other.md",
            "unrelated/.opencode/agents/project.md",
        ] {
            touch(home, path);
        }
        let roots = discover_roots(
            home,
            Some(home.join("codex-work")),
            None,
            Some(home.join("xdg")),
            Some(home.join("extra")),
            None,
        )
        .unwrap();
        assert_eq!(roots.len(), 4);
        assert_eq!(roots[1].assets.len(), 1);
        let paths: Vec<_> = roots[3]
            .assets
            .iter()
            .map(|asset| asset.relative_path.as_path())
            .collect();
        assert_eq!(
            paths,
            [
                Path::new("agent/build.md"),
                Path::new("agents/research.md"),
                Path::new("commands/test.md")
            ]
        );
    }

    #[test]
    fn claude_roots_expose_only_shareable_documents() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        for path in [
            ".claude/settings.json",
            ".claude/settings.local.json",
            ".claude/.credentials.json",
            ".claude/CLAUDE.md",
            ".claude/history.jsonl",
            ".claude/agents/review.md",
            ".claude/commands/test.md",
            ".claude/projects/p/memory/note.md",
            ".claude/todos/t.json",
            "claude-work/settings.json",
        ] {
            touch(home, path);
        }
        let roots =
            discover_roots(home, None, Some(home.join("claude-work")), None, None, None).unwrap();
        assert_eq!(roots.len(), 2);
        assert_eq!(roots[0].selector.root, "default");
        assert_eq!(roots[1].selector.root, "claude_config_dir");
        let paths: Vec<_> = roots[0]
            .assets
            .iter()
            .map(|asset| asset.relative_path.as_path())
            .collect();
        assert_eq!(
            paths,
            [
                Path::new("CLAUDE.md"),
                Path::new("agents/review.md"),
                Path::new("commands/test.md"),
                Path::new("settings.json"),
            ]
        );
        assert!(roots[0].assets.iter().all(|asset| asset.trackable_document));
    }

    #[test]
    fn antigravity_root_is_the_shared_config_and_not_its_siblings() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        for path in [
            ".gemini/config/mcp_config.json",
            ".gemini/config/rules/style.md",
            ".gemini/config/rules/.draft.md",
            ".gemini/config/rules/notes.txt",
            ".gemini/config/hooks.json",
            ".gemini/config/skills/demo/SKILL.md",
            ".gemini/antigravity-cli/settings.json",
            ".gemini/antigravity/mcp_oauth_tokens.json",
            ".gemini/settings.json",
            ".gemini/GEMINI.md",
            ".gemini/oauth_creds.json",
        ] {
            touch(home, path);
        }
        let roots = discover_roots(home, None, None, None, None, None).unwrap();
        assert_eq!(roots.len(), 1);
        assert_eq!(roots[0].selector.harness, Harness::Antigravity);
        assert_eq!(roots[0].selector.root, "default");
        assert_eq!(roots[0].path, home.join(".gemini/config"));
        assert_eq!(
            roots[0].assets,
            [DiscoveredAsset {
                kind: AssetKind::Instructions,
                relative_path: "rules/style.md".into(),
                trackable_document: true,
            }]
        );
        // Without the shared config there is no root, even with a CLI install.
        fs::remove_dir_all(home.join(".gemini/config")).unwrap();
        assert!(
            discover_roots(home, None, None, None, None, None)
                .unwrap()
                .is_empty()
        );
    }

    #[cfg(unix)]
    #[test]
    fn does_not_follow_links_inside_an_inventory_root() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        touch(home, "outside/auth.json");
        touch(home, "outside/helper.md");
        fs::create_dir(home.join("extra")).unwrap();
        std::os::unix::fs::symlink(home.join("outside"), home.join("extra/agents")).unwrap();
        std::os::unix::fs::symlink(
            home.join("outside/auth.json"),
            home.join("extra/opencode.json"),
        )
        .unwrap();
        let roots = discover_roots(home, None, None, None, Some(home.join("extra")), None).unwrap();
        assert!(roots[0].assets.is_empty());
    }
}
