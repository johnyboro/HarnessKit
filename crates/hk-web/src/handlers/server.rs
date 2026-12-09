use axum::Json;
use axum::extract::State;
use axum::http::header;
use hk_core::HkError;
use hk_core::distributed::{
    Binding, BindingRequest, DocumentReport, DocumentRequest, EnvironmentAssignments,
    EnvironmentOverview, Library, LibraryDiff, LibraryEdit, LibraryHistoryEntry, LibrarySetup,
    LibrarySnapshot, PeerQuery, PeerStatus, Reconciliation, SkillGroupPlan, SkillReviewRequest,
};
use serde::{Deserialize, Serialize};

use crate::router::{ApiError, blocking};
use crate::state::WebState;

/// Identity of the node serving this UI. Lets the frontend distinguish multiple
/// browser tabs that each point at a different remote `hk serve` instance.
#[derive(Serialize)]
pub struct ServerInfo {
    pub node_name: String,
}

pub async fn server_info(State(state): State<WebState>) -> Json<ServerInfo> {
    Json(ServerInfo {
        node_name: state.node_name.clone(),
    })
}

pub async fn peer_status(
    State(state): State<WebState>,
) -> Result<([(header::HeaderName, &'static str); 1], Json<PeerStatus>), ApiError> {
    let status = blocking(move || {
        Library::new(state.home.join(".harnesskit"))
            .peer_status(&state.home, state.node_name)
            .map_err(|_| HkError::Internal("Peer status is unavailable".into()))
    })
    .await?;
    Ok(([(header::CACHE_CONTROL, "no-store")], status))
}

pub async fn query_peer_status(
    State(state): State<WebState>,
    Json(query): Json<PeerQuery>,
) -> Result<([(header::HeaderName, &'static str); 1], Json<PeerStatus>), ApiError> {
    if state.token.is_none() {
        return Err(ApiError::forbidden(
            "Peer queries require web token authentication",
        ));
    }
    let response = blocking(move || {
        hk_core::distributed::query_peer(&query.url, &query.token)
            .map_err(|error| HkError::Network(error.to_string()))
    })
    .await?;
    Ok(([(header::CACHE_CONTROL, "no-store")], response))
}

pub async fn review_library_skills(
    State(state): State<WebState>,
    Json(request): Json<SkillReviewRequest>,
) -> Result<
    (
        [(header::HeaderName, &'static str); 1],
        Json<SkillGroupPlan>,
    ),
    ApiError,
> {
    if state.token.is_none() {
        return Err(ApiError::forbidden(
            "Skill review and deployment require web token authentication",
        ));
    }
    let response = blocking(move || {
        Library::new(state.home.join(".harnesskit"))
            .review_skills(request)
            .map_err(|error| HkError::Validation(error.to_string()))
    })
    .await?;
    Ok(([(header::CACHE_CONTROL, "no-store")], response))
}

pub async fn environment_overview(
    State(state): State<WebState>,
) -> Result<Json<EnvironmentOverview>, ApiError> {
    blocking(move || {
        Library::new(state.home.join(".harnesskit"))
            .overview(&state.home)
            .map_err(|error| HkError::Internal(format!("{error:#}")))
    })
    .await
}

pub async fn setup_library(
    State(state): State<WebState>,
    Json(setup): Json<LibrarySetup>,
) -> Result<Json<EnvironmentOverview>, ApiError> {
    if state.token.is_none() {
        return Err(ApiError::forbidden(
            "Library setup requires web token authentication",
        ));
    }
    blocking(move || {
        Library::new(state.home.join(".harnesskit"))
            .setup(&state.home, setup)
            .map_err(|error| HkError::Validation(error.to_string()))
    })
    .await
}

pub async fn update_environment_assignments(
    State(state): State<WebState>,
    Json(change): Json<EnvironmentAssignments>,
) -> Result<Json<LibrarySnapshot>, ApiError> {
    if state.token.is_none() {
        return Err(ApiError::forbidden(
            "Assignment changes require web token authentication",
        ));
    }
    blocking(move || Library::new(state.home.join(".harnesskit")).update_assignments(change)).await
}

pub async fn edit_library(
    State(state): State<WebState>,
    Json(edit): Json<LibraryEdit>,
) -> Result<Json<LibrarySnapshot>, ApiError> {
    if state.token.is_none() {
        return Err(ApiError::forbidden(
            "Library changes require web token authentication",
        ));
    }
    blocking(move || Library::new(state.home.join(".harnesskit")).edit(edit)).await
}

pub async fn bind_library_profile(
    State(state): State<WebState>,
    Json(binding): Json<BindingRequest>,
) -> Result<Json<Binding>, ApiError> {
    if state.token.is_none() {
        return Err(ApiError::forbidden(
            "Local trust changes require web token authentication",
        ));
    }
    blocking(move || {
        Library::new(state.home.join(".harnesskit"))
            .bind(binding)
            .map_err(|error| HkError::Validation(error.to_string()))
    })
    .await
}

pub async fn sync_library(State(state): State<WebState>) -> Result<Json<Reconciliation>, ApiError> {
    if state.token.is_none() {
        return Err(ApiError::forbidden(
            "Library sync requires web token authentication",
        ));
    }
    blocking(move || {
        Library::new(state.home.join(".harnesskit"))
            .reconcile()
            .map_err(|error| HkError::Internal(error.to_string()))
    })
    .await
}

pub async fn review_library_document(
    State(state): State<WebState>,
    Json(request): Json<DocumentRequest>,
) -> Result<
    (
        [(header::HeaderName, &'static str); 1],
        Json<DocumentReport>,
    ),
    ApiError,
> {
    if state.token.is_none() {
        return Err(ApiError::forbidden(
            "Document review and deployment require web token authentication",
        ));
    }
    let report = blocking(move || {
        Library::new(state.home.join(".harnesskit"))
            .review_document(request)
            .map_err(|error| HkError::Validation(error.to_string()))
    })
    .await?;
    Ok(([(header::CACHE_CONTROL, "no-store")], report))
}

#[derive(Deserialize)]
pub struct AssignmentDiffRequest {
    revision: String,
}

pub async fn library_assignment_history(
    State(state): State<WebState>,
) -> Result<Json<Vec<LibraryHistoryEntry>>, ApiError> {
    blocking(move || {
        Library::new(state.home.join(".harnesskit"))
            .assignment_history()
            .map_err(|error| HkError::Internal(error.to_string()))
    })
    .await
}

pub async fn library_assignment_diff(
    State(state): State<WebState>,
    Json(request): Json<AssignmentDiffRequest>,
) -> Result<Json<LibraryDiff>, ApiError> {
    blocking(move || {
        Library::new(state.home.join(".harnesskit"))
            .assignment_diff(&request.revision)
            .map_err(|error| HkError::Validation(error.to_string()))
    })
    .await
}
