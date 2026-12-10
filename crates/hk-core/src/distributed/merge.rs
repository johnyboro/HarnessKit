//! The library is an ordinary Git history that several machines add to, often
//! while unable to reach each other. This module creates it, commits to it and
//! merges two lines of it, whether they arrive from a Git remote or from
//! another machine.
//!
//! Merging works on whole "units" (one document, or one skill directory) so a
//! skill is never assembled from two versions. When both sides changed a unit,
//! the newer commit wins in the library and the losing content hash is recorded
//! in `state.json`. A machine that still holds the losing content then sees a
//! conflict and is asked which version to keep.

use super::library::{LibraryManifest, read_snapshot};
use crate::git;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::Path;
use uuid::Uuid;

pub(super) const MANIFEST: &str = "harnesskit.json";
pub(super) const STATE: &str = "state.json";
const INCOMING: &str = "refs/hk/incoming";

/// Desired state shared by every machine.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct SharedState {
    #[serde(default)]
    pub items: BTreeMap<String, SharedItem>,
    /// Setups (a harness, or one Hermes profile) that are shared, and with whom.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub setups: BTreeMap<String, Audience>,
    /// Files (agents, instructions, settings) shared differently from their setup.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub files: BTreeMap<String, Audience>,
    /// Items and files someone chose to keep to one machine.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub excluded: BTreeMap<String, bool>,
    /// Deleted skills, with the content hash that was deleted.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub deleted: BTreeMap<String, String>,
    /// Content that lost a merge, by unit path.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub discarded: BTreeMap<String, BTreeSet<String>>,
}

/// The machines something is shared with; no list means all of them.
#[derive(Debug, Default, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Audience {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machines: Option<BTreeSet<Uuid>>,
}

impl Audience {
    pub fn includes(&self, machine: Uuid) -> bool {
        self.machines
            .as_ref()
            .is_none_or(|machines| machines.contains(&machine))
    }
}

impl SharedState {
    pub fn setup_includes(&self, setup: &str, machine: Uuid) -> bool {
        self.setups
            .get(setup)
            .is_none_or(|audience| audience.includes(machine))
    }

    /// A file follows its setup unless it was shared differently.
    pub fn file_includes(&self, setup: &str, path: &str, machine: Uuid) -> bool {
        match self.files.get(&format!("{setup}:{path}")) {
            Some(audience) => audience.includes(machine),
            None => self.setup_includes(setup, machine),
        }
    }
}

#[derive(Debug, Default, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SharedItem {
    pub enabled: bool,
}

/// One file in a revision: its Git mode and blob ID.
pub(super) type Tree = BTreeMap<String, (String, String)>;

pub(super) fn text(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub(super) fn sha(bytes: &[u8]) -> String {
    text(&Sha256::digest(bytes))
}

/// Hash of a set of files, independent of where they live.
pub(super) fn files_hash<'a>(files: impl IntoIterator<Item = (&'a str, &'a [u8])>) -> String {
    let sorted: BTreeMap<&str, &[u8]> = files.into_iter().collect();
    let mut hasher = Sha256::new();
    for (path, content) in sorted {
        hasher.update(path.as_bytes());
        hasher.update([0]);
        hasher.update(Sha256::digest(content));
    }
    text(&hasher.finalize())
}

/// The paths HarnessKit reads and writes. A repository may hold anything else
/// (a README, CI settings); that is carried along untouched and never read.
fn owned(path: &str) -> bool {
    path == MANIFEST
        || path == STATE
        || path.starts_with("skills/")
        || path.starts_with("profiles/")
}

fn safe_path(path: &str) -> bool {
    owned(path)
        && !path.contains('\\')
        && path
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != ".." && part != ".git")
}

