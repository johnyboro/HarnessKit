//! Project exactly one authorized remote MCP entry of Claude Code. The native
//! file (`~/.claude.json`) also holds OAuth data, the user id and per-project
//! history. Only the top-level `mcpServers.<name>` entry is ever read or
//! written, and a deployment edits just that entry in place, so every other
//! byte of the file survives.

use super::native_file::{read_regular, replace};
use anyhow::{Context, Result, ensure};
use jsonc_parser::cst::{CstObject, CstRootNode};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const SERVERS: &str = "mcpServers";

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct RemoteServer {
    #[serde(rename = "type")]
    kind: Transport,
    url: String,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Transport {
    Http,
    Sse,
}

impl RemoteServer {
    fn read(value: Value) -> Result<Self> {
        let server: Self = serde_json::from_value(value).map_err(|_| {
            anyhow::anyhow!("Only credential-free remote MCP entries (type and url) are supported")
        })?;
        super::remote_mcp::validate_url(&server.url)?;
        Ok(server)
    }

    fn fragment(&self, name: &str) -> Result<String> {
        Ok(format!(
            "{}\n",
            serde_json::to_string_pretty(&json!({SERVERS: {(name): self}}))?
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

fn tree(text: &str) -> Result<Value> {
    jsonc_parser::parse_to_serde_value::<Value>(text, &Default::default())
        .map_err(|_| anyhow::anyhow!("Invalid Claude Code JSON configuration"))
}

fn parse(text: &str, name: &str) -> Result<(CstRootNode, Option<Value>)> {
    let cst = CstRootNode::parse(text, &Default::default())
        .map_err(|_| anyhow::anyhow!("Invalid Claude Code JSON configuration"))?;
    let root = cst
        .object_value()
        .context("Claude Code configuration must be an object")?;
    unique(&root, SERVERS)?;
    if let Some(property) = root.get(SERVERS) {
        let object = property
            .object_value()
            .context("Claude Code mcpServers must be an object")?;
        unique(&object, name)?;
        if let Some(property) = object.get(name) {
            let entry = property
                .object_value()
                .context("MCP entry must be an object")?;
            for key in ["type", "url"] {
                unique(&entry, key)?;
            }
        }
    }
    let mut value = tree(text)?;
    let entry = value
        .get_mut(SERVERS)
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
                .object_value(SERVERS)
                .is_some_and(|servers| servers.properties().len() == 1),
        "MCP fragment must contain only the selected entry"
    );
    RemoteServer::read(entry.context("MCP fragment is missing the selected entry")?)
}

pub(super) fn normalize(text: &str, name: &str) -> Result<String> {
    decode_fragment(text, name)?.fragment(name)
}

/// Claude Code keeps this file beside the default `~/.claude` folder, and
/// inside a folder chosen with `CLAUDE_CONFIG_DIR`.
fn native_path(root: &Path) -> PathBuf {
    let inside = root.join(".claude.json");
    match root.parent() {
        Some(home) if root.file_name().is_some_and(|name| name == ".claude") => {
            if inside.exists() {
                inside
            } else {
                home.join(".claude.json")
            }
        }
        _ => inside,
    }
}

/// The file without the selected entry, for proving that nothing else changed.
fn without_entry(text: &str, name: &str) -> Result<Value> {
    let mut value = tree(text)?;
    if let Some(servers) = value.get_mut(SERVERS).and_then(Value::as_object_mut) {
        servers.remove(name);
        if servers.is_empty() {
            value.as_object_mut().map(|root| root.remove(SERVERS));
        }
    }
    Ok(value)
}

pub(super) struct NativeMcp {
    path: PathBuf,
    original: Option<String>,
    pub(super) content: Option<String>,
}

impl NativeMcp {
    pub(super) fn read(root: &Path, name: &str) -> Result<Self> {
        let path = native_path(root);
        let original = read_regular(&path)?;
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
        let original = self.original.as_deref().unwrap_or("{}");
        let (cst, _) = parse(original, name)?;
        let root = cst.object_value().context("Expected an object")?;
        let servers = root.object_value_or_set(SERVERS);
        let value = crate::deployer::to_cst_input(&serde_json::to_value(server)?);
        if let Some(property) = servers.get(name) {
            property.set_value(value);
        } else {
            servers.append(name, value);
        }
        let rendered = cst.to_string();
        let (_, entry) = parse(&rendered, name)?;
        ensure!(entry.is_some(), "MCP entry was not written");
        ensure!(
            without_entry(original, name)? == without_entry(&rendered, name)?,
            "Applying this change would alter other Claude Code settings"
        );
        replace(&self.path, self.original.as_deref(), &rendered)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SERVER: &str = r#"{"type":"http","url":"https://mcp.example.test/api"}"#;

    fn fragment(server: &str) -> String {
        format!(r#"{{"mcpServers":{{"research":{server}}}}}"#)
    }

    #[test]
    fn refuses_credentials_exec_duplicates_and_extra_entries() {
        assert!(normalize(&fragment(SERVER), "research").is_ok());
        for bad in [
            format!(r#"{{"mcpServers":{{"research":{SERVER},"other":{SERVER}}}}}"#),
            fragment(r#"{"type":"stdio","command":"test"}"#),
            fragment(r#"{"type":"http","url":"https://example.test","headers":{"A":"x"}}"#),
            fragment(r#"{"type":"http","url":"https://user:secret@example.test"}"#),
            fragment(r#"{"type":"http","url":"https://example.test","url":"https://b.test"}"#),
            format!(r#"{{"mcpServers":{{"research":{SERVER}}},"oauthAccount":{{}}}}"#),
        ] {
            assert!(normalize(&bad, "research").is_err(), "{bad}");
        }
    }

    #[test]
    fn deployment_changes_only_the_selected_entry_in_place() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join(".claude");
        std::fs::create_dir(&root).unwrap();
        let native = home.path().join(".claude.json");
        let kept = [
            "\"userID\": \"abc\", // keep",
            "\"oauthAccount\": {\"emailAddress\": \"a@b.c\"}",
            "\"projects\": {\"/x\": {\"mcpServers\": {\"local\": {\"command\": \"x\"}}}}",
            "\"local\": {\"command\": \"tool\", \"env\": {\"TOKEN\": \"t\"}}",
        ];
        let original = format!(
            "{{\n  {},\n  {},\n  {},\n  \"mcpServers\": {{{}}}\n}}\n",
            kept[0], kept[1], kept[2], kept[3]
        );
        std::fs::write(&native, &original).unwrap();
        let config = NativeMcp::read(&root, "research").unwrap();
        assert!(config.content.is_none());
        let fragment = normalize(&fragment(SERVER), "research").unwrap();
        config.deploy("research", &fragment).unwrap();
        let text = std::fs::read_to_string(&native).unwrap();
        for part in kept {
            assert!(text.contains(part), "{part}");
        }
        let read = NativeMcp::read(&root, "research").unwrap();
        assert_eq!(read.content.as_deref(), Some(fragment.as_str()));
        // A local server with a command or environment is never projected.
        assert!(NativeMcp::read(&root, "local").is_err());
    }

    #[test]
    fn a_new_file_gets_only_the_entry() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join("work");
        std::fs::create_dir(&root).unwrap();
        let fragment = normalize(&fragment(SERVER), "research").unwrap();
        NativeMcp::read(&root, "research")
            .unwrap()
            .deploy("research", &fragment)
            .unwrap();
        let created = std::fs::read_to_string(root.join(".claude.json")).unwrap();
        assert_eq!(
            tree(&created).unwrap(),
            tree(&fragment).unwrap(),
            "{created}"
        );
    }

    #[test]
    fn the_native_file_is_beside_the_default_folder_and_inside_a_custom_one() {
        let home = tempfile::tempdir().unwrap();
        assert_eq!(
            native_path(&home.path().join(".claude")),
            home.path().join(".claude.json")
        );
        assert_eq!(
            native_path(&home.path().join("work")),
            home.path().join("work/.claude.json")
        );
    }
}
