//! Copies of skills made before they are removed or replaced, and how one is
//! put back.

use crate::adapter::AgentAdapter;
use crate::models::ExtensionKind;
use crate::{scanner, store::Store};
use anyhow::{Context, Result, ensure};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

const FOLDER: &str = "backups/skills";
/// How many are described; older folders stay on disk.
const LISTED: usize = 200;

/// Written beside each copy.
#[derive(Debug, Deserialize, Serialize)]
struct Note {
    /// `skill/<agent>/<name>`.
    key: String,
    /// Where the skill was.
    path: PathBuf,
}

#[derive(Debug, Serialize)]
pub struct Backup {
    pub id: String,
    pub key: String,
    pub agent: String,
    pub name: String,
    /// When it was made, as RFC 3339.
    pub created: String,
}

fn copy(from: &Path, to: &Path) -> Result<()> {
    if fs::metadata(from)?.is_dir() {
        fs::create_dir_all(to)?;
        for entry in fs::read_dir(from)? {
            let entry = entry?;
            let kind = entry.file_type()?;
            // Links inside a skill are left out rather than followed, and so
            // are folders that can be fetched again and may be huge.
            let name = entry.file_name();
            let rebuildable = kind.is_dir() && (name == ".git" || name == "node_modules");
            if (kind.is_dir() || kind.is_file()) && !rebuildable {
                copy(&entry.path(), &to.join(entry.file_name()))?;
            }
        }
    } else {
        fs::create_dir_all(to.parent().context("Invalid backup path")?)?;
        fs::copy(from, to)?;
    }
    Ok(())
}

/// Keep a copy of a skill that is about to be uninstalled. Other kinds of
/// extension are left alone.
pub fn save_extension(
    data_dir: &Path,
    store: &Mutex<Store>,
    adapters: &[Box<dyn AgentAdapter>],
    id: &str,
) -> Result<()> {
    let (ext, projects) = {
        let store = store.lock();
        let Some(ext) = store.get_extension(id)? else {
            return Ok(());
        };
        (ext, store.list_project_tuples())
    };
    if ext.kind != ExtensionKind::Skill {
        return Ok(());
    }
    let Some(found) = scanner::find_skill_by_id(adapters, id, &ext.agents, &projects) else {
        return Ok(());
    };
    let agent = ext.agents.first().map_or("unknown", String::as_str);
    let folder = found.entry_path.file_name().and_then(|name| name.to_str());
    save(
        data_dir,
        agent,
        folder.unwrap_or(&ext.name),
        &found.entry_path,
    )
}

/// Keep a copy of the skill at `path`, which is a folder or a single file.
pub fn save(data_dir: &Path, agent: &str, name: &str, path: &Path) -> Result<()> {
    let safe: String = format!("{agent}-{name}")
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || "-_.@".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect();
    let stamp = chrono::Utc::now().format(STAMP);
    let id = format!("{safe}.{stamp}");
    let folder = data_dir.join(FOLDER);
    copy(path, &folder.join(&id))?;
    prune(data_dir);
    let note = Note {
        key: format!("skill/{agent}/{name}"),
        path: path.to_owned(),
    };
    fs::write(
        folder.join(format!("{id}.json")),
        serde_json::to_vec(&note)?,
    )?;
    Ok(())
}

const STAMP: &str = "%Y%m%dT%H%M%S%.3fZ";

fn created(id: &str) -> Option<String> {
    // The stamp has a dot of its own, before the milliseconds.
    let at = id.rfind('.').and_then(|last| id[..last].rfind('.'))?;
    let time = chrono::NaiveDateTime::parse_from_str(&id[at + 1..], STAMP).ok()?;
    Some(time.and_utc().to_rfc3339())
}

fn note(folder: &Path, id: &str) -> Option<Note> {
    serde_json::from_slice(&fs::read(folder.join(format!("{id}.json"))).ok()?).ok()
}

fn describe(folder: &Path, id: String) -> Option<Backup> {
    let key = note(folder, &id)?.key;
    let (agent, name) = key.strip_prefix("skill/")?.split_once('/')?;
    Some(Backup {
        created: created(&id)?,
        agent: agent.to_owned(),
        name: name.to_owned(),
        id,
        key,
    })
}

/// Newest first.
pub fn list(data_dir: &Path) -> Vec<Backup> {
    let folder = data_dir.join(FOLDER);
    let Ok(entries) = fs::read_dir(&folder) else {
        return Vec::new();
    };
    let mut found: Vec<Backup> = entries
        .filter_map(|entry| {
            let id = entry.ok()?.file_name().into_string().ok()?;
            describe(&folder, id)
        })
        .collect();
    found.sort_by(|a, b| b.created.cmp(&a.created));
    found.truncate(LISTED);
    found
}