pub(super) fn tree(dir: &Path, revision: &str, prefix: Option<&str>) -> Result<Tree> {
    let mut args = vec!["ls-tree", "-r", "-z", "--full-tree", revision];
    if let Some(prefix) = prefix {
        args.extend(["--", prefix]);
    }
    let output = git::run_bytes(Some(dir), &args)?;
    let mut entries = Tree::new();
    for record in output.split(|byte| *byte == 0).filter(|r| !r.is_empty()) {
        let record = std::str::from_utf8(record).context("Library path is not UTF-8")?;
        let (meta, path) = record.split_once('\t').context("Unreadable library tree")?;
        let mut meta = meta.split(' ');
        let (mode, kind, blob) = (meta.next(), meta.next(), meta.next());
        ensure!(
            !owned(path)
                || (matches!(mode, Some("100644" | "100755"))
                    && kind == Some("blob")
                    && safe_path(path)),
            "The library contains an unsupported entry: {path}"
        );
        entries.insert(
            path.to_owned(),
            (
                mode.unwrap_or_default().to_owned(),
                blob.unwrap_or_default().to_owned(),
            ),
        );
    }
    Ok(entries)
}

pub(super) fn blob(dir: &Path, id: &str) -> Result<Vec<u8>> {
    let size: u64 = git::run(Some(dir), &["cat-file", "-s", id])?.parse()?;
    ensure!(size <= 4 * 1024 * 1024, "A library file is too large");
    Ok(git::run_bytes(Some(dir), &["cat-file", "blob", id])?)
}

pub(super) fn shared_state(dir: &Path, revision: &str) -> Result<SharedState> {
    match tree(dir, revision, Some(STATE))?.get(STATE) {
        Some((_, id)) => serde_json::from_slice(&blob(dir, id)?).context("Invalid library state"),
        None => Ok(SharedState::default()),
    }
}

pub(super) struct FileWrite {
    pub path: String,
    pub content: Vec<u8>,
    pub executable: bool,
}

fn write_blob(dir: &Path, content: &[u8]) -> Result<String> {
    let mut file = tempfile::NamedTempFile::new()?;
    file.write_all(content)?;
    file.flush()?;
    let path = file.path().to_str().context("Library path is not UTF-8")?;
    Ok(git::run(
        Some(dir),
        &["hash-object", "-w", "--no-filters", "--", path],
    )?)
}

fn commit_tree(dir: &Path, tree: &str, parents: &[&str], message: &str) -> Result<String> {
    // Containers and fresh servers often have no Git identity. Library commits
    // then use a neutral one rather than failing.
    let configured =
        |key: &str| git::run(Some(dir), &["config", "--get", key]).is_ok_and(|v| !v.is_empty());
    let mut args = Vec::new();
    if !(configured("user.name") && configured("user.email")) {
        args.extend([
            "-c",
            "user.name=HarnessKit",
            "-c",
            "user.email=harnesskit@localhost",
        ]);
    }
    args.extend(["commit-tree", tree, "-m", message]);
    for parent in parents {
        args.extend(["-p", parent]);
    }
    git::run(Some(dir), &args)
        .context("Could not create library commit; check your Git author configuration")
}

fn head_branch(dir: &Path) -> Result<String> {
    let branch = git::run(Some(dir), &["symbolic-ref", "HEAD"])?;
    ensure!(
        branch.starts_with("refs/heads/"),
        "Expected a library branch"
    );
    Ok(branch)
}

