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

/// `HK_UPDATE_REPO`, when set to a usable `owner/name`. It decides where updates
/// come from and cannot be changed from the app.
pub fn source_from_environment() -> Option<String> {
    std::env::var("HK_UPDATE_REPO")
        .ok()
        .filter(|repo| valid_repo(repo))
}

/// `owner/name`, from `HK_UPDATE_REPO`, then the saved choice, then the default.
pub fn source(data_dir: &Path) -> String {
    source_from_environment()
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

/// A token lets a private repository be used. It is only ever sent to GitHub's
/// API, never to whatever other address a release points at.
fn token() -> Option<String> {
    ["GH_TOKEN", "GITHUB_TOKEN"]
        .iter()
        .find_map(|name| std::env::var(name).ok().filter(|t| !t.is_empty()))
}

const API: &str = "https://api.github.com/";

/// GitHub's API refused because too many anonymous requests were made.
#[derive(Debug)]
struct RateLimited;

impl std::fmt::Display for RateLimited {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(
            "GitHub's limit for anonymous requests is used up. Set GH_TOKEN, or try again later",
        )
    }
}

impl std::error::Error for RateLimited {}

fn get(
    client: &reqwest::blocking::Client,
    url: &str,
    accept: &str,
) -> Result<reqwest::blocking::Response> {
    let mut request = client.get(url).header("Accept", accept);
    if let Some(token) = token().filter(|_| url.starts_with(API)) {
        request = request.bearer_auth(token);
    }
    let response = request
        .send()
        .with_context(|| format!("Could not reach {url}"))?;
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    let limited = matches!(status.as_u16(), 403 | 429)
        && response
            .headers()
            .get("x-ratelimit-remaining")
            .is_some_and(|left| left == "0");
    if limited {
        return Err(RateLimited.into());
    }
    bail!(
        "{url} answered {status}{}",
        if status == reqwest::StatusCode::NOT_FOUND {
            " (no release there, or a private repository: set GH_TOKEN)"
        } else {
            ""
        }
    )
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// This program's file. After an update replaced it Linux reports the old name
/// with " (deleted)" appended.
fn running_exe() -> Result<PathBuf> {
    static EXE: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    if let Some(exe) = EXE.get() {
        return Ok(exe.clone());
    }
    let exe = std::env::current_exe()?;
    let exe = match exe
        .to_str()
        .and_then(|name| name.strip_suffix(" (deleted)"))
    {
        Some(name) => PathBuf::from(name),
        None => exe,
    };
    Ok(EXE.get_or_init(|| exe).clone())
}

/// What a repository's newest release offers this machine.
#[derive(Debug, Serialize)]
pub struct Check {
    pub repo: String,
    pub tag: String,
    pub notes: String,
    /// Whether this release is newer and its binary differs.
    pub available: bool,
    #[serde(skip)]
    asset: Option<(String, String)>,
}

/// Look at the newest release of `repo`. When GitHub's API turns an anonymous
/// caller away, the release page and the checksum file published next to the
/// program answer instead; neither is rate limited.
pub fn check(repo: &str) -> Result<Check> {
    ensure!(valid_repo(repo), "Use the form owner/name, not {repo:?}");
    match check_with_api(repo) {
        Err(error) if error.is::<RateLimited>() => check_from_release_page(repo)
            .with_context(|| format!("{error}; the release page did not help either")),
        other => other,
    }
}

// Only compare versions within the same release channel. A local build
// without a release tag follows stable versions, never arbitrary test tags.
fn newer(current: &str, candidate: &str) -> bool {
    fn test_number(tag: &str) -> Option<u64> {
        tag.strip_prefix("hk-test-")?.parse().ok()
    }
    fn version(tag: &str) -> Option<semver::Version> {
        let tag = tag.strip_prefix("hk-").unwrap_or(tag);
        semver::Version::parse(tag.strip_prefix('v').unwrap_or(tag)).ok()
    }
    if let (Some(a), Some(b)) = (test_number(current), test_number(candidate)) {
        return b > a;
    }
    match (version(current), version(candidate)) {
        (Some(a), Some(b)) => {
            (b.pre.is_empty() || !a.pre.is_empty()) && b.cmp_precedence(&a).is_gt()
        }
        _ => false,
    }
}

fn describe(repo: &str, tag: String, notes: String, url: String, digest: String) -> Result<Check> {
    let installed = option_env!("HK_RELEASE_TAG").unwrap_or(env!("CARGO_PKG_VERSION"));
    let available =
        newer(installed, &tag) && digest != hex(&Sha256::digest(std::fs::read(running_exe()?)?));
    Ok(Check {
        repo: repo.to_owned(),
        tag,
        notes,
        available,
        asset: Some((url, digest)),
    })
}

fn check_with_api(repo: &str) -> Result<Check> {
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
    // Without a checksum there is no telling a good download from a bad one.
    let digest = asset
        .digest
        .as_deref()
        .and_then(|d| d.strip_prefix("sha256:"))
        .map(str::to_owned)
        .with_context(|| format!("{} publishes no checksum for {wanted}", release.tag_name))?;
    describe(
        repo,
        release.tag_name,
        release.body.unwrap_or_default(),
        asset.url.clone(),
        digest,
    )
}

fn check_from_release_page(repo: &str) -> Result<Check> {
    let client = client()?;
    let page = get(
        &client,
        &format!("https://github.com/{repo}/releases/latest"),
        "text/html",
    )?;
    let tag = page
        .url()
        .path()
        .rsplit('/')
        .next()
        .filter(|tag| {
            !tag.is_empty()
                && tag
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        })
        .context("Could not tell which release is the newest")?
        .to_owned();
    let wanted = asset_name()?;
    let base = format!("https://github.com/{repo}/releases/download/{tag}/{wanted}");
    let sums = get(&client, &format!("{base}.sha256"), "text/plain")?.text()?;
    let digest = sums
        .split_whitespace()
        .next()
        .filter(|hash| hash.len() == 64 && hash.chars().all(|c| c.is_ascii_hexdigit()))
        .map(str::to_ascii_lowercase)
        .with_context(|| format!("{tag} publishes no checksum for {wanted}"))?;
    describe(repo, tag, String::new(), base, digest)
}

/// Only one update may write the program at a time.
static INSTALLING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

struct Installing;

impl Installing {
    fn begin() -> Result<Self> {
        ensure!(
            !INSTALLING.swap(true, std::sync::atomic::Ordering::SeqCst),
            "An update is already running"
        );
        Ok(Self)
    }
}

impl Drop for Installing {
    fn drop(&mut self) {
        INSTALLING.store(false, std::sync::atomic::Ordering::SeqCst);
    }
}

/// Replace the running program with the release `found` describes. The new
/// one is used after a restart.
pub fn install(found: &Check) -> Result<()> {
    ensure!(found.available, "No newer compatible release");
    let _only_one = Installing::begin()?;
    let (url, expected) = found.asset.as_ref().context("Nothing to install")?;
    let exe = running_exe()?.canonicalize()?;
    let dir = exe.parent().context("The program has no folder")?;
    // Fail before downloading if the folder can't be written.
    let name = exe.file_name().and_then(|n| n.to_str()).unwrap_or("hk");
    let staged = dir.join(format!(".{name}.update-{}", std::process::id()));
    let bytes = get(&client()?, url, "application/octet-stream")?.bytes()?;
    ensure!(
        &hex(&Sha256::digest(&bytes)) == expected,
        "The download does not match its checksum; nothing was changed"
    );
    let result = put(&staged, &bytes).and_then(|()| swap(&staged, &exe));
    if result.is_err() {
        let _ = std::fs::remove_file(&staged);
    }
    result
}

fn put(staged: &Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o755);
    let mut file = options
        .open(staged)
        .with_context(|| format!("Could not write {}", staged.display()))?;
    file.write_all(bytes)?;
    file.sync_all()?;
    Ok(())
}

