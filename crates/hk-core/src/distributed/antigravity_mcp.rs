//! Project exactly one authorized remote MCP entry of `mcp_config.json`. The
//! native file remains local, including every other server. A server is only
//! shared as `{"serverUrl": ...}`: one with headers, an environment or a command
//! is refused, so its credentials are never read or replaced.

use super::native_file::{read_regular, replace};
use anyhow::{Context, Result, ensure};
use jsonc_parser::cst::{CstObject, CstRootNode};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const FILE: &str = "mcp_config.json";

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct RemoteServer {
    #[serde(rename = "serverUrl")]
    server_url: String,
}

impl RemoteServer {
    fn read(value: Value) -> Result<Self> {
        let server: Self = serde_json::from_value(value).map_err(|_| {
            anyhow::anyhow!("Only remote MCP entries without headers or environment are supported")
        })?;
        super::remote_mcp::validate_url(&server.server_url)?;
        Ok(server)
    }

    fn fragment(&self, name: &str) -> Result<String> {
        Ok(format!(
            "{}\n",
            serde_json::to_string_pretty(&json!({"mcpServers": {(name): self}}))?
        ))
    }
}

fn unique(object: &CstObject, name: &str) -> Result<()> {
    ensure!(
        object
            .properties()
            .iter()
            .filter(|property| {
                property
                    .name()
                    .and_then(|name| name.decoded_value().ok())
                    .as_deref()
                    == Some(name)
            })
            .count()
            <= 1,
        "Duplicate MCP configuration key"
    );
    Ok(())
}

fn parse(text: &str, name: &str) -> Result<(CstRootNode, Option<Value>)> {
    let cst = CstRootNode::parse(text, &Default::default())
        .map_err(|_| anyhow::anyhow!("Invalid Antigravity MCP configuration"))?;
    let root = cst
        .object_value()
        .context("Antigravity MCP configuration must be an object")?;
    unique(&root, "mcpServers")?;
    if let Some(property) = root.get("mcpServers") {
        let object = property
            .object_value()
            .context("Antigravity mcpServers must be an object")?;
        unique(&object, name)?;
        if let Some(property) = object.get(name) {
            let entry = property
                .object_value()
                .context("MCP entry must be an object")?;
            unique(&entry, "serverUrl")?;
        }
    }
    let mut value = jsonc_parser::parse_to_serde_value::<Value>(text, &Default::default())
        .map_err(|_| anyhow::anyhow!("Invalid Antigravity MCP configuration"))?;
    let entry = value
        .get_mut("mcpServers")
        .and_then(Value::as_object_mut)
        .and_then(|servers| servers.remove(name));
    Ok((cst, entry))
}

