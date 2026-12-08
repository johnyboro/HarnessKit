//! A single Codex remote MCP entry in native TOML. Never project the whole
//! config or redistribute local command, header, or credential settings.

use super::native_file::{read_regular, replace};
use super::remote_mcp::validate_url;
use anyhow::{Context, Result, ensure};
use std::path::{Path, PathBuf};
use toml_edit::{DocumentMut, Item, Table, TableLike, Value};

const SERVERS: &str = "mcp_servers";

fn parse(text: &str) -> Result<DocumentMut> {
    text.parse()
        .map_err(|_| anyhow::anyhow!("Invalid Codex MCP TOML"))
}

fn servers(doc: &DocumentMut) -> Result<Option<&dyn TableLike>> {
    doc.get(SERVERS)
        .map(|item| {
            item.as_table_like()
                .context("Codex mcp_servers must be a table")
        })
        .transpose()
}

fn endpoint(entry: &Item) -> Result<&str> {
    let table = entry
        .as_table_like()
        .context("Codex MCP entry must be a table")?;
    let url = table
        .get("url")
        .and_then(Item::as_str)
        .filter(|_| table.len() == 1)
        .context("Only a credential-free Codex MCP URL can be tracked")?;
    validate_url(url)?;
    Ok(url)
}

fn decode_fragment<'a>(doc: &'a DocumentMut, name: &str) -> Result<&'a str> {
    let servers = servers(doc)?.context("Missing mcp_servers table")?;
    ensure!(
        doc.len() == 1 && servers.len() == 1,
        "MCP fragment must contain only the selected entry"
    );
    endpoint(
        servers
            .get(name)
            .context("MCP fragment is missing the selected entry")?,
    )
}

fn fragment(name: &str, url: &str) -> String {
    let mut doc = DocumentMut::new();
    doc[SERVERS][name]["url"] = toml_edit::value(url);
    doc.to_string()
}

pub(super) fn normalize(text: &str, name: &str) -> Result<String> {
    Ok(fragment(name, decode_fragment(&parse(text)?, name)?))
}

pub(super) struct NativeMcp {
    path: PathBuf,
    original: Option<String>,
    pub(super) content: Option<String>,
}

impl NativeMcp {
    pub(super) fn read(root: &Path, name: &str) -> Result<Self> {
        let path = root.join("config.toml");
        let original = read_regular(&path)?;
        let doc = parse(original.as_deref().unwrap_or_default())?;
        let content = servers(&doc)?
            .and_then(|servers| servers.get(name))
            .map(|entry| endpoint(entry).map(|url| fragment(name, url)))
            .transpose()?;
        Ok(Self {
            path,
            original,
            content,
        })
    }

    pub(super) fn deploy(self, name: &str, text: &str) -> Result<()> {
        let incoming = parse(text)?;
        let url = decode_fragment(&incoming, name)?;
        let mut doc = parse(self.original.as_deref().unwrap_or_default())?;
        if !doc.contains_key(SERVERS) {
            doc[SERVERS] = Item::Table(Table::new());
        }
        let servers = doc[SERVERS]
            .as_table_like_mut()
            .context("Codex mcp_servers must be a table")?;
        if let Some(entry) = servers.get_mut(name) {
            endpoint(entry)?;
            let url_item = entry
                .as_table_like_mut()
                .and_then(|entry| entry.get_mut("url"))
                .context("Expected an existing MCP URL")?;
            let mut value = Value::from(url);
            if let Some(old) = url_item.as_value() {
                *value.decor_mut() = old.decor().clone();
            }
            *url_item = Item::Value(value);
        } else {
            let mut entry = Table::new();
            entry["url"] = toml_edit::value(url);
            servers.insert(name, Item::Table(entry));
        }
        let rendered = doc.to_string();
        let validated = parse(&rendered)?;
        ensure!(
            super::codex_mcp::servers(&validated)?
                .and_then(|servers| servers.get(name))
                .map(endpoint)
                .transpose()?
                == Some(url),
            "MCP URL was not written"
        );
        replace(&self.path, self.original.as_deref(), &rendered)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_command_headers_credentials_and_unrelated_settings() {
        for value in [
            "url = 'https://mcp.example.test/api'\nhttp_headers = { Authorization = 'secret' }\n",
            "url = 'https://mcp.example.test/api'\nbearer_token_env_var = 'TOKEN'\n",
            "command = 'tool'\n",
            "url = 'https://mcp.example.test/api?token=secret'\n",
        ] {
            assert!(normalize(&format!("[mcp_servers.test]\n{value}"), "test").is_err());
        }
        assert!(normalize("approval_policy = 'never'\n[mcp_servers.test]\nurl = 'https://mcp.example.test/api'\n", "test").is_err());
    }
}