#[cfg(not(windows))]
fn swap(staged: &Path, exe: &Path) -> Result<()> {
    std::fs::rename(staged, exe)?;
    Ok(())
}

/// A running program can't be overwritten on Windows, but it can be renamed.
#[cfg(windows)]
fn swap(staged: &Path, exe: &Path) -> Result<()> {
    let old = exe.with_extension("old");
    let _ = std::fs::remove_file(&old);
    std::fs::rename(exe, &old)?;
    if let Err(error) = std::fs::rename(staged, exe) {
        let _ = std::fs::rename(&old, exe);
        return Err(error.into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Needs the network and a release that carries a `.sha256` file:
    /// `cargo test -p hk-core -- --ignored release_page`.
    #[test]
    #[ignore]
    fn release_page_names_the_newest_release_without_the_api() {
        let found = check_from_release_page("johnyboro/HarnessKit").unwrap();
        assert!(found.tag.starts_with("hk-"));
        assert!(found.asset.is_some());
    }

    #[test]
    fn release_order() {
        assert!(!newer("1.18.0", "hk-test-27"));
        assert!(!newer("1.18.0", "hk-v1.18.0+build"));
        assert!(!newer("1.18.0", "v1.17.9"));
        assert!(!newer("1.18.0", "v1.19.0-rc.1"));
        assert!(newer("1.18.0", "hk-v1.19.0"));
        assert!(newer("hk-test-9", "hk-test-10"));
        assert!(!newer("hk-test-27", "hk-test-26"));
    }

    #[test]
    fn differing_binary_is_not_proof_of_an_upgrade() {
        let check = describe(
            "user/fork",
            "unversioned".into(),
            String::new(),
            String::new(),
            "0".repeat(64),
        )
        .unwrap();
        assert!(!check.available);
    }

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
