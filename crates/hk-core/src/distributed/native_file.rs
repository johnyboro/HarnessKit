use anyhow::{Context, Result, ensure};
use serde::Serialize;
use std::fs;
use std::io::{ErrorKind, Read, Write};
use std::path::Path;

pub(super) const MAX_BYTES: usize = 1024 * 1024;

pub(super) fn read_regular(path: &Path) -> Result<Option<String>> {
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
        .take((MAX_BYTES + 1) as u64)
        .read_to_string(&mut contents)
        .context("Could not read the file as UTF-8")?;
    ensure!(contents.len() <= MAX_BYTES, "File is too large");
    Ok(Some(contents))
}

pub(super) fn replace(path: &Path, original: Option<&str>, contents: &str) -> Result<()> {
    let parent = path.parent().context("Missing native file parent")?;
    let mut pending = tempfile::NamedTempFile::new_in(parent)?;
    pending.write_all(contents.as_bytes())?;
    if original.is_some() {
        pending
            .as_file()
            .set_permissions(fs::symlink_metadata(path)?.permissions())?;
    }
    pending.as_file().sync_all()?;
    ensure!(
        read_regular(path)?.as_deref() == original,
        "Native file changed during deployment; retry"
    );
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