/// Commit writes and removals on top of `parent` without a work tree, so no
/// repository content, attribute filter or hook is ever executed.
pub(super) fn commit(
    dir: &Path,
    parent: &str,
    writes: &[FileWrite],
    remove: &[String],
    message: &str,
) -> Result<String> {
    git::run(Some(dir), &["read-tree", parent])?;
    for prefix in remove {
        for path in tree(dir, parent, Some(prefix))?.keys() {
            git::run(Some(dir), &["update-index", "--force-remove", "--", path])?;
        }
    }
    for write in writes {
        ensure!(safe_path(&write.path), "Unsupported library path");
        let id = write_blob(dir, &write.content)?;
        let mode = if write.executable { "100755" } else { "100644" };
        git::run(
            Some(dir),
            &[
                "update-index",
                "--add",
                "--cacheinfo",
                &format!("{mode},{id},{}", write.path),
            ],
        )?;
    }
    let new_tree = git::run(Some(dir), &["write-tree"])?;
    if new_tree == git::run(Some(dir), &["rev-parse", &format!("{parent}^{{tree}}")])? {
        return Ok(parent.to_owned());
    }
    let commit = commit_tree(dir, &new_tree, &[parent], message)?;
    git::run(Some(dir), &["update-ref", "HEAD", &commit, parent])?;
    Ok(commit)
}

/// Create an empty local library. A remote can be added later, or never.
pub(super) fn init(dir: &Path, manifest: &LibraryManifest) -> Result<()> {
    let parent = dir.parent().context("Invalid library path")?;
    std::fs::create_dir_all(parent)?;
    let staging = tempfile::tempdir_in(parent)?;
    let path = staging.path().join("checkout");
    let target = path.to_str().context("Library path is not UTF-8")?;
    git::run(None, &["init", "-q", target])?;
    git::run(Some(&path), &["symbolic-ref", "HEAD", "refs/heads/main"])?;
    let id = write_blob(&path, serde_json::to_string_pretty(manifest)?.as_bytes())?;
    git::run(
        Some(&path),
        &[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("100644,{id},{MANIFEST}"),
        ],
    )?;
    let new_tree = git::run(Some(&path), &["write-tree"])?;
    let commit = commit_tree(&path, &new_tree, &[], "Create library")?;
    git::run(Some(&path), &["update-ref", "HEAD", &commit])?;
    std::fs::rename(path, dir)?;
    Ok(())
}

fn is_ancestor(dir: &Path, older: &str, newer: &str) -> bool {
    git::run(Some(dir), &["merge-base", "--is-ancestor", older, newer]).is_ok()
}

fn unit_of(path: &str) -> String {
    match path.split('/').collect::<Vec<_>>().as_slice() {
        ["skills", agent, name, ..] => format!("skills/{agent}/{name}"),
        _ => path.to_owned(),
    }
}

fn units(tree: Tree) -> BTreeMap<String, Tree> {
    let mut units = BTreeMap::<String, Tree>::new();
    for (path, entry) in tree {
        units.entry(unit_of(&path)).or_default().insert(path, entry);
    }
    units
}

fn unit_hash(dir: &Path, unit: &str, files: &Tree) -> Result<String> {
    if unit.starts_with("skills/") {
        let mut contents = Vec::new();
        for (path, (_, id)) in files {
            contents.push((path[unit.len() + 1..].to_owned(), blob(dir, id)?));
        }
        Ok(files_hash(
            contents.iter().map(|(p, c)| (p.as_str(), c.as_slice())),
        ))
    } else {
        match files.values().next() {
            Some((_, id)) => Ok(sha(&blob(dir, id)?)),
            None => Ok(String::new()),
        }
    }
}

/// Three-way merge of JSON objects, key by key; `ours` wins a true conflict.
fn merge_json(base: Option<&Value>, ours: Option<&Value>, theirs: Option<&Value>) -> Option<Value> {
    if ours == theirs || theirs == base {
        return ours.cloned();
    }
    if ours == base {
        return theirs.cloned();
    }
    match (ours, theirs) {
        (Some(Value::Object(a)), Some(Value::Object(b))) => {
            let empty = Map::new();
            let base = base.and_then(Value::as_object).unwrap_or(&empty);
            let mut merged = Map::new();
            for key in a.keys().chain(b.keys()).collect::<BTreeSet<_>>() {
                if let Some(value) = merge_json(base.get(key), a.get(key), b.get(key)) {
                    merged.insert(key.clone(), value);
                }
            }
            Some(Value::Object(merged))
        }
        _ => ours.cloned(),
    }
}

