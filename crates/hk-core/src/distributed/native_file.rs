use anyhow::{Context, Result, ensure};
use serde::Serialize;
use std::fs;
use std::io::{ErrorKind, Read, Write};
use std::path::Path;

const MAX_BYTES: usize = 1024 * 1024;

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
    fs::File::open(path)?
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

pub(super) fn save_state(path: &Path, state: &impl Serialize) -> Result<()> {
    let mut pending =
        tempfile::NamedTempFile::new_in(path.parent().context("Missing state directory")?)?;
    serde_json::to_writer_pretty(&mut pending, state)?;
    pending.as_file().sync_all()?;
    pending.persist(path)?;
    Ok(())
}
