//! Look for a newer release of this program on GitHub and install it.

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

/// Where releases come from unless a person says otherwise.
pub const DEFAULT_REPO: &str = "johnyboro/HarnessKit";

/// The file name of this platform's build in a release.
fn asset_name() -> Result<&'static str> {
    Ok(match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => "hk-linux-x64",
        ("linux", "aarch64") => "hk-linux-arm64",
        ("macos", "x86_64") => "hk-macos-x64",
        ("macos", "aarch64") => "hk-macos-arm64",
        ("windows", "x86_64") => "hk-windows-x64.exe",
        (os, arch) => bail!("No build is published for {os} on {arch}"),
    })
}

#[derive(Default, Deserialize, Serialize)]
struct Settings {
    repo: Option<String>,
}

fn settings_path(data_dir: &Path) -> PathBuf {
    data_dir.join("update.json")
}

pub fn valid_repo(repo: &str) -> bool {
    let mut parts = repo.split('/');
    let part = |p: Option<&str>| {
        p.is_some_and(|p| {
            !p.is_empty()
                && !p.starts_with('.')
                && p.chars().all(|c| c.is_alphanumeric() || "-_.".contains(c))
        })
    };
    part(parts.next()) && part(parts.next()) && parts.next().is_none()
}

/// `owner/name`, from `HK_UPDATE_REPO`, then the saved choice, then the default.
pub fn source(data_dir: &Path) -> String {
    std::env::var("HK_UPDATE_REPO")
        .ok()
        .filter(|repo| valid_repo(repo))
        .or_else(|| {
            let saved = std::fs::read(settings_path(data_dir)).ok()?;
            serde_json::from_slice::<Settings>(&saved).ok()?.repo
        })
        .filter(|repo| valid_repo(repo))
        .unwrap_or_else(|| DEFAULT_REPO.to_owned())
}

/// Go back to the default source.
pub fn clear_source(data_dir: &Path) {
    let _ = std::fs::remove_file(settings_path(data_dir));
}

pub fn save_source(data_dir: &Path, repo: &str) -> Result<()> {
    std::fs::create_dir_all(data_dir)?;
    let saved = Settings {
        repo: Some(repo.to_owned()),
    };
    std::fs::write(settings_path(data_dir), serde_json::to_vec_pretty(&saved)?)?;
    Ok(())
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    #[serde(default)]
    body: Option<String>,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    url: String,
    /// `sha256:<hex>`, when GitHub reports one.
    digest: Option<String>,
}

fn client() -> Result<reqwest::blocking::Client> {
    Ok(reqwest::blocking::Client::builder()
        .user_agent("harnesskit-update")
        .timeout(std::time::Duration::from_secs(300))
        .build()?)
}

/// A token lets a private repository be used.
fn token() -> Option<String> {
    ["GH_TOKEN", "GITHUB_TOKEN"]
        .iter()
        .find_map(|name| std::env::var(name).ok().filter(|t| !t.is_empty()))
}

fn get(
    client: &reqwest::blocking::Client,
    url: &str,
    accept: &str,
) -> Result<reqwest::blocking::Response> {
    let mut request = client.get(url).header("Accept", accept);
    if let Some(token) = token() {
        request = request.bearer_auth(token);
    }
    let response = request
        .send()
        .with_context(|| format!("Could not reach {url}"))?;
    ensure!(
        response.status().is_success(),
        "{url} answered {}{}",
        response.status(),
        if response.status() == reqwest::StatusCode::NOT_FOUND {
            " (no release there, or a private repository: set GH_TOKEN)"
        } else {
            ""
        }
    );
    Ok(response)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// What a repository's newest release offers this machine.
#[derive(Debug, Serialize)]
pub struct Check {
    pub repo: String,
    pub tag: String,
    pub notes: String,
    /// Whether it differs from the program that is running.
    pub available: bool,
    #[serde(skip)]
    asset: Option<(String, Option<String>)>,
}

/// Look at the newest release of `repo`.
pub fn check(repo: &str) -> Result<Check> {
    ensure!(valid_repo(repo), "Use the form owner/name, not {repo:?}");
    let release: Release = get(
        &client()?,
        &format!("https://api.github.com/repos/{repo}/releases/latest"),
        "application/vnd.github+json",
    )?
    .json()?;
    let wanted = asset_name()?;
    let asset = release
        .assets
        .iter()
        .find(|asset| asset.name == wanted)
        .with_context(|| format!("{} has no {wanted} file", release.tag_name))?;
    let digest = asset
        .digest
        .as_deref()
        .and_then(|d| d.strip_prefix("sha256:"))
        .map(str::to_owned);
    let exe = std::env::current_exe()?.canonicalize()?;
    let current = hex(&Sha256::digest(std::fs::read(&exe)?));
    Ok(Check {
        repo: repo.to_owned(),
        tag: release.tag_name,
        notes: release.body.unwrap_or_default(),
        available: digest.as_deref() != Some(current.as_str()),
        asset: Some((asset.url.clone(), digest)),
    })
}

/// Replace the running program with the release `found` describes. The new
/// one is used after a restart.
pub fn install(found: &Check) -> Result<()> {
    let (url, digest) = found.asset.as_ref().context("Nothing to install")?;
    let bytes = get(&client()?, url, "application/octet-stream")?.bytes()?;
    if let Some(expected) = digest {
        ensure!(
            &hex(&Sha256::digest(&bytes)) == expected,
            "The download does not match its checksum; nothing was changed"
        );
    }
    let exe = std::env::current_exe()?.canonicalize()?;
    let staged = exe.with_extension("new");
    std::fs::write(&staged, &bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755))?;
    }
    // A running program can't be overwritten on Windows, but it can be renamed.
    #[cfg(windows)]
    std::fs::rename(&exe, exe.with_extension("old"))?;
    std::fs::rename(&staged, &exe)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repo_names() {
        assert!(valid_repo("johnyboro/HarnessKit"));
        assert!(valid_repo("a-b/c_d.e"));
        for bad in ["", "one", "a/b/c", "a/", "/b", "a b/c", "a/b?x=1", "../x"] {
            assert!(!valid_repo(bad), "{bad}");
        }
    }

    #[test]
    fn chosen_source_is_remembered() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(source(dir.path()), DEFAULT_REPO);
        save_source(dir.path(), "me/fork").unwrap();
        assert_eq!(source(dir.path()), "me/fork");
    }
}
