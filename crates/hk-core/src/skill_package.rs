//! A bounded snapshot of a skill directory, independent of Git or its working tree.

use anyhow::{Context, Result, ensure};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{Read, Write};
use std::path::Path;

pub(crate) const MAX_FILES: usize = 96;
pub(crate) const MAX_BYTES: usize = 8 * 1024 * 1024;
const MARKDOWN: &str = "SKILL.md";

#[derive(Debug)]
pub(crate) struct File {
    pub bytes: Vec<u8>,
    pub executable: bool,
}

#[derive(Debug, Default)]
pub(crate) struct Package {
    pub files: BTreeMap<String, File>,
}

#[derive(Debug, Serialize)]
pub struct PackageFile {
    pub path: String,
    pub sha256: String,
    pub bytes: usize,
    pub executable: bool,
}

/// Never interpret this list as a recursive export of a repository root.
pub(crate) const ROOT_ENTRIES: &[&str] = &[
    MARKDOWN,
    "README.md",
    "LICENSE",
    "LICENSE.md",
    "references",
    "scripts",
    "assets",
    "templates",
];

pub(crate) fn allowed_path(path: &str) -> bool {
    let parts: Vec<_> = path.split('/').collect();
    if parts.len() > 8 || path.len() > 240 || !ROOT_ENTRIES.contains(&parts[0]) {
        return false;
    }
    if parts.len() == 1 {
        return matches!(path, MARKDOWN | "README.md" | "LICENSE" | "LICENSE.md");
    }
    if !matches!(parts[0], "references" | "scripts" | "assets" | "templates") {
        return false;
    }
    const EXCLUDED: &[&str] = &[
        "auth",
        "credentials",
        "secrets",
        "oauth",
        "memory",
        "memories",
        "sessions",
        "logs",
        "cache",
        "history",
        "knowledge",
        "session",
        "tokens",
    ];
    if !parts[1..].iter().all(|part| {
        let stem = part.split('.').next().unwrap_or_default();
        let lowercase = stem.to_ascii_lowercase();
        !stem.is_empty()
            && !part.ends_with('.')
            && part
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
            && !EXCLUDED.contains(&lowercase.as_str())
            && !matches!(lowercase.as_str(), "con" | "prn" | "aux" | "nul")
            && !(lowercase.len() == 4
                && (lowercase.starts_with("com") || lowercase.starts_with("lpt"))
                && lowercase.as_bytes()[3].is_ascii_digit())
    }) {
        return false;
    }
    let extension = path
        .rsplit_once('.')
        .map(|(_, extension)| extension.to_ascii_lowercase());
    extension.is_some_and(|ext| {
        matches!(
            ext.as_str(),
            "md" | "txt"
                | "csv"
                | "tsv"
                | "json"
                | "yaml"
                | "yml"
                | "toml"
                | "png"
                | "jpg"
                | "jpeg"
                | "gif"
                | "webp"
                | "svg"
                | "pdf"
                | "py"
                | "js"
                | "mjs"
                | "cjs"
                | "ts"
                | "sh"
                | "bash"
                | "ps1"
                | "bat"
                | "cmd"
                | "rb"
                | "pl"
        )
    })
}

impl Package {
    pub(crate) fn validate(&self) -> Result<()> {
        ensure!(
            self.files.len() <= MAX_FILES,
            "Skill package contains too many files"
        );
        ensure!(
            self.files
                .values()
                .map(|file| file.bytes.len())
                .sum::<usize>()
                <= MAX_BYTES,
            "Skill package exceeds the size limit"
        );
        ensure!(
            self.files
                .get(MARKDOWN)
                .is_some_and(|file| !file.executable && file.bytes.len() <= 1024 * 1024),
            "Expected a regular SKILL.md"
        );
        let mut folded = BTreeMap::new();
        for path in self.files.keys() {
            ensure!(allowed_path(path), "Unsupported skill package path: {path}");
            for (end, _) in path
                .match_indices('/')
                .chain(std::iter::once((path.len(), "")))
            {
                let part = &path[..end];
                let previous = folded.insert(part.to_ascii_lowercase(), part);
                ensure!(
                    previous.is_none_or(|previous| previous == part),
                    "Skill paths collide on a case-insensitive filesystem"
                );
            }
        }
        self.markdown()?;
        Ok(())
    }

    pub(crate) fn markdown(&self) -> Result<&str> {
        Ok(
            std::str::from_utf8(&self.files.get(MARKDOWN).context("Missing SKILL.md")?.bytes)
                .context("SKILL.md must be UTF-8")?,
        )
    }

    pub(crate) fn text_files(&self) -> impl Iterator<Item = (&str, &str)> {
        self.files.iter().filter_map(|(path, file)| {
            let text = std::str::from_utf8(&file.bytes).ok()?;
            (!text.contains('\0')).then_some((path.as_str(), text))
        })
    }

    pub(crate) fn digest(&self) -> String {
        // Keep standalone approvals and deployment records from earlier
        // versions valid. Bundles incorporate every path, byte and mode.
        if self.files.len() == 1
            && let Some(file) = self.files.get(MARKDOWN)
        {
            return format!("{:x}", Sha256::digest(&file.bytes));
        }
        let mut hash = Sha256::new();
        hash.update(b"harnesskit-skill-package-v1\0");
        for (path, file) in &self.files {
            hash.update((path.len() as u64).to_be_bytes());
            hash.update(path.as_bytes());
            hash.update([u8::from(file.executable)]);
            hash.update((file.bytes.len() as u64).to_be_bytes());
            hash.update(&file.bytes);
        }
        format!("{:x}", hash.finalize())
    }

