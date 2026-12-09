pub mod agents;
pub mod audit;
pub mod extensions;
mod helpers;
pub mod install;
pub mod kits;
pub mod marketplace;
pub mod projects;
pub mod repositories;
pub mod settings;

// Re-export shared types that appear in Tauri command signatures.
// The Tauri proc macro requires these types to be publicly reachable.
#[allow(unused_imports)]
pub use helpers::{FileEntry, list_dir_entries};

// Re-export all commands at top level so main.rs doesn't need to change
pub use agents::*;
pub use audit::*;
pub use extensions::*;
pub use install::*;
pub use kits::*;
pub use marketplace::*;
pub use projects::*;
pub use repositories::*;
pub use settings::*;

use hk_core::adapter;
use hk_core::store::Store;
use parking_lot::Mutex;
use std::sync::Arc;

pub struct AppState {
    pub store: Arc<Mutex<Store>>,
    pub adapters: Arc<Vec<Box<dyn adapter::AgentAdapter>>>,
    pub pending_clones: Arc<hk_core::install::PendingClones>,
}

#[tauri::command]
pub async fn environment_overview()
-> Result<hk_core::distributed::EnvironmentOverview, hk_core::HkError> {
    tauri::async_runtime::spawn_blocking(|| {
        let home = hk_core::home_dir();
        hk_core::distributed::Library::new(home.join(".harnesskit"))
            .overview(&home)
            .map_err(|error| hk_core::HkError::Internal(format!("{error:#}")))
    })
    .await
    .map_err(|error| hk_core::HkError::Internal(error.to_string()))?
}

#[tauri::command]
pub async fn query_peer_status(
    query: hk_core::distributed::PeerQuery,
) -> Result<hk_core::distributed::PeerStatus, hk_core::HkError> {
    tauri::async_runtime::spawn_blocking(move || {
        hk_core::distributed::query_peer(&query.url, &query.token)
            .map_err(|error| hk_core::HkError::Network(error.to_string()))
    })
    .await
    .map_err(|error| hk_core::HkError::Internal(error.to_string()))?
}

#[tauri::command]
pub async fn review_library_skills(
    request: hk_core::distributed::SkillReviewRequest,
) -> Result<hk_core::distributed::SkillGroupPlan, hk_core::HkError> {
    tauri::async_runtime::spawn_blocking(move || {
        hk_core::distributed::Library::new(hk_core::home_dir().join(".harnesskit"))
            .review_skills(request)
            .map_err(|error| hk_core::HkError::Validation(error.to_string()))
    })
    .await
    .map_err(|error| hk_core::HkError::Internal(error.to_string()))?
}

#[tauri::command]
pub async fn setup_library(
    setup: hk_core::distributed::LibrarySetup,
) -> Result<hk_core::distributed::EnvironmentOverview, hk_core::HkError> {
    tauri::async_runtime::spawn_blocking(move || {
        let home = hk_core::home_dir();
        hk_core::distributed::Library::new(home.join(".harnesskit"))
            .setup(&home, setup)
            .map_err(|error| hk_core::HkError::Validation(error.to_string()))
    })
    .await
    .map_err(|error| hk_core::HkError::Internal(error.to_string()))?
}

#[tauri::command]
pub async fn update_environment_assignments(
    change: hk_core::distributed::EnvironmentAssignments,
) -> Result<hk_core::distributed::LibrarySnapshot, hk_core::HkError> {
    tauri::async_runtime::spawn_blocking(move || {
        hk_core::distributed::Library::new(hk_core::home_dir().join(".harnesskit"))
            .update_assignments(change)
    })
    .await
    .map_err(|error| hk_core::HkError::Internal(error.to_string()))?
}

#[tauri::command]
pub async fn edit_library(
    edit: hk_core::distributed::LibraryEdit,
) -> Result<hk_core::distributed::LibrarySnapshot, hk_core::HkError> {
    tauri::async_runtime::spawn_blocking(move || {
        hk_core::distributed::Library::new(hk_core::home_dir().join(".harnesskit")).edit(edit)
    })
    .await
    .map_err(|error| hk_core::HkError::Internal(error.to_string()))?
}