fn decode_fragment(text: &str, name: &str) -> Result<RemoteServer> {
    let (cst, entry) = parse(text, name)?;
    let root = cst.object_value().context("Expected an object")?;
    ensure!(
        root.properties().len() == 1
            && root
                .object_value("mcpServers")
                .is_some_and(|servers| servers.properties().len() == 1),
        "MCP fragment must contain only the selected entry"
    );
    RemoteServer::read(entry.context("MCP fragment is missing the selected entry")?)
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
        let path = root.join(FILE);
        let original = read_regular(&path)?;
        // Antigravity reads the pre-2.0 file only while the shared one is
        // missing, so creating the shared one would hide that file's servers.
        ensure!(
            original.is_some()
                || read_regular(&root.with_file_name("antigravity").join(FILE))?.is_none(),
            "Only a pre-2.0 mcp_config.json exists; move it into the shared config first"
        );
        let (_, entry) = parse(original.as_deref().unwrap_or("{}"), name)?;
        let content = entry
            .map(|value| RemoteServer::read(value)?.fragment(name))
            .transpose()?;
        Ok(Self {
            path,
            original,
            content,
        })
    }

    pub(super) fn deploy(self, name: &str, text: &str) -> Result<()> {
        let server = decode_fragment(text, name)?;
        let (cst, _) = parse(self.original.as_deref().unwrap_or("{}"), name)?;
        let root = cst.object_value().context("Expected an object")?;
        let servers = root.object_value_or_set("mcpServers");
        let value = crate::deployer::to_cst_input(&serde_json::to_value(server)?);
        if let Some(property) = servers.get(name) {
            property.set_value(value);
        } else {
            servers.append(name, value);
        }
        let rendered = cst.to_string();
        let (_, entry) = parse(&rendered, name)?;
        ensure!(entry.is_some(), "MCP entry was not written");
        replace(&self.path, self.original.as_deref(), &rendered)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SERVER: &str = r#"{"serverUrl":"https://mcp.example.test/api"}"#;

    #[test]
    fn refuses_credentials_exec_duplicates_and_extra_mcp_entries() {
        let entry = |server: &str| format!(r#"{{"mcpServers":{{"research":{server}}}}}"#);
        assert!(normalize(&entry(SERVER), "research").is_ok());
        for refused in [
            r#"{"serverUrl":"https://mcp.example.test","headers":{"Authorization":"Bearer t"}}"#,
            r#"{"serverUrl":"https://mcp.example.test","env":{"TOKEN":"x"}}"#,
            r#"{"command":"npx","args":["-y","srv"]}"#,
            r#"{"serverUrl":"https://user:secret@example.test"}"#,
            r#"{"serverUrl":"http://mcp.example.test"}"#,
            r#"{"serverUrl":"https://example.test","serverUrl":"https://other.test"}"#,
        ] {
            assert!(normalize(&entry(refused), "research").is_err(), "{refused}");
        }
        assert!(
            normalize(
                &format!(r#"{{"mcpServers":{{"research":{SERVER},"other":{SERVER}}}}}"#),
                "research"
            )
            .is_err()
        );
    }

    #[test]
    fn deploys_one_server_and_keeps_local_servers_and_secrets() {
        let root = tempfile::tempdir().unwrap();
        let native = r#"{
  "mcpServers": {
    "local": {"serverUrl": "https://private.test", "headers": {"Authorization": "Bearer t"}}
  }
}"#;
        std::fs::write(root.path().join(FILE), native).unwrap();
        let config = NativeMcp::read(root.path(), "research").unwrap();
        assert!(config.content.is_none());
        let shared = normalize(
            &format!(r#"{{"mcpServers":{{"research":{SERVER}}}}}"#),
            "research",
        )
        .unwrap();
        config.deploy("research", &shared).unwrap();

        let written = std::fs::read_to_string(root.path().join(FILE)).unwrap();
        assert!(written.contains("Bearer t") && written.contains("private.test"));
        assert_eq!(
            NativeMcp::read(root.path(), "research")
                .unwrap()
                .content
                .as_deref(),
            Some(shared.as_str())
        );
        // A server with headers can neither be read nor replaced.
        assert!(NativeMcp::read(root.path(), "local").is_err());
    }

    #[test]
    fn creates_the_shared_file_unless_only_a_pre_2_0_file_exists() {
        let home = tempfile::tempdir().unwrap();
        let gemini = home.path().join(".gemini");
        std::fs::create_dir_all(gemini.join("config")).unwrap();
        let shared = normalize(
            &format!(r#"{{"mcpServers":{{"research":{SERVER}}}}}"#),
            "research",
        )
        .unwrap();
        NativeMcp::read(&gemini.join("config"), "research")
            .unwrap()
            .deploy("research", &shared)
            .unwrap();
        assert!(gemini.join("config").join(FILE).is_file());

        std::fs::remove_file(gemini.join("config").join(FILE)).unwrap();
        std::fs::create_dir_all(gemini.join("antigravity")).unwrap();
        std::fs::write(gemini.join("antigravity").join(FILE), "{}").unwrap();
        assert!(NativeMcp::read(&gemini.join("config"), "research").is_err());
    }
}
