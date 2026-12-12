//! Project exactly one authorized remote MCP entry of Claude Code. The native
//! file (`~/.claude.json`) also holds OAuth data, the user id and per-project
//! history. Only the top-level `mcpServers.<name>` entry is ever read or
//! written, and a deployment edits just that entry in place, so every other
//! byte of the file survives.

use super::json_mcp::{self, NativeFile, Remote};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::PathBuf;

/// Claude Code keeps per-project history here, so it grows far beyond the
/// usual limit; only this file is allowed to be this large.
const MAX_BYTES: usize = 32 * 1024 * 1024;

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

impl Remote for RemoteServer {
    const CONFIG: &'static str = "Claude Code";
    const KEYS: &'static [&'static str] = &["type", "url"];

    fn read(value: Value) -> Result<Self> {
        let server: Self = serde_json::from_value(value).map_err(|_| {
            anyhow::anyhow!("Only credential-free remote MCP entries (type and url) are supported")
        })?;
        super::remote_mcp::validate_url(&server.url)?;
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
    /// `path` is the `.claude.json` that belongs to the selected root, and
    /// `backups` is HarnessKit's private folder for a one-time copy of it.
    pub(super) fn read(path: PathBuf, name: &str, backups: PathBuf) -> Result<Self> {
        let file = NativeFile::read(path, name, MAX_BYTES, Some(backups))?;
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

    fn read(file: &std::path::Path, home: &std::path::Path, name: &str) -> Result<NativeMcp> {
        NativeMcp::read(file.to_owned(), name, home.join("backups"))
    }

    #[test]
    fn deployment_changes_only_the_selected_entry_in_place() {
        let home = tempfile::tempdir().unwrap();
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
        let config = read(&native, home.path(), "research").unwrap();
        assert!(config.content.is_none());
        let fragment = normalize(&fragment(SERVER), "research").unwrap();
        config.deploy("research", &fragment).unwrap();
        let text = std::fs::read_to_string(&native).unwrap();
        for part in kept {
            assert!(text.contains(part), "{part}");
        }
        let read = read(&native, home.path(), "research").unwrap();
        assert_eq!(read.content.as_deref(), Some(fragment.as_str()));
        // A local server with a command or environment is never projected.
        assert!(super::NativeMcp::read(native, "local", home.path().join("b")).is_err());
    }

    #[test]
    fn a_new_file_gets_only_the_entry() {
        let home = tempfile::tempdir().unwrap();
        let file = home.path().join("work/.claude.json");
        std::fs::create_dir(home.path().join("work")).unwrap();
        let fragment = normalize(&fragment(SERVER), "research").unwrap();
        read(&file, home.path(), "research")
            .unwrap()
            .deploy("research", &fragment)
            .unwrap();
        let created = std::fs::read_to_string(&file).unwrap();
        assert_eq!(
            json_mcp_tree(&created),
            json_mcp_tree(&fragment),
            "{created}"
        );
        // No backup of a file that did not exist, and no temporary leftovers.
        assert!(!home.path().join("backups").exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&file).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        assert_eq!(
            std::fs::read_dir(home.path().join("work")).unwrap().count(),
            1
        );
    }

    fn json_mcp_tree(text: &str) -> Value {
        serde_json::from_str(text).unwrap()
    }

    #[test]
    fn the_first_edit_keeps_one_private_copy_and_other_text_survives_a_race() {
        let home = tempfile::tempdir().unwrap();
        let native = home.path().join(".claude.json");
        std::fs::write(&native, r#"{"userID": "abc"}"#).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&native, std::fs::Permissions::from_mode(0o640)).unwrap();
        }
        let fragment = normalize(&fragment(SERVER), "research").unwrap();
        let config = read(&native, home.path(), "research").unwrap();
        // Claude Code rewrites the file after HarnessKit read it.
        std::fs::write(&native, r#"{"userID": "abc", "numStartups": 7}"#).unwrap();
        config.deploy("research", &fragment).unwrap();
        let text = std::fs::read_to_string(&native).unwrap();
        assert!(text.contains("\"numStartups\": 7") && text.contains("research"));

        let backups: Vec<_> = std::fs::read_dir(home.path().join("backups"))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(backups.len(), 1);
        assert_eq!(
            std::fs::read_to_string(backups[0].path()).unwrap(),
            r#"{"userID": "abc"}"#
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode();
            assert_eq!(mode(&backups[0].path()) & 0o777, 0o600);
            assert_eq!(mode(&native) & 0o777, 0o640, "the file's own mode is kept");
        }
        // The second edit in this process does not add another copy.
        read(&native, home.path(), "research")
            .unwrap()
            .deploy("research", &fragment)
            .unwrap();
        assert_eq!(
            std::fs::read_dir(home.path().join("backups"))
                .unwrap()
                .count(),
            1
        );
        // Nothing was left beside the file.
        assert_eq!(std::fs::read_dir(home.path()).unwrap().count(), 2);
    }

    #[test]
    fn the_native_file_follows_the_root_selector_not_the_folder_name() {
        // `documents.rs` passes a path chosen from the selector; a root that is
        // itself named `.claude` keeps its own file inside it.
        let home = tempfile::tempdir().unwrap();
        let project = home.path().join("proj/.claude");
        std::fs::create_dir_all(&project).unwrap();
        let fragment = normalize(&fragment(SERVER), "research").unwrap();
        read(&project.join(".claude.json"), home.path(), "research")
            .unwrap()
            .deploy("research", &fragment)
            .unwrap();
        assert!(project.join(".claude.json").is_file());
        assert!(!home.path().join("proj/.claude.json").exists());
    }

    #[test]
    fn a_file_larger_than_the_usual_limit_is_still_edited() {
        let home = tempfile::tempdir().unwrap();
        let native = home.path().join(".claude.json");
        let history = "x".repeat(2 * 1024 * 1024);
        std::fs::write(&native, format!(r#"{{"history": "{history}"}}"#)).unwrap();
        let fragment = normalize(&fragment(SERVER), "research").unwrap();
        read(&native, home.path(), "research")
            .unwrap()
            .deploy("research", &fragment)
            .unwrap();
        assert!(std::fs::read_to_string(&native).unwrap().contains(&history));
    }
}
