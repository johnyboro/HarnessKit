use super::{Harness, antigravity_mcp, claude_mcp, codex_mcp, hermes_mcp, opencode_mcp};
use anyhow::{Result, ensure};
use std::path::{Path, PathBuf};

/// Where a harness's native files live besides its root folder.
pub(super) struct Locations {
    /// The `.claude.json` of the selected Claude Code root.
    pub claude_json: PathBuf,
    /// HarnessKit's private folder for one-time copies of credential files.
    pub backups: PathBuf,
}

impl Locations {
    /// Claude Code keeps `.claude.json` beside the default folder (however that
    /// folder is reached, so a symlink or a canonical root changes nothing) and
    /// inside every other root. The root selector decides, never the folder name.
    pub(super) fn new(discovered: &Path, root: &Path, selector: &str, backups: PathBuf) -> Self {
        let claude_json = match discovered.parent() {
            Some(home) if selector == "default" => home.join(".claude.json"),
            _ => root.join(".claude.json"),
        };
        Self {
            claude_json,
            backups,
        }
    }
}

pub(super) fn validate_url(endpoint: &str) -> Result<()> {
    let url = reqwest::Url::parse(endpoint).map_err(|_| anyhow::anyhow!("Invalid MCP endpoint"))?;
    ensure!(
        url.scheme() == "https"
            && url.host().is_some()
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none(),
        "MCP endpoint must be HTTPS without user information, a query, or a fragment"
    );
    // A token placed in the path (`/mcp/s/<token>/mcp`) is a credential too.
    ensure!(
        !url.path_segments()
            .is_some_and(|mut segments| segments.any(looks_like_token)),
        "MCP endpoint path appears to contain a secret token"
    );
    ensure!(
        !crate::auditor::rules::contains_literal_secret(endpoint),
        "MCP endpoint appears to contain a plaintext secret"
    );
    Ok(())
}

/// Long, high-entropy path segments: 24+ URL-safe characters mixing letters
/// and digits. Words like `streamable-http` or `v1` stay allowed.
fn looks_like_token(segment: &str) -> bool {
    segment.len() >= 24
        && segment
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        && segment.bytes().any(|b| b.is_ascii_digit())
        && segment.bytes().any(|b| b.is_ascii_alphabetic())
}

pub(super) fn normalize(harness: Harness, text: &str, name: &str) -> Result<String> {
    match harness {
        Harness::Claude => claude_mcp::normalize(text, name),
        Harness::Codex => codex_mcp::normalize(text, name),
        Harness::Opencode => opencode_mcp::normalize(text, name),
        Harness::Hermes => hermes_mcp::normalize(text, name),
        Harness::Antigravity => antigravity_mcp::normalize(text, name),
    }
}

pub(super) enum NativeMcp {
    Claude(claude_mcp::NativeMcp),
    Codex(codex_mcp::NativeMcp),
    Opencode(opencode_mcp::NativeMcp),
    Hermes(hermes_mcp::NativeMcp),
    Antigravity(antigravity_mcp::NativeMcp),
}

impl NativeMcp {
    pub(super) fn read(harness: Harness, root: &Path, name: &str, at: &Locations) -> Result<Self> {
        match harness {
            Harness::Claude => Ok(Self::Claude(claude_mcp::NativeMcp::read(
                at.claude_json.clone(),
                name,
                at.backups.clone(),
            )?)),
            Harness::Codex => Ok(Self::Codex(codex_mcp::NativeMcp::read(root, name)?)),
            Harness::Opencode => Ok(Self::Opencode(opencode_mcp::NativeMcp::read(root, name)?)),
            Harness::Hermes => Ok(Self::Hermes(hermes_mcp::NativeMcp::read(root, name)?)),
            Harness::Antigravity => Ok(Self::Antigravity(antigravity_mcp::NativeMcp::read(
                root, name,
            )?)),
        }
    }

    pub(super) fn content(&self) -> Option<String> {
        match self {
            Self::Claude(config) => config.content.clone(),
            Self::Codex(config) => config.content.clone(),
            Self::Opencode(config) => config.content.clone(),
            Self::Hermes(config) => config.content.clone(),
            Self::Antigravity(config) => config.content.clone(),
        }
    }

    pub(super) fn deploy(self, name: &str, text: &str) -> Result<()> {
        match self {
            Self::Claude(config) => config.deploy(name, text),
            Self::Codex(config) => config.deploy(name, text),
            Self::Opencode(config) => config.deploy(name, text),
            Self::Hermes(config) => config.deploy(name, text),
            Self::Antigravity(config) => config.deploy(name, text),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_claude_file_follows_the_selector() {
        let home = Path::new("/home/me");
        let at = |found: &str, root: &str, selector: &str| {
            Locations::new(Path::new(found), Path::new(root), selector, "b".into()).claude_json
        };
        // ~/.claude is a symlink to /data/claude: the default file stays in $HOME.
        assert_eq!(
            at("/home/me/.claude", "/data/claude", "default"),
            home.join(".claude.json")
        );
        // A registered root that happens to be called `.claude` keeps its own.
        assert_eq!(
            at("/proj/.claude", "/proj/.claude", "work"),
            Path::new("/proj/.claude/.claude.json")
        );
        assert_eq!(
            at("/cfg", "/cfg", "claude_config_dir"),
            Path::new("/cfg/.claude.json")
        );
    }

    #[test]
    fn tokens_in_the_path_are_refused_but_normal_paths_are_not() {
        for ok in [
            "https://vendor.test/mcp",
            "https://vendor.test/v1/sse",
            "https://vendor.test/api/v2/streamable-http-endpoint/mcp",
            "https://vendor.test/a/2024-01-01",
        ] {
            assert!(validate_url(ok).is_ok(), "{ok}");
        }
        for bad in [
            "https://vendor.test/mcp/s/a8Fk29dLq0Zp3Xv7Bn5Tm1Rc/mcp",
            "https://vendor.test/9f86d081884c7d659a2feaa0c55ad015/mcp",
            "https://vendor.test/tok_ab12cd34ef56gh78ij90kl12",
        ] {
            let error = validate_url(bad).unwrap_err().to_string();
            assert!(error.contains("secret token"), "{bad}: {error}");
        }
    }
}
