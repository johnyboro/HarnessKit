//! `hk update`: replace this binary with the newest GitHub release.

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

/// Where releases come from unless a person says otherwise.
const DEFAULT_REPO: &str = "johnyboro/HarnessKit";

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

fn valid_repo(repo: &str) -> bool {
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

fn save_source(data_dir: &Path, repo: &str) -> Result<()> {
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

pub fn run(data_dir: &Path, check: bool, repo: Option<String>, save: bool) -> Result<()> {
    if let Some(repo) = &repo {
        ensure!(valid_repo(repo), "Use the form owner/name, not {repo:?}");
    }
    if save {
        let repo = repo.as_deref().context("--save needs --repo owner/name")?;
        save_source(data_dir, repo)?;
        println!("Updates will come from {repo}");
    }
    let repo = repo.unwrap_or_else(|| source(data_dir));
    println!("Looking for the newest release of {repo}…");
    let client = client()?;
    let release: Release = get(
        &client,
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

    let exe = std::env::current_exe()?.canonicalize()?;
    let current = hex(&Sha256::digest(std::fs::read(&exe)?));
    let digest = asset
        .digest
        .as_deref()
        .and_then(|d| d.strip_prefix("sha256:"))
        .map(str::to_owned);
    if digest.as_deref() == Some(current.as_str()) {
        println!("Already on {}.", release.tag_name);
        return Ok(());
    }
    if check {
        println!(
            "{} is available. Run `hk update` to install it.",
            release.tag_name
        );
        return Ok(());
    }

    println!("Downloading {} ({wanted})…", release.tag_name);
    let bytes = get(&client, &asset.url, "application/octet-stream")?.bytes()?;
    let got = hex(&Sha256::digest(&bytes));
    match digest {
        Some(expected) => ensure!(
            got == expected,
            "The download does not match its checksum; nothing was changed"
        ),
        None => println!("This release lists no checksum, so the download could not be verified."),
    }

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
    println!(
        "Updated {} to {}. Restart `hk serve` (or its service) to use it.",
        exe.display(),
        release.tag_name
    );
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
