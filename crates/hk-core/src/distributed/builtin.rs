//! Skills that came with a harness. Hermes records every bundled skill and a
//! fingerprint of its original files in `skills/.bundled_manifest`, which tells
//! an untouched bundled skill from one that was edited.

use md5::{Digest, Md5};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

pub(super) const UNCHANGED: &str = "unchanged";
pub(super) const EDITED: &str = "edited";

/// Bundled skill names and original fingerprints, from one skills folder.
pub(super) fn manifest(skills: &Path) -> BTreeMap<String, String> {
    fs::read_to_string(skills.join(".bundled_manifest"))
        .unwrap_or_default()
        .lines()
        .filter_map(|line| line.trim().split_once(':'))
        .map(|(name, hash)| (name.trim().to_owned(), hash.trim().to_owned()))
        .collect()
}

fn files(dir: &Path, found: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        let name = entry.file_name();
        if path.is_dir() {
            if name != "__pycache__" {
                files(&path, found);
            }
        } else if path.extension().is_none_or(|ext| ext != "pyc") {
            found.push(path);
        }
    }
}

fn fingerprint(dir: &Path, paths: &[PathBuf]) -> Option<String> {
    let mut hasher = Md5::new();
    for path in paths {
        let mut relative = path.strip_prefix(dir).ok()?.to_str()?.to_owned();
        // Turning a skill off renames the file without editing it.
        if relative == "SKILL.md.disabled" {
            relative = "SKILL.md".into();
        }
        hasher.update(relative.as_bytes());
        hasher.update(fs::read(path).ok()?);
    }
    Some(format!("{:x}", hasher.finalize()))
}

/// Whether the harness itself provides the skill at `dir`, in a folder it
/// writes and refreshes on its own: Claude's account skills (`skills/synced`)
/// and the skills Codex ships (`skills/.system`). Nobody edits these in place,
/// so they are treated like an untouched Hermes bundled skill.
pub(super) fn provided(dir: &Path) -> bool {
    let parts: Vec<_> = dir.components().map(|part| part.as_os_str()).collect();
    parts
        .windows(2)
        .any(|pair| pair[0] == "skills" && (pair[1] == "synced" || pair[1] == ".system"))
}

/// Whether the skill at `dir` still matches `original`.
pub(super) fn state(dir: &Path, original: &str) -> &'static str {
    let mut paths = Vec::new();
    files(dir, &mut paths);
    // Path order differs between Hermes' Python versions, so accept either.
    paths.sort();
    if fingerprint(dir, &paths).as_deref() == Some(original) {
        return UNCHANGED;
    }
    paths.sort_by(|a, b| a.as_os_str().cmp(b.as_os_str()));
    if fingerprint(dir, &paths).as_deref() == Some(original) {
        return UNCHANGED;
    }
    EDITED
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skills_a_harness_writes_itself_are_recognised() {
        assert!(provided(Path::new("/h/.claude/skills/synced/abc/pdf")));
        assert!(provided(Path::new("/h/.codex/skills/.system/imagegen")));
        assert!(!provided(Path::new("/h/.claude/skills/pdf")));
        assert!(!provided(Path::new("/h/.codex/skills/unslop")));
    }

    #[test]
    fn tells_an_untouched_bundled_skill_from_an_edited_one() {
        let temp = tempfile::tempdir().unwrap();
        let skill = temp.path().join("notes");
        fs::create_dir_all(&skill).unwrap();
        fs::write(skill.join("SKILL.md"), "hello").unwrap();
        let mut hasher = Md5::new();
        hasher.update("SKILL.md");
        hasher.update("hello");
        let original = format!("{:x}", hasher.finalize());
        fs::write(
            temp.path().join(".bundled_manifest"),
            format!("notes:{original}\n"),
        )
        .unwrap();
        assert_eq!(manifest(temp.path())["notes"], original);
        assert_eq!(state(&skill, &original), UNCHANGED);
        fs::rename(skill.join("SKILL.md"), skill.join("SKILL.md.disabled")).unwrap();
        assert_eq!(state(&skill, &original), UNCHANGED);
        fs::write(skill.join("extra.md"), "mine").unwrap();
        assert_eq!(state(&skill, &original), EDITED);
    }
}