#[tauri::command]
pub async fn bind_library_profile(
    binding: hk_core::distributed::BindingRequest,
) -> Result<hk_core::distributed::Binding, hk_core::HkError> {
    tauri::async_runtime::spawn_blocking(move || {
        hk_core::distributed::Library::new(hk_core::home_dir().join(".harnesskit"))
            .bind(binding)
            .map_err(|error| hk_core::HkError::Validation(error.to_string()))
    })
    .await
    .map_err(|error| hk_core::HkError::Internal(error.to_string()))?
}

#[tauri::command]
pub async fn sync_library() -> Result<hk_core::distributed::Reconciliation, hk_core::HkError> {
    tauri::async_runtime::spawn_blocking(|| {
        hk_core::distributed::Library::new(hk_core::home_dir().join(".harnesskit"))
            .reconcile()
            .map_err(|error| hk_core::HkError::Internal(error.to_string()))
    })
    .await
    .map_err(|error| hk_core::HkError::Internal(error.to_string()))?
}

#[tauri::command]
pub async fn review_library_document(
    request: hk_core::distributed::DocumentRequest,
) -> Result<hk_core::distributed::DocumentReport, hk_core::HkError> {
    tauri::async_runtime::spawn_blocking(move || {
        hk_core::distributed::Library::new(hk_core::home_dir().join(".harnesskit"))
            .review_document(request)
            .map_err(|error| hk_core::HkError::Validation(error.to_string()))
    })
    .await
    .map_err(|error| hk_core::HkError::Internal(error.to_string()))?
}

#[tauri::command]
pub async fn library_assignment_history()
-> Result<Vec<hk_core::distributed::LibraryHistoryEntry>, hk_core::HkError> {
    tauri::async_runtime::spawn_blocking(|| {
        hk_core::distributed::Library::new(hk_core::home_dir().join(".harnesskit"))
            .assignment_history()
            .map_err(|error| hk_core::HkError::Internal(error.to_string()))
    })
    .await
    .map_err(|error| hk_core::HkError::Internal(error.to_string()))?
}

#[tauri::command]
pub async fn library_assignment_diff(
    revision: String,
) -> Result<hk_core::distributed::LibraryDiff, hk_core::HkError> {
    tauri::async_runtime::spawn_blocking(move || {
        hk_core::distributed::Library::new(hk_core::home_dir().join(".harnesskit"))
            .assignment_diff(&revision)
            .map_err(|error| hk_core::HkError::Validation(error.to_string()))
    })
    .await
    .map_err(|error| hk_core::HkError::Internal(error.to_string()))?
}

fn node_name() -> String {
    gethostname::gethostname()
        .into_string()
        .unwrap_or_else(|_| "unknown-host".to_string())
}

#[tauri::command]
pub async fn library_items(
    state: tauri::State<'_, AppState>,
    request: hk_core::distributed::ItemRequest,
) -> Result<hk_core::distributed::ItemsResponse, hk_core::HkError> {
    let (store, adapters) = (state.store.clone(), state.adapters.clone());
    tauri::async_runtime::spawn_blocking(move || {
        let host = hk_core::distributed::Host {
            store: &store,
            adapters: &adapters,
        };
        hk_core::distributed::Library::new(hk_core::home_dir().join(".harnesskit"))
            .items_with_peers(&host, &node_name(), request)
            .map_err(|error| hk_core::HkError::Validation(format!("{error:#}")))
    })
    .await
    .map_err(|error| hk_core::HkError::Internal(error.to_string()))?
}

/// Background syncing, as `hk serve` does it.
pub fn run_sync(
    store: std::sync::Arc<parking_lot::Mutex<hk_core::store::Store>>,
    adapters: std::sync::Arc<Vec<Box<dyn adapter::AgentAdapter>>>,
) {
    std::thread::spawn(move || {
        let host = hk_core::distributed::Host {
            store: &store,
            adapters: &adapters,
        };
        hk_core::distributed::Library::new(hk_core::home_dir().join(".harnesskit")).run_sync(
            &host,
            &node_name(),
            std::time::Duration::from_secs(20),
        );
    });
}