fn is_empty(dir: &Path, revision: &str) -> Result<bool> {
    let snapshot = read_snapshot(dir, revision)?;
    let state = shared_state(dir, revision)?;
    Ok(snapshot.manifest.profiles.is_empty() && state.items.is_empty() && state.setups.is_empty())
}

/// Bring `theirs` into the accepted history. `theirs` must be a commit that is
/// already present locally (fetched from a remote or imported from a bundle).
pub(super) fn integrate(dir: &Path, theirs: &str) -> Result<()> {
    let ours = git::run(Some(dir), &["rev-parse", "--verify", "HEAD^{commit}"])?;
    let theirs = git::run(
        Some(dir),
        &["rev-parse", "--verify", &format!("{theirs}^{{commit}}")],
    )?;
    if is_ancestor(dir, &theirs, &ours) {
        return Ok(());
    }
    let their_files = tree(dir, &theirs, None)?;
    if !their_files.keys().any(|path| owned(path)) {
        // A repository that holds no library yet, such as a new one with only
        // a README: keep its files and add the library on top.
        git::run(Some(dir), &["read-tree", &ours])?;
        let present = tree(dir, &ours, None)?;
        for (path, (mode, id)) in their_files
            .iter()
            .filter(|(p, _)| !present.contains_key(*p))
        {
            let entry = format!("{mode},{id},{path}");
            git::run(Some(dir), &["update-index", "--add", "--cacheinfo", &entry])?;
        }
        let joined = git::run(Some(dir), &["write-tree"])?;
        let commit = commit_tree(dir, &joined, &[&ours, &theirs], "Join a repository")?;
        git::run(Some(dir), &["update-ref", "HEAD", &commit, &ours])?;
        return Ok(());
    }
    // Validate everything about the incoming revision before accepting it.
    let incoming = read_snapshot(dir, &theirs)?;
    let their_tree = tree(dir, &theirs, None)?;
    shared_state(dir, &theirs)?;
    let current = read_snapshot(dir, &ours)?;
    let advance = |to: &str| git::run(Some(dir), &["update-ref", "HEAD", to, &ours]);
    if is_ancestor(dir, &ours, &theirs) {
        // The ID may only change when two separately created libraries were
        // joined, which leaves a merge commit behind.
        ensure!(
            incoming.manifest.id == current.manifest.id
                || is_empty(dir, &ours)?
                || git::run(
                    Some(dir),
                    &["rev-list", "--merges", &format!("{ours}..{theirs}")]
                )
                .is_ok_and(|merges| !merges.is_empty()),
            "Library ID changed"
        );
        advance(&theirs)?;
        return Ok(());
    }
    let base = git::run(Some(dir), &["merge-base", &ours, &theirs]).ok();
    // A library that was only just created has nothing worth merging.
    if base.is_none() && is_empty(dir, &ours)? {
        advance(&theirs)?;
        return Ok(());
    }
    if base.is_none() && is_empty(dir, &theirs)? {
        // Record the other history as merged so it can follow this one.
        let kept = git::run(Some(dir), &["rev-parse", &format!("{ours}^{{tree}}")])?;
        let commit = commit_tree(dir, &kept, &[&ours, &theirs], "Join an empty library")?;
        advance(&commit)?;
        return Ok(());
    }
    let base_tree = match &base {
        Some(base) => tree(dir, base, None)?,
        None => Tree::new(),
    };
    let time = |revision: &str| -> Result<(i64, String)> {
        let seconds = git::run(Some(dir), &["log", "-1", "--format=%ct", revision])?.parse()?;
        Ok((seconds, revision.to_owned()))
    };
    let ours_win = time(&ours)? >= time(&theirs)?;

    let our_units = units(tree(dir, &ours, None)?);
    let their_units = units(their_tree);
    let base_units = units(base_tree);
    let mut merged = Tree::new();
    let mut discarded = BTreeMap::<String, BTreeSet<String>>::new();
    let mut json = Vec::new();
    for unit in our_units
        .keys()
        .chain(their_units.keys())
        .collect::<BTreeSet<_>>()
    {
        let (a, b, o) = (
            our_units.get(unit),
            their_units.get(unit),
            base_units.get(unit),
        );
        if unit == MANIFEST || unit == STATE {
            let read = |files: Option<&Tree>| -> Result<Option<Value>> {
                files
                    .and_then(|f| f.values().next())
                    .map(|(_, id)| Ok(serde_json::from_slice(&blob(dir, id)?)?))
                    .transpose()
            };
            let (a, b, o) = (read(a)?, read(b)?, read(o)?);
            let (first, second) = if ours_win { (&a, &b) } else { (&b, &a) };
            if let Some(value) = merge_json(o.as_ref(), first.as_ref(), second.as_ref()) {
                json.push((unit.clone(), value));
            }
            continue;
        }
        let chosen = if a == b || b == o {
            a
        } else if a == o {
            b
        } else {
            let (winner, loser) = if ours_win { (a, b) } else { (b, a) };
            if let Some(loser) = loser.filter(|_| owned(unit) || unit.starts_with("skills/")) {
                discarded
                    .entry(unit.clone())
                    .or_default()
                    .insert(unit_hash(dir, unit, loser)?);
            }
            // Deleting on one side never beats an edit on the other.
            winner.or(loser)
        };
        if let Some(files) = chosen {
            merged.extend(files.clone());
        }
    }

    git::run(Some(dir), &["read-tree", "--empty"])?;
    let add = |path: &str, mode: &str, id: &str| {
        git::run(
            Some(dir),
            &[
                "update-index",
                "--add",
                "--cacheinfo",
                &format!("{mode},{id},{path}"),
            ],
        )
    };
    for (path, (mode, id)) in &merged {
        add(path, mode, id)?;
    }
    if !discarded.is_empty() && !json.iter().any(|(path, _)| path == STATE) {
        json.push((STATE.to_owned(), Value::Object(Map::new())));
    }
    for (path, mut value) in json {
        if path == STATE {
            let mut state: SharedState = serde_json::from_value(value)?;
            // Records from both sides accumulate.
            for revision in [&ours, &theirs] {
                for (unit, hashes) in shared_state(dir, revision)?.discarded {
                    state.discarded.entry(unit).or_default().extend(hashes);
                }
            }
            for (unit, hashes) in &discarded {
                state
                    .discarded
                    .entry(unit.clone())
                    .or_default()
                    .extend(hashes.iter().cloned());
            }
            value = serde_json::to_value(state)?;
        } else {
            let manifest: LibraryManifest = serde_json::from_value(value.clone())?;
            manifest.validate()?;
        }
        let id = write_blob(dir, serde_json::to_string_pretty(&value)?.as_bytes())?;
        add(&path, "100644", &id)?;
    }
    let new_tree = git::run(Some(dir), &["write-tree"])?;
    let commit = commit_tree(
        dir,
        &new_tree,
        &[&ours, &theirs],
        "Merge library changes from another machine",
    )?;
    advance(&commit)?;
    Ok(())
}

