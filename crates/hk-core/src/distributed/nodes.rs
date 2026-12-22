//! Registry of other HarnessKit nodes this instance can browse and control.
//!
//! A node is another `hk serve` instance. Its URL and bearer token live in an
//! owner-only file next to the rest of HarnessKit's local state and never reach
//! the browser: the web server forwards requests on the UI's behalf. This is
//! independent of the Git library; a node can be registered without one.

use crate::HkError;

type Result<T> = std::result::Result<T, HkError>;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Read as _;
use std::net::{IpAddr, Ipv6Addr};
use std::path::{Path, PathBuf};
use std::time::Duration;
use uuid::Uuid;

const FILE: &str = "nodes.json";
/// Receiver-owned, never exchanged as part of the library.
#[derive(Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RemoteAccess {
    Full,
    ReadOnly,
    Disabled,
}

impl RemoteAccess {
    pub fn load(dir: &Path) -> Self {
        match fs::read(dir.join("remote-access.json")) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or(Self::Disabled),
            // Preserve the behavior of existing servers before their first choice.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Self::Full,
            Err(_) => Self::Disabled,
        }
    }

    pub fn save(self, dir: &Path) -> anyhow::Result<()> {
        fs::create_dir_all(dir)?;
        super::native_file::save_state(&dir.join("remote-access.json"), &self)
    }
}

const MAX_NODES: usize = 64;
const MAX_RESPONSE: u64 = 64 * 1024 * 1024;

/// Commands that manage this node's own registry or identity. They are never
/// forwarded, so a node cannot be used to reach other nodes' registries.
pub const LOCAL_ONLY_COMMANDS: &[&str] = &[
    "get_remote_access",
    "set_remote_access",
    "list_nodes",
    "add_node",
    "rename_node",
    "remove_node",
    "node_status",
    "query_peer_status",
    // Updating a node's program is never done on someone else's say-so.
    "get_update_source",
    "set_update_source",
    "check_update",
    "install_update",
];

#[derive(Clone, Serialize, Deserialize)]
struct NodeRecord {
    id: Uuid,
    name: String,
    url: String,
    token: String,
}

/// What the UI may see: never the credential.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct NodeView {
    pub id: Uuid,
    pub name: String,
    pub url: String,
}

#[derive(Debug, Serialize)]
pub struct NodeStatus {
    pub id: Uuid,
    pub online: bool,
    /// Name the node reports for itself, when reachable.
    pub reported_name: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct NewNode {
    pub name: String,
    pub url: String,
    pub token: String,
}

pub struct NodeRegistry {
    path: PathBuf,
}

/// Plain HTTP is only acceptable where the transport is already private:
/// loopback, or a Tailscale address (WireGuard encrypts it). Anything else needs HTTPS.
fn private_transport(host: &str) -> bool {
    let host = host.trim_matches(['[', ']']);
    if host == "localhost" || host.ends_with(".ts.net") {
        return true;
    }
    match host.parse::<IpAddr>() {
        Ok(IpAddr::V4(ip)) => {
            ip.is_loopback() || (ip.octets()[0] == 100 && (ip.octets()[1] & 0xc0) == 64)
        }
        Ok(IpAddr::V6(ip)) => {
            ip.is_loopback() || {
                let tailscale: Ipv6Addr = "fd7a:115c:a1e0::".parse().unwrap();
                ip.segments()[..3] == tailscale.segments()[..3]
            }
        }
        Err(_) => false,
    }
}

fn normalize_url(url: &str) -> Result<reqwest::Url> {
    let mut url = reqwest::Url::parse(url.trim())
        .map_err(|_| HkError::Validation("Enter a valid node address".into()))?;
    let host = url
        .host_str()
        .ok_or_else(|| HkError::Validation("The node address has no host".into()))?
        .to_owned();
    if !(url.scheme() == "https" || (url.scheme() == "http" && private_transport(&host))) {
        return Err(HkError::Validation(
            "Use HTTPS, or HTTP over Tailscale or a loopback tunnel. Plain HTTP elsewhere would expose the access token".into(),
        ));
    }
    if !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(HkError::Validation(
            "Do not include credentials, a query or a fragment in the node address".into(),
        ));
    }
    let path = url.path().trim_end_matches('/').to_owned();
    url.set_path(&path);
    Ok(url)
}

