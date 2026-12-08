use axum::Json;
use axum::extract::State;
use axum::http::header;
use hk_core::HkError;
use hk_core::distributed::{
    DocumentReport, DocumentRequest, EnvironmentAssignments, EnvironmentOverview, Library,
    LibrarySnapshot,
};
use serde::Serialize;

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
