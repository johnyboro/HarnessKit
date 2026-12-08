use crate::skill_package::Package;
use anyhow::{Result, ensure};
use std::fs;
use std::io::ErrorKind;
use std::path::Path;

pub(super) fn live_digest(directory: &Path) -> Result<Option<String>> {
    match fs::symlink_metadata(directory) {
        Ok(_) => Ok(Some(Package::read_live(directory)?.digest())),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

pub(super) fn install(
    package: &Package,
    staging_root: &Path,
    destination: &Path,
    original: Option<&str>,
) -> Result<()> {
    ensure!(
        live_digest(destination)?.as_deref() == original,
        "Skill destination changed during review"
    );
    install_checked(package, staging_root, destination, original)
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn install_checked(
    package: &Package,
    staging_root: &Path,
    destination: &Path,
    original: Option<&str>,
) -> Result<()> {
    use rustix::fs::{CWD, RenameFlags, renameat_with};
    let staging = tempfile::Builder::new()
        .prefix(".harnesskit-skill-")
        .tempdir_in(staging_root)?;
    let payload = staging.path().join("package");
    package.write_to(&payload)?;
    ensure!(
        live_digest(destination)?.as_deref() == original,
        "Skill destination changed during staging"
    );
    if let Some(original) = original {
        renameat_with(CWD, &payload, CWD, destination, RenameFlags::EXCHANGE)?;
        // The displaced directory may have changed between the check and the
        // swap. Preserve it in that case, rather than deleting the edit.
        if !matches!(live_digest(&payload), Ok(Some(digest)) if digest == original) {
            let backup = staging.keep().join("package");
            anyhow::bail!(
                "Skill changed during deployment; the displaced version is preserved at {}",
                backup.display()
            );
        }
    } else {
        renameat_with(CWD, &payload, CWD, destination, RenameFlags::NOREPLACE)?;
    }
    Ok(())
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn install_checked(
    package: &Package,
    _staging_root: &Path,
    destination: &Path,
    original: Option<&str>,
) -> Result<()> {
    use super::native_file::{read_regular, replace};
    ensure!(
        package.files.len() == 1,
        "Atomic bundle deployment is unavailable on this platform"
    );
    let path = destination.join("SKILL.md");
    if original.is_none() {
        fs::create_dir(destination)?;
    }
    let current = read_regular(&path)?;
    if let Some(original) = original {
        ensure!(
            live_digest(destination)?.as_deref() == Some(original),
            "Skill destination changed during staging"
        );
    } else {
        ensure!(
            current.is_none(),
            "Skill destination already has a SKILL.md"
        );
    }
    replace(&path, current.as_deref(), package.markdown()?)
}
