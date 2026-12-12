//! Project exactly one authorized remote MCP entry of `mcp_config.json`. The
//! native file remains local, including every other server. A server is only
//! shared as `{"serverUrl": ...}`: one with headers, an environment or a command
//! is refused, so its credentials are never read or replaced.

use super::json_mcp::{self, NativeFile, Remote};
use super::native_file::{MAX_BYTES, read_regular};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::Path;

const FILE: &str = "mcp_config.json";

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct RemoteServer {
    #[serde(rename = "serverUrl")]
    server_url: String,
}

impl Remote for RemoteServer {
    const CONFIG: &'static str = "Antigravity";
    const KEYS: &'static [&'static str] = &["serverUrl"];

    fn read(value: Value) -> Result<Self> {
        let server: Self = serde_json::from_value(value).map_err(|_| {
            anyhow::anyhow!("Only remote MCP entries without headers or environment are supported")
        })?;
        super::remote_mcp::validate_url(&server.server_url)?;
        Ok(server)
    }
}

pub(super) fn normalize(text: &str, name: &str) -> Result<String> {
    json_mcp::normalize::<RemoteServer>(text, name)
}

pub(super) struct NativeMcp {
    file: NativeFile<RemoteServer>,
    pub(super) content: Option<String>,
}

impl NativeMcp {
    pub(super) fn read(root: &Path, name: &str) -> Result<Self> {
        let file = NativeFile::read(root.join(FILE), name, MAX_BYTES, None)?;
        // Antigravity reads the pre-2.0 file only while the shared one is
        // missing, so creating the shared one would hide that file's servers.
        ensure!(
            file.exists()
                || read_regular(&root.with_file_name("antigravity").join(FILE))?.is_none(),
            "Only a pre-2.0 mcp_config.json exists; move it into the shared config first"
        );
        Ok(Self {
            content: file.content.clone(),
            file,
        })
    }

    pub(super) fn deploy(self, name: &str, text: &str) -> Result<()> {
        self.file.deploy(name, text)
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

    #[test]
    fn deploying_keeps_every_other_key_of_the_file() {
        let root = tempfile::tempdir().unwrap();
        let native =
            "{\n  \"mcpServers\": {\"local\": {\"headers\": {\"A\": \"t\"}}},\n  \"other\": 1\n}\n";
        std::fs::write(root.path().join(FILE), native).unwrap();
        let shared = normalize(
            &format!(r#"{{"mcpServers":{{"research":{SERVER}}}}}"#),
            "research",
        )
        .unwrap();
        NativeMcp::read(root.path(), "research")
            .unwrap()
            .deploy("research", &shared)
            .unwrap();
        let written = std::fs::read_to_string(root.path().join(FILE)).unwrap();
        assert!(written.contains("\"other\": 1") && written.contains("\"A\": \"t\""));
    }
}
