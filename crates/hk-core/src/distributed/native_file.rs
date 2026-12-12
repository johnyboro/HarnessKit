use anyhow::{Context, Result, ensure};
use serde::Serialize;
use std::fs;
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};

pub(super) const MAX_BYTES: usize = 1024 * 1024;

/// The native file changed between reading it and replacing it.
#[derive(Debug)]
pub(super) struct Changed;

impl std::fmt::Display for Changed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Native file changed during deployment; retry")
    }
}

impl std::error::Error for Changed {}

pub(super) fn read_regular(path: &Path) -> Result<Option<String>> {
    read_regular_max(path, MAX_BYTES)
}

pub(super) fn read_regular_max(path: &Path, max: usize) -> Result<Option<String>> {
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
    crate::skill_package::open_regular(path)?
        .take((max + 1) as u64)
        .read_to_string(&mut contents)
        .context("Could not read the file as UTF-8")?;
    ensure!(contents.len() <= max, "File is too large");
    Ok(Some(contents))
}

pub(super) fn replace(path: &Path, original: Option<&str>, contents: &str) -> Result<()> {
    replace_max(path, original, contents, MAX_BYTES)
}

/// Replace atomically through an owner-only temporary file beside the target,
/// which is removed again if anything fails before it is moved into place.
pub(super) fn replace_max(
    path: &Path,
    original: Option<&str>,
    contents: &str,
    max: usize,
) -> Result<()> {
    let parent = path.parent().context("Missing native file parent")?;
    let mut pending = tempfile::NamedTempFile::new_in(parent)?;
    pending.write_all(contents.as_bytes())?;
    if original.is_some() {
        pending
            .as_file()
            .set_permissions(fs::symlink_metadata(path)?.permissions())?;
    }
    pending.as_file().sync_all()?;
    if read_regular_max(path, max)?.as_deref() != original {
        return Err(Changed.into());
    }
    if original.is_some() {
        pending.persist(path)?;
    } else {
        pending.persist_noclobber(path)?;
    }
    Ok(())
}

/// Write `state` unless the file already holds exactly that, which spares an
/// fsync on every idle background cycle.
pub(super) fn save_state_if_changed(path: &Path, state: &impl Serialize) -> Result<()> {
    if fs::read(path)
        .is_ok_and(|current| current == serde_json::to_vec_pretty(state).unwrap_or_default())
    {
        return Ok(());
    }
    save_state(path, state)
}

/// Write a private copy of `contents` into `dir` under a name that never
/// collides: a timestamp plus a counter, created exclusively with mode 0600.
pub(super) fn write_private_copy(dir: &Path, stem: &str, contents: &str) -> Result<PathBuf> {
    fs::create_dir_all(dir)?;
    let stamp = chrono::Utc::now().format("%Y%m%dT%H%M%S%3fZ");
    for counter in 0..1000 {
        let path = dir.join(format!("{stem}.{stamp}.{counter}.bak"));
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        match options.open(&path) {
            Ok(mut file) => {
                file.write_all(contents.as_bytes())?;
                file.sync_all()?;
                return Ok(path);
            }
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error.into()),
        }
    }
    anyhow::bail!("Could not choose a unique backup name")
}

pub(super) fn save_state(path: &Path, state: &impl Serialize) -> Result<()> {
    let mut pending =
        tempfile::NamedTempFile::new_in(path.parent().context("Missing state directory")?)?;
    serde_json::to_writer_pretty(&mut pending, state)?;
    pending.as_file().sync_all()?;
    pending.persist(path)?;
    Ok(())
}

pub(super) fn validate_portable_slug(name: &str, max_len: usize) -> Result<()> {
    ensure!(
        !name.is_empty()
            && name.len() <= max_len
            && name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_')),
        "Expected a name using letters, numbers, dashes, or underscores"
    );
    let upper = name.to_ascii_uppercase();
    let reserved = ["CON", "PRN", "AUX", "NUL"].contains(&upper.as_str())
        || ["COM", "LPT"].iter().any(|prefix| {
            upper
                .strip_prefix(prefix)
                .is_some_and(|suffix| suffix.len() == 1 && suffix.as_bytes()[0].is_ascii_digit())
        });
    ensure!(!reserved, "Reserved native filename");
    Ok(())
}