/// The accepted history as a self-contained Git bundle.
pub(super) fn export(dir: &Path) -> Result<Vec<u8>> {
    let branch = head_branch(dir)?;
    let file = tempfile::NamedTempFile::new()?;
    let path = file
        .path()
        .to_str()
        .context("Temporary path is not UTF-8")?;
    git::run(Some(dir), &["bundle", "create", path, &branch])?;
    Ok(std::fs::read(path)?)
}

pub(super) fn import(dir: &Path, bundle: &[u8]) -> Result<()> {
    let mut file = tempfile::NamedTempFile::new()?;
    file.write_all(bundle)?;
    file.flush()?;
    let path = file
        .path()
        .to_str()
        .context("Temporary path is not UTF-8")?;
    let heads = git::run(Some(dir), &["bundle", "list-heads", path])?;
    let reference = heads
        .lines()
        .filter_map(|line| line.split_once(' ').map(|(_, name)| name))
        .find(|name| name.starts_with("refs/heads/"))
        .context("The bundle holds no branch")?;
    git::run(
        Some(dir),
        &[
            "-c",
            "fetch.fsckObjects=true",
            "fetch",
            "--no-tags",
            path,
            &format!("+{reference}:{INCOMING}"),
        ],
    )?;
    integrate(dir, INCOMING)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn add(dir: &Path, path: &str, content: &str) {
        let head = git::run(Some(dir), &["rev-parse", "HEAD"]).unwrap();
        let id = write_blob(dir, content.as_bytes()).unwrap();
        git::run(Some(dir), &["read-tree", &head]).unwrap();
        let entry = format!("100644,{id},{path}");
        git::run(Some(dir), &["update-index", "--add", "--cacheinfo", &entry]).unwrap();
        let tree = git::run(Some(dir), &["write-tree"]).unwrap();
        let commit = commit_tree(dir, &tree, &[&head], "add").unwrap();
        git::run(Some(dir), &["update-ref", "HEAD", &commit]).unwrap();
    }

    #[test]
    fn a_repository_with_only_a_readme_can_become_the_library() {
        let tmp = tempfile::tempdir().unwrap();
        let manifest: LibraryManifest =
            serde_json::from_str(r#"{"version":1,"id":"fd4471cc-9945-45da-8a8e-550cc8ba79d8"}"#)
                .unwrap();
        let (library, repo) = (tmp.path().join("library"), tmp.path().join("repo"));
        init(&library, &manifest).unwrap();
        init(&repo, &manifest).unwrap();
        // A repository that never held a library has a README and no manifest.
        git::run(Some(&repo), &["read-tree", "--empty"]).unwrap();
        let id = write_blob(&repo, b"hello").unwrap();
        let entry = format!("100644,{id},README.md");
        git::run(
            Some(&repo),
            &["update-index", "--add", "--cacheinfo", &entry],
        )
        .unwrap();
        let readme = git::run(Some(&repo), &["write-tree"]).unwrap();
        let commit = commit_tree(&repo, &readme, &[], "Initial commit").unwrap();
        git::run(Some(&repo), &["update-ref", "HEAD", &commit]).unwrap();

        import(&library, &export(&repo).unwrap()).unwrap();

        let paths = tree(&library, "HEAD", None).unwrap();
        assert!(paths.contains_key("README.md") && paths.contains_key(MANIFEST));
    }

    #[test]
    fn files_the_library_does_not_own_travel_with_it_unread() {
        let tmp = tempfile::tempdir().unwrap();
        let manifest: LibraryManifest =
            serde_json::from_str(r#"{"version":1,"id":"fd4471cc-9945-45da-8a8e-550cc8ba79d8"}"#)
                .unwrap();
        let (one, two) = (tmp.path().join("one"), tmp.path().join("two"));
        init(&one, &manifest).unwrap();
        import_into_new(&one, &two);
        add(&one, "README.md", "hello");
        add(&one, ".github/workflows/ci.yml", "on: push");
        add(&two, "profiles/p/AGENTS.md", "rules");

        import(&two, &export(&one).unwrap()).unwrap();

        let paths = tree(&two, "HEAD", None).unwrap();
        for path in [
            "README.md",
            ".github/workflows/ci.yml",
            "profiles/p/AGENTS.md",
        ] {
            assert!(paths.contains_key(path), "{path} was lost");
        }
    }

    fn import_into_new(from: &Path, to: &Path) {
        let target = to.to_str().unwrap();
        let source = from.to_str().unwrap();
        git::run(None, &["clone", "-q", "--no-checkout", source, target]).unwrap();
    }
}