fn valid_command(command: &str) -> bool {
    !command.is_empty()
        && command.len() <= 64
        && command
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

impl NodeRegistry {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            path: data_dir.join(FILE),
        }
    }

    fn read(&self) -> Result<Vec<NodeRecord>> {
        match fs::read_to_string(&self.path) {
            Ok(text) => serde_json::from_str(&text)
                .map_err(|_| HkError::ConfigCorrupted("The node registry is unreadable".into())),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(error) => Err(HkError::Internal(error.to_string())),
        }
    }

    fn write(&self, records: &[NodeRecord]) -> Result<()> {
        use std::io::Write;
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent).map_err(|e| HkError::Internal(e.to_string()))?;
        }
        let tmp = self.path.with_extension("json.tmp");
        let mut options = fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options
            .open(&tmp)
            .map_err(|e| HkError::Internal(e.to_string()))?;
        file.write_all(
            serde_json::to_string_pretty(records)
                .map_err(|e| HkError::Internal(e.to_string()))?
                .as_bytes(),
        )
        .and_then(|()| file.sync_all())
        .map_err(|e| HkError::Internal(e.to_string()))?;
        fs::rename(&tmp, &self.path).map_err(|e| HkError::Internal(e.to_string()))
    }

    pub fn list(&self) -> Result<Vec<NodeView>> {
        Ok(self
            .read()?
            .into_iter()
            .map(|r| NodeView {
                id: r.id,
                name: r.name,
                url: r.url,
            })
            .collect())
    }

    fn validate_name(name: &str) -> Result<String> {
        let name = name.trim().to_owned();
        if name.is_empty() || name.len() > 64 {
            return Err(HkError::Validation(
                "Give the environment a short name".into(),
            ));
        }
        Ok(name)
    }

    pub fn rename(&self, id: Uuid, name: &str) -> Result<NodeView> {
        let name = Self::validate_name(name)?;
        let mut records = self.read()?;
        if records.iter().any(|r| r.id != id && r.name == name) {
            return Err(HkError::Conflict(
                "An environment with this name already exists".into(),
            ));
        }
        let record = records
            .iter_mut()
            .find(|r| r.id == id)
            .ok_or_else(|| HkError::NotFound("Environment does not exist".into()))?;
        record.name = name.clone();
        let url = record.url.clone();
        self.write(&records)?;
        Ok(NodeView { id, name, url })
    }

    pub fn add(&self, node: NewNode) -> Result<NodeView> {
        let name = Self::validate_name(&node.name)?;
        if node.token.trim().is_empty() {
            return Err(HkError::Validation("An access token is required".into()));
        }
        let url = normalize_url(&node.url)?
            .to_string()
            .trim_end_matches('/')
            .to_owned();
        let mut records = self.read()?;
        if records.len() >= MAX_NODES {
            return Err(HkError::Validation("Too many environments".into()));
        }
        if records.iter().any(|r| r.name == name || r.url == url) {
            return Err(HkError::Conflict(
                "An environment with this name or address already exists".into(),
            ));
        }
        let record = NodeRecord {
            id: Uuid::new_v4(),
            name,
            url,
            token: node.token.trim().to_owned(),
        };
        let view = NodeView {
            id: record.id,
            name: record.name.clone(),
            url: record.url.clone(),
        };
        records.push(record);
        self.write(&records)?;
        Ok(view)
    }

    pub fn remove(&self, id: Uuid) -> Result<()> {
        let mut records = self.read()?;
        let before = records.len();
        records.retain(|r| r.id != id);
        if records.len() == before {
            return Err(HkError::NotFound("Environment does not exist".into()));
        }
        self.write(&records)
    }

    fn find(&self, id: Uuid) -> Result<NodeRecord> {
        self.read()?
            .into_iter()
            .find(|r| r.id == id)
            .ok_or_else(|| HkError::NotFound("Environment does not exist".into()))
    }

    /// Send one HarnessKit API command to a node. Returns the node's HTTP status
    /// and body unchanged so errors keep their original shape for the UI.
    pub fn forward(&self, id: Uuid, command: &str, body: Vec<u8>) -> Result<(u16, Vec<u8>)> {
        if !valid_command(command) || LOCAL_ONLY_COMMANDS.contains(&command) {
            return Err(HkError::PermissionDenied(
                "This command cannot be sent to another environment".into(),
            ));
        }
        let record = self.find(id)?;
        let url = normalize_url(&record.url)?;
        let target = format!("{}/api/{command}", url.as_str().trim_end_matches('/'));
        let timeout = if command.starts_with("install") || command.starts_with("sync") {
            Duration::from_secs(300)
        } else {
            Duration::from_secs(60)
        };
        let response = reqwest::blocking::Client::builder()
            .timeout(timeout)
            .connect_timeout(Duration::from_secs(6))
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .build()
            .map_err(|e| HkError::Network(e.without_url().to_string()))?
            .post(target)
            .bearer_auth(&record.token)
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .header("x-hk-forwarded", "1")
            .body(body)
            .send()
            .map_err(|e| {
                HkError::Network(format!(
                    "{} is unreachable: {}",
                    record.name,
                    e.without_url()
                ))
            })?;
        let status = response.status().as_u16();
        let mut out = Vec::new();
        response
            .take(MAX_RESPONSE + 1)
            .read_to_end(&mut out)
            .map_err(|e| HkError::Network(e.to_string()))?;
        if out.len() as u64 > MAX_RESPONSE {
            return Err(HkError::Network("The response was too large".into()));
        }
        Ok((status, out))
    }

    pub fn status(&self, id: Uuid) -> NodeStatus {
        let result = self
            .forward(id, "server_info", b"{}".to_vec())
            .and_then(|(status, body)| {
                if status == 401 {
                    return Err(HkError::PermissionDenied(
                        "The access token was rejected".into(),
                    ));
                }
                if status != 200 {
                    return Err(HkError::Network(format!("HTTP {status}")));
                }
                serde_json::from_slice::<serde_json::Value>(&body)
                    .map_err(|_| HkError::Network("Not a HarnessKit node".into()))
            });
        match result {
            Ok(info) => NodeStatus {
                id,
                online: true,
                reported_name: info["node_name"].as_str().map(str::to_owned),
                error: None,
            },
            Err(error) => NodeStatus {
                id,
                online: false,
                reported_name: None,
                error: Some(error.to_string()),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_http_is_limited_to_private_transports() {
        assert!(normalize_url("http://100.117.111.80:7070").is_ok());
        assert!(normalize_url("http://127.0.0.1:7070/").is_ok());
        assert!(normalize_url("http://box.tail1234.ts.net:7070").is_ok());
        assert!(normalize_url("https://example.com/hk").is_ok());
        assert!(normalize_url("http://192.168.1.5:7070").is_err());
        assert!(normalize_url("http://100.128.0.1:7070").is_err());
        assert!(normalize_url("http://example.com").is_err());
        assert!(normalize_url("https://u:p@example.com").is_err());
        assert!(normalize_url("https://example.com/?token=x").is_err());
    }

    #[test]
    fn registry_hides_tokens_and_rejects_forwarding_management_commands() {
        let dir = tempfile::tempdir().unwrap();
        let registry = NodeRegistry::new(dir.path());
        let node = registry
            .add(NewNode {
                name: "mini".into(),
                url: "http://100.117.111.80:7070/".into(),
                token: "secret-token".into(),
            })
            .unwrap();
        let listed = serde_json::to_string(&registry.list().unwrap()).unwrap();
        assert!(!listed.contains("secret-token"));
        assert!(registry.forward(node.id, "add_node", Vec::new()).is_err());
        assert!(registry.forward(node.id, "../x", Vec::new()).is_err());
        assert!(
            registry
                .add(NewNode {
                    name: "mini".into(),
                    url: "http://100.117.111.81:7070".into(),
                    token: "t".into()
                })
                .is_err()
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(dir.path().join(FILE))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o077, 0);
        }
        registry.remove(node.id).unwrap();
        assert!(registry.list().unwrap().is_empty());
    }
}
