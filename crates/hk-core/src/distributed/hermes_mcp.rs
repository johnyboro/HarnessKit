//! One remote server in Hermes's native YAML. Credentials and unrelated
//! settings are intentionally not part of the shared fragment.

use super::native_file::{read_regular, replace};
use super::remote_mcp::validate_url;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_yaml::{Mapping, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::str::FromStr;

const SERVERS: &str = "mcp_servers";

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct RemoteServer {
    url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    transport: Option<Transport>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Transport {
    Sse,
}

impl RemoteServer {
    fn read(value: Value) -> Result<Self> {
        let server: Self = serde_yaml::from_value(value).map_err(|_| {
            anyhow::anyhow!("Only credential-free Hermes remote MCP entries are supported")
        })?;
        validate_url(&server.url)?;
        Ok(server)
    }

    fn fragment(&self, name: &str) -> Result<String> {
        Ok(serde_yaml::to_string(&BTreeMap::from([(
            SERVERS,
            BTreeMap::from([(name, self)]),
        )]))?)
    }
}

fn parse(text: &str) -> Result<Mapping> {
    serde_yaml::from_str::<Value>(text)
        .map_err(|_| anyhow::anyhow!("Invalid Hermes YAML configuration"))?
        .as_mapping()
        .cloned()
        .context("Hermes configuration must be a mapping")
}

fn servers(doc: &Mapping) -> Result<Option<&Mapping>> {
    doc.get(SERVERS)
        .map(|value| {
            value
                .as_mapping()
                .context("Hermes mcp_servers must be a mapping")
        })
        .transpose()
}

fn decode_fragment(text: &str, name: &str) -> Result<RemoteServer> {
    let doc = parse(text)?;
    let servers = servers(&doc)?.context("Missing mcp_servers mapping")?;
    ensure!(
        doc.len() == 1 && servers.len() == 1,
        "MCP fragment must contain only the selected entry"
    );
    RemoteServer::read(
        servers
            .get(name)
            .cloned()
            .context("MCP fragment is missing the selected entry")?,
    )
}

pub(super) fn normalize(text: &str, name: &str) -> Result<String> {
    decode_fragment(text, name)?.fragment(name)
}

pub(super) struct NativeMcp {
    path: PathBuf,
    original: Option<String>,
    pub(super) content: Option<String>,
}

impl NativeMcp {
    pub(super) fn read(root: &Path, name: &str) -> Result<Self> {
        let path = root.join("config.yaml");
        let original = read_regular(&path)?;
        let doc = parse(original.as_deref().unwrap_or("{}"))?;
        let content = servers(&doc)?
            .and_then(|servers| servers.get(name))
            .cloned()
            .map(|value| RemoteServer::read(value)?.fragment(name))
            .transpose()?;
        Ok(Self {
            path,
            original,
            content,
        })
    }

    pub(super) fn deploy(self, name: &str, text: &str) -> Result<()> {
        let incoming = decode_fragment(text, name)?;
        let seed = self.original.as_deref().unwrap_or("{}");
        let mut expected = parse(seed)?;
        let servers = expected
            .entry(Value::from(SERVERS))
            .or_insert_with(|| Value::Mapping(Mapping::new()))
            .as_mapping_mut()
            .context("Hermes mcp_servers must be a mapping")?;
        servers.insert(Value::from(name), serde_yaml::to_value(&incoming)?);

        let yaml = yaml_edit::YamlFile::from_str(seed).map_err(|_| {
            anyhow::anyhow!("Cannot edit Hermes YAML without changing its formatting")
        })?;
        let document = yaml
            .documents()
            .next()
            .context("Missing Hermes YAML document")?;
        if document.get_mapping(SERVERS).is_none() {
            ensure!(
                document.set(SERVERS, yaml_edit::Mapping::new()),
                "Could not create mcp_servers"
            );
        }
        let servers = document
            .get_mapping(SERVERS)
            .context("Could not edit mcp_servers")?;
        let entry = yaml_edit::Mapping::new();
        entry.set("url", incoming.url.as_str());
        if let Some(enabled) = incoming.enabled {
            entry.set("enabled", enabled);
        }
        if incoming.transport.is_some() {
            entry.set("transport", "sse");
        }
        servers.set(name, entry);
        let rendered = yaml.to_string();
        ensure!(
            parse(&rendered)? == expected,
            "Refusing an MCP update that changes unrelated Hermes settings"
        );
        replace(&self.path, self.original.as_deref(), &rendered)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn preserves_hermes_comments_and_local_credentials() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("config.yaml");
        let original = "# Hermes config\nmcp_servers:\n  # My existing server\n  personal:\n    command: private-command\n    env: {TOKEN: local-only}\n";
        fs::write(&path, original).unwrap();
        let incoming =
            "mcp_servers:\n  docs:\n    url: https://mcp.example.test/api\n    enabled: true\n";
        NativeMcp::read(root.path(), "docs")
            .unwrap()
            .deploy("docs", incoming)
            .unwrap();
        let current = fs::read_to_string(path).unwrap();
        assert!(current.contains(original));
        assert!(current.contains("https://mcp.example.test/api"));
        assert!(normalize("mcp_servers:\n  docs:\n    url: https://mcp.example.test/api\n    headers: {Authorization: secret}\n", "docs").is_err());
    }
}
