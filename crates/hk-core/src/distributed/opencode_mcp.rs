//! Project exactly one manually approved remote MCP entry. A native config
//! remains local, including every other server, provider, and permission.

use super::native_file::{read_regular, replace};
use anyhow::{Context, Result, ensure};
use jsonc_parser::cst::{CstObject, CstRootNode};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct RemoteServer {
    #[serde(rename = "type")]
    kind: Transport,
    url: String,
    oauth: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    enabled: Option<bool>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Transport {
    Remote,
}

impl RemoteServer {
    fn read(value: Value) -> Result<Self> {
        let server: Self = serde_json::from_value(value).map_err(|_| {
            anyhow::anyhow!(
                "Only credential-free remote MCP entries with oauth disabled are supported"
            )
        })?;
        ensure!(!server.oauth, "MCP OAuth must remain local");
        let url = reqwest::Url::parse(&server.url)
            .map_err(|_| anyhow::anyhow!("Invalid MCP endpoint"))?;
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
            !crate::auditor::rules::contains_literal_secret(&server.url),
            "MCP endpoint appears to contain a plaintext secret"
        );
        Ok(server)
    }

    fn fragment(&self, name: &str) -> Result<String> {
        Ok(format!(
            "{}\n",
            serde_json::to_string_pretty(&json!({"mcp": {(name): self}}))?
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
        .map_err(|_| anyhow::anyhow!("Invalid OpenCode JSONC configuration"))?;
    let root = cst
        .object_value()
        .context("OpenCode configuration must be an object")?;
    unique(&root, "mcp")?;
    if let Some(property) = root.get("mcp") {
        let object = property
            .object_value()
            .context("OpenCode mcp must be an object")?;
        unique(&object, name)?;
        if let Some(property) = object.get(name) {
            let entry = property
                .object_value()
                .context("MCP entry must be an object")?;
            for key in ["type", "url", "oauth", "enabled"] {
                unique(&entry, key)?;
            }
        }
    }
    let mut value = jsonc_parser::parse_to_serde_value::<Value>(text, &Default::default())
        .map_err(|_| anyhow::anyhow!("Invalid OpenCode JSONC configuration"))?;
    let entry = value
        .get_mut("mcp")
        .and_then(Value::as_object_mut)
        .and_then(|mcp| mcp.remove(name));
    Ok((cst, entry))
}

fn decode_fragment(text: &str, name: &str) -> Result<RemoteServer> {
    let (cst, entry) = parse(text, name)?;
    let root = cst.object_value().context("Expected an object")?;
    ensure!(
        root.properties().len() == 1
            && root
                .object_value("mcp")
                .is_some_and(|mcp| mcp.properties().len() == 1),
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
        let json_path = root.join("opencode.json");
        let jsonc_path = root.join("opencode.jsonc");
        let json = read_regular(&json_path)?;
        let jsonc = read_regular(&jsonc_path)?;
        ensure!(
            json.is_none() || jsonc.is_none(),
            "Both opencode.json and opencode.jsonc exist; resolve the local config precedence first"
        );
        let (path, original) = if json.is_some() {
            (json_path, json)
        } else {
            (jsonc_path, jsonc)
        };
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
        let mcp = root.object_value_or_set("mcp");
        let value = crate::deployer::to_cst_input(&serde_json::to_value(server)?);
        if let Some(property) = mcp.get(name) {
            property.set_value(value);
        } else {
            mcp.append(name, value);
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

    #[test]
    fn refuses_credentials_exec_duplicates_and_extra_mcp_entries() {
        let server = r#"{"type":"remote","url":"https://mcp.example.test/api","oauth":false}"#;
        assert!(normalize(&format!(r#"{{"mcp":{{"research":{server}}}}}"#), "research").is_ok());
        assert!(
            normalize(
                &format!(r#"{{"mcp":{{"research":{server},"other":{server}}}}}"#),
                "research"
            )
            .is_err()
        );
        assert!(
            normalize(
                r#"{"mcp":{"research":{"type":"local","command":["test"]}}}"#,
                "research"
            )
            .is_err()
        );
        assert!(normalize(r#"{"mcp":{"research":{"type":"remote","url":"https://user:secret@example.test","oauth":false}}}"#, "research").is_err());
        assert!(normalize(r#"{"mcp":{"research":{"type":"remote","url":"https://example.test","oauth":false,"oauth":true}}}"#, "research").is_err());
    }
}