/// Throw away the named backups, or all of them.
pub fn clear(data_dir: &Path, ids: Option<&[String]>) -> Result<()> {
    let folder = data_dir.join(FOLDER);
    let Ok(entries) = fs::read_dir(&folder) else {
        return Ok(());
    };
    let found: Vec<String> = match ids {
        Some(ids) => ids.to_vec(),
        None => entries
            .filter_map(|e| e.ok()?.file_name().into_string().ok())
            .filter(|name| !name.ends_with(".json"))
            .collect(),
    };
    for id in found {
        ensure!(
            !id.is_empty() && !id.contains(['/', '\\']) && id != "..",
            "Unrecognized backup"
        );
        let copy = folder.join(&id);
        if fs::symlink_metadata(&copy).is_ok_and(|m| m.is_dir()) {
            fs::remove_dir_all(&copy)?;
        } else if copy.exists() {
            fs::remove_file(&copy)?;
        }
        let _ = fs::remove_file(folder.join(format!("{id}.json")));
    }
    Ok(())
}

/// Backups older than this are thrown away when a new one is made.
const KEPT_DAYS: i64 = 90;

fn prune(data_dir: &Path) {
    let old = chrono::Utc::now() - chrono::Duration::days(KEPT_DAYS);
    let stale: Vec<String> = fs::read_dir(data_dir.join(FOLDER))
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|id| !id.ends_with(".json"))
        .filter(|id| {
            created(id)
                .and_then(|c| chrono::DateTime::parse_from_rfc3339(&c).ok())
                .is_some_and(|c| c < old)
        })
        .collect();
    let _ = clear(data_dir, Some(&stale));
}

/// Put a copy back where it was, keeping what is there now as another backup.
/// Returns the skill's key.
pub fn restore(data_dir: &Path, id: &str) -> Result<String> {
    ensure!(
        !id.is_empty() && !id.contains(['/', '\\']) && id != "..",
        "Unrecognized backup"
    );
    let folder = data_dir.join(FOLDER);
    let Note { key, path } = note(&folder, id).context("That backup is gone")?;
    let source = folder.join(id);
    ensure!(source.exists(), "That backup is gone");
    let parent = path.parent().context("Invalid backup path")?;
    fs::create_dir_all(parent)?;
    // Copy first: if that fails nothing has been touched.
    let staging = tempfile::Builder::new()
        .prefix(".hk-restore-")
        .tempdir_in(parent)?;
    let fresh = staging.path().join("new");
    copy(&source, &fresh)?;
    if path.exists() {
        let (agent, name) = key
            .strip_prefix("skill/")
            .and_then(|rest| rest.split_once('/'))
            .context("Unrecognized backup")?;
        save(data_dir, agent, name, &path)?;
        if fs::symlink_metadata(&path)?.is_dir() {
            fs::remove_dir_all(&path)?;
        } else {
            fs::remove_file(&path)?;
        }
    }
    fs::rename(&fresh, &path)?;
    Ok(key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restores_what_was_saved_and_keeps_what_it_replaces() {
        let home = tempfile::tempdir().unwrap();
        let skill = home.path().join("skills/demo");
        fs::create_dir_all(&skill).unwrap();
        fs::write(skill.join("SKILL.md"), "first").unwrap();
        save(home.path(), "codex", "demo", &skill).unwrap();
        fs::remove_dir_all(&skill).unwrap();

        let saved = list(home.path());
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].key, "skill/codex/demo");
        assert_eq!(
            restore(home.path(), &saved[0].id).unwrap(),
            "skill/codex/demo"
        );
        assert_eq!(fs::read_to_string(skill.join("SKILL.md")).unwrap(), "first");

        std::thread::sleep(std::time::Duration::from_millis(5));
        fs::write(skill.join("SKILL.md"), "second").unwrap();
        restore(home.path(), &saved[0].id).unwrap();
        assert_eq!(list(home.path()).len(), 2);
        assert!(restore(home.path(), "../demo").is_err());

        clear(home.path(), Some(&[list(home.path())[0].id.clone()])).unwrap();
        assert_eq!(list(home.path()).len(), 1);
        clear(home.path(), None).unwrap();
        assert!(list(home.path()).is_empty());
    }

    #[test]
    fn rebuildable_folders_are_left_out() {
        let home = tempfile::tempdir().unwrap();
        let skill = home.path().join("skills/demo");
        for folder in [".git", "node_modules/pkg", "src"] {
            fs::create_dir_all(skill.join(folder)).unwrap();
            fs::write(skill.join(folder).join("f"), "x").unwrap();
        }
        fs::write(skill.join("SKILL.md"), "s").unwrap();
        save(home.path(), "codex", "demo", &skill).unwrap();
        let copy = home.path().join(FOLDER).join(&list(home.path())[0].id);
        assert!(copy.join("SKILL.md").exists() && copy.join("src/f").exists());
        assert!(!copy.join(".git").exists() && !copy.join("node_modules").exists());
    }
}
