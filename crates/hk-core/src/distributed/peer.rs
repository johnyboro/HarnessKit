use super::bindings::ProfileReconciliation;
use super::documents::DocumentStatus;
use super::native_file::{read_regular, save_state};
use super::skill_groups::SkillStatus;
use super::{EnvironmentIdentity, Library, PreferenceStatus, Reconciliation, RootSelector};
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::net::IpAddr;
use std::path::Path;
use std::time::Duration;
use uuid::Uuid;

const SUMMARY: &str = "last-sync.json";
const MAX_PEER_RESPONSE: u64 = 128 * 1024;
pub const STATUS_PATH: &str = "/api/peer/status";

#[derive(Debug, Deserialize, Serialize)]
pub struct PeerStatus {
    pub node_name: String,
    pub observed_at: DateTime<Utc>,
    pub environment: Option<EnvironmentIdentity>,
    pub roots: Vec<RootSelector>,
    pub library_id: Option<Uuid>,
    pub accepted_revision: Option<String>,
    pub last_sync: Option<SyncSummary>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PeerQuery {
    pub url: String,
    pub token: String,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct SyncSummary {
    pub completed_at: DateTime<Utc>,
    pub fetched_revision: String,
    pub offline: bool,
    pub profiles: Vec<ProfileSummary>,
}

#[derive(Debug, Default, Deserialize, Serialize)]
pub struct ProfileSummary {
    pub profile: Uuid,
    pub pending_binding: bool,
    pub current: usize,
    pub pending: usize,
    pub conflicts: usize,
    pub errors: usize,
}

impl ProfileSummary {
    fn from_report(report: &ProfileReconciliation) -> Self {
        let mut summary = Self {
            profile: report.profile,
            pending_binding: report.pending_binding,
            ..Self::default()
        };
        if let Some(result) = &report.preference {
            match result.as_ref().map(|report| &report.status) {
                Err(_) => summary.errors += 1,
                Ok(PreferenceStatus::Conflict) => summary.conflicts += 1,
                Ok(
                    PreferenceStatus::Current
                    | PreferenceStatus::Applied
                    | PreferenceStatus::Published,
                ) => summary.current += 1,
                Ok(PreferenceStatus::Untracked) => {}
                Ok(_) => summary.pending += 1,
            }
        }
        for result in report.documents.values() {
            match result.as_ref().map(|report| report.status) {
                Err(_) => summary.errors += 1,
                Ok(DocumentStatus::Conflict) => summary.conflicts += 1,
                Ok(
                    DocumentStatus::Current | DocumentStatus::Applied | DocumentStatus::Published,
                ) => summary.current += 1,
                Ok(DocumentStatus::Untracked | DocumentStatus::Withdrawn) => {}
                Ok(_) => summary.pending += 1,
            }
        }
        if let Some(result) = &report.skills {
            match result {
                Err(_) => summary.errors += 1,
                Ok(plan) => {
                    for item in &plan.items {
                        match item.status {
                            SkillStatus::Error => summary.errors += 1,
                            SkillStatus::DestinationConflict => summary.conflicts += 1,
                            SkillStatus::Current | SkillStatus::Installed => summary.current += 1,
                            _ => summary.pending += 1,
                        }
                    }
                }
            }
        }
        summary
    }
}

impl Library {
    pub(super) fn record_sync(&self, report: &Reconciliation) -> Result<()> {
        save_state(
            &self.data_dir().join(SUMMARY),
            &SyncSummary {
                completed_at: Utc::now(),
                fetched_revision: report.fetched_revision.clone(),
                offline: report.fetch_error.is_some(),
                profiles: report
                    .profiles
                    .iter()
                    .map(ProfileSummary::from_report)
                    .collect(),
            },
        )
    }

    pub fn peer_status(&self, home: &Path, node_name: String) -> Result<PeerStatus> {
        let overview = self.overview(home)?;
        let last_sync = read_regular(&self.data_dir().join(SUMMARY))?
            .map(|text| serde_json::from_str(&text))
            .transpose()
            .context("Invalid local sync status")?;
        Ok(PeerStatus {
            node_name,
            observed_at: Utc::now(),
            environment: overview.local,
            roots: overview
                .roots
                .into_iter()
                .map(|root| root.selector)
                .collect(),
            library_id: overview.library.as_ref().map(|library| library.manifest.id),
            accepted_revision: overview.library.map(|library| library.revision),
            last_sync,
        })
    }
}

pub fn query_peer(url: &str, token: &str) -> Result<PeerStatus> {
    let url = status_url(url)?;
    let response = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(8))
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .build()?
        .get(url)
        .bearer_auth(token)
        .send()
        .map_err(|error| error.without_url())
        .context("Peer is unreachable")?;
    ensure!(
        response.status() == reqwest::StatusCode::OK,
        "Peer returned HTTP {}",
        response.status()
    );
    let mut body = Vec::new();
    response
        .take(MAX_PEER_RESPONSE + 1)
        .read_to_end(&mut body)?;
    ensure!(
        body.len() as u64 <= MAX_PEER_RESPONSE,
        "Peer response is too large"
    );
    serde_json::from_slice(&body).context("Peer returned invalid status data")
}

fn status_url(url: &str) -> Result<reqwest::Url> {
    let mut url = reqwest::Url::parse(url).map_err(|_| anyhow::anyhow!("Invalid peer URL"))?;
    let host = url.host_str().context("Missing peer host")?;
    let loopback = host == "localhost"
        || host
            .trim_matches(['[', ']'])
            .parse::<IpAddr>()
            .is_ok_and(|address| address.is_loopback());
    ensure!(
        url.scheme() == "https" || (url.scheme() == "http" && loopback),
        "Peer status requires HTTPS or an HTTP loopback tunnel"
    );
    ensure!(
        url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none(),
        "Do not include credentials, a query, or a fragment in the peer URL"
    );
    let path = format!("{}{}", url.path().trim_end_matches('/'), STATUS_PATH);
    url.set_path(&path);
    Ok(url)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peer_tokens_are_sent_only_to_https_or_a_loopback_tunnel() {
        assert!(status_url("http://100.64.0.10:7070").is_err());
        assert!(status_url("https://peer.example/?token=secret").is_err());
        assert!(status_url("https://user:secret@peer.example").is_err());
        assert_eq!(
            status_url("http://[::1]:7070/").unwrap().path(),
            STATUS_PATH
        );
        assert_eq!(
            status_url("https://peer.example/hk").unwrap().path(),
            "/hk/api/peer/status"
        );
    }
}