    pub(crate) fn manifest(&self) -> Vec<PackageFile> {
        self.files
            .iter()
            .map(|(path, file)| PackageFile {
                path: path.clone(),
                sha256: format!("{:x}", Sha256::digest(&file.bytes)),
                bytes: file.bytes.len(),
                executable: file.executable,
            })
            .collect()
    }

    pub(crate) fn executable_content(&self) -> bool {
        self.files.iter().any(|(path, file)| {
            file.executable
                || path.starts_with("scripts/")
                || path.rsplit_once('.').is_some_and(|(_, ext)| {
                    matches!(
                        ext.to_ascii_lowercase().as_str(),
                        "py" | "js"
                            | "mjs"
                            | "cjs"
                            | "ts"
                            | "sh"
                            | "bash"
                            | "ps1"
                            | "bat"
                            | "cmd"
                            | "rb"
                            | "pl"
                            | "svg"
                            | "pdf"
                    )
                })
        })
    }

    pub(crate) fn read_live(directory: &Path) -> Result<Self> {
        ensure!(
            fs::symlink_metadata(directory)?.file_type().is_dir(),
            "Skill destination is not a regular directory"
        );
        let mut package = Self::default();
        let mut left = MAX_BYTES;
        let mut dirs = BTreeSet::new();
        let mut used_dirs = BTreeSet::new();
        for entry in walkdir::WalkDir::new(directory)
            .follow_links(false)
            .min_depth(1)
            .max_depth(9)
        {
            let entry = entry?;
            let relative = entry.path().strip_prefix(directory)?;
            let path = relative
                .iter()
                .map(|part| part.to_str().context("Skill path is not UTF-8"))
                .collect::<Result<Vec<_>>>()?
                .join("/");
            if entry.file_type().is_dir() {
                ensure!(
                    entry.depth() < 9 && dirs.len() < MAX_FILES * 8,
                    "Skill destination directory exceeds package limits"
                );
                dirs.insert(path);
                continue;
            }
            ensure!(
                entry.file_type().is_file() && allowed_path(&path),
                "Skill destination contains an unrelated file: {path}"
            );
            ensure!(
                package.files.len() < MAX_FILES,
                "Skill destination contains too many files"
            );
            let metadata = fs::symlink_metadata(entry.path())?;
            ensure!(
                metadata.file_type().is_file(),
                "Skill destination changed during review"
            );
            let mut bytes = Vec::new();
            open_regular(entry.path())?
                .take((left + 1) as u64)
                .read_to_end(&mut bytes)?;
            ensure!(
                bytes.len() <= left,
                "Skill destination exceeds package limits"
            );
            left -= bytes.len();
            for (end, _) in path.match_indices('/') {
                used_dirs.insert(path[..end].to_owned());
            }
            package.files.insert(
                path,
                File {
                    bytes,
                    executable: is_executable(&metadata),
                },
            );
        }
        ensure!(
            dirs == used_dirs,
            "Skill destination contains unrelated directories"
        );
        package.validate()?;
        Ok(package)
    }

    pub(crate) fn write_to(&self, directory: &Path) -> Result<()> {
        self.validate()?;
        for (path, file) in &self.files {
            let path = directory.join(path);
            fs::create_dir_all(path.parent().context("Missing package directory")?)?;
            let mut output = fs::File::create(&path)?;
            output.write_all(&file.bytes)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mode = if file.executable { 0o700 } else { 0o600 };
                output.set_permissions(fs::Permissions::from_mode(mode))?;
            }
            output.sync_all()?;
        }
        Ok(())
    }
}

pub(crate) fn open_regular(path: &Path) -> Result<fs::File> {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    let file = {
        use rustix::fs::{Mode, OFlags, open};
        fs::File::from(open(
            path,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        )?)
    };
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    let file = fs::File::open(path)?;
    ensure!(
        file.metadata()?.file_type().is_file(),
        "Expected a regular file"
    );
    Ok(file)
}

fn is_executable(metadata: &fs::Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        return metadata.permissions().mode() & 0o111 != 0;
    }
    #[cfg(not(unix))]
    {
        let _ = metadata;
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn package_policy_excludes_runtime_files_and_unsafe_paths() {
        for path in [
            ".env",
            "references/auth.json",
            "assets/.hidden.png",
            "assets/con.png",
            "references/../SKILL.md",
            "references/sessions/latest.json",
            "bin/utility.sh",
            "references/a:stream.md",
        ] {
            assert!(!allowed_path(path), "{path}");
        }
        assert!(allowed_path("references/research/checklist.md"));
        assert!(allowed_path("scripts/helper.sh"));
    }

    #[test]
    fn supporting_files_and_modes_change_the_approval_digest() {
        let mut package = Package::default();
        package.files.insert(
            "SKILL.md".into(),
            File {
                bytes: b"# Help".to_vec(),
                executable: false,
            },
        );
        let single = package.digest();
        package.files.insert(
            "scripts/hello.sh".into(),
            File {
                bytes: b"printf hello".to_vec(),
                executable: false,
            },
        );
        assert_ne!(package.digest(), single);
        assert!(package.executable_content());
        let non_executable = package.digest();
        package
            .files
            .get_mut("scripts/hello.sh")
            .unwrap()
            .executable = true;
        assert_ne!(package.digest(), non_executable);
    }
}
