use super::{Harness, antigravity_mcp, claude_mcp, codex_mcp, hermes_mcp, opencode_mcp};
use anyhow::{Result, ensure};
use std::path::Path;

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
    ensure!(
        !crate::auditor::rules::contains_literal_secret(endpoint),
        "MCP endpoint appears to contain a plaintext secret"
    );
    Ok(())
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
    pub(super) fn read(harness: Harness, root: &Path, name: &str) -> Result<Self> {
        match harness {
            Harness::Claude => Ok(Self::Claude(claude_mcp::NativeMcp::read(root, name)?)),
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
