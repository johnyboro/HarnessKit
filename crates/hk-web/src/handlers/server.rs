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

/// Wrapped under the desktop command's parameter name so the web and
/// desktop transports send identical bodies.
#[derive(Deserialize)]
pub struct QueryPeerBody {
    query: PeerQuery,
}

/// Wrapped under the desktop command's parameter name so the web and
/// desktop transports send identical bodies.
#[derive(Deserialize)]
pub struct ReviewSkillsBody {
    request: SkillReviewRequest,
}

/// Wrapped under the desktop command's parameter name so the web and
/// desktop transports send identical bodies.
#[derive(Deserialize)]
pub struct SetupBody {
    setup: LibrarySetup,
}

/// Wrapped under the desktop command's parameter name so the web and
/// desktop transports send identical bodies.
#[derive(Deserialize)]
pub struct AssignmentsBody {
    change: EnvironmentAssignments,
}

/// Wrapped under the desktop command's parameter name so the web and
/// desktop transports send identical bodies.
#[derive(Deserialize)]
pub struct EditBody {
    edit: LibraryEdit,
}

/// Wrapped under the desktop command's parameter name so the web and
/// desktop transports send identical bodies.
#[derive(Deserialize)]
pub struct BindBody {
    binding: BindingRequest,
}

/// Wrapped under the desktop command's parameter name so the web and
/// desktop transports send identical bodies.
#[derive(Deserialize)]
pub struct ReviewDocumentBody {
    request: DocumentRequest,
}

/// Identity of the node serving this UI. Lets the frontend distinguish multiple
/// browser tabs that each point at a different remote `hk serve` instance.
#[derive(Serialize)]
pub struct ServerInfo {
    pub node_name: String,
}

use hk_core::distributed::RemoteAccess;

pub async fn get_remote_access(State(state): State<WebState>) -> Json<RemoteAccess> {
    Json(RemoteAccess::load(&state.home.join(".harnesskit")))
}

#[derive(Deserialize)]
pub struct AccessBody {
    access: RemoteAccess,
}

pub async fn set_remote_access(
    State(state): State<WebState>,
    Json(body): Json<AccessBody>,
) -> Result<Json<RemoteAccess>, ApiError> {
    blocking(move || {
        body.access
            .save(&state.home.join(".harnesskit"))
            .map_err(failed)?;
        Ok(body.access)
    })
    .await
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
    Json(QueryPeerBody { query }): Json<QueryPeerBody>,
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
    Json(ReviewSkillsBody { request }): Json<ReviewSkillsBody>,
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
    Json(SetupBody { setup }): Json<SetupBody>,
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
    Json(AssignmentsBody { change }): Json<AssignmentsBody>,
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
    Json(EditBody { edit }): Json<EditBody>,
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
    Json(BindBody { binding }): Json<BindBody>,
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
    Json(ReviewDocumentBody { request }): Json<ReviewDocumentBody>,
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

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ItemsBody {
    request: hk_core::distributed::ItemRequest,
}

fn require_token(state: &WebState) -> Result<(), ApiError> {
    if state.token.is_none() {
        return Err(ApiError::forbidden(
            "Syncing requires web token authentication",
        ));
    }
    Ok(())
}

fn failed(error: impl std::fmt::Display) -> HkError {
    HkError::Validation(format!("{error:#}"))
}

pub async fn library_items(
    State(state): State<WebState>,
    restricted: Option<axum::Extension<crate::auth::ReadOnly>>,
    Json(ItemsBody { request }): Json<ItemsBody>,
) -> Result<Json<hk_core::distributed::ItemsResponse>, ApiError> {
    require_token(&state)?;
    if restricted.is_some() && !matches!(request, hk_core::distributed::ItemRequest::List) {
        return Err(ApiError::forbidden("This machine is read-only"));
    }
    blocking(move || {
        let host = hk_core::distributed::Host {
            store: &state.store,
            adapters: &state.adapters,
        };
        Library::new(state.home.join(".harnesskit"))
            .items_with_peers(&host, &state.node_name, request)
            .map_err(failed)
    })
    .await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExportBody {
    #[serde(default)]
    have: Option<String>,
}

pub async fn library_export(
    State(state): State<WebState>,
    Json(body): Json<ExportBody>,
) -> Result<Json<hk_core::distributed::Exchange>, ApiError> {
    require_token(&state)?;
    blocking(move || {
        Library::new(state.home.join(".harnesskit"))
            .export_exchange(&state.node_name, body.have.as_deref())
            .map_err(failed)
    })
    .await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImportBody {
    bundle: String,
}

pub async fn library_import(
    State(state): State<WebState>,
    Json(body): Json<ImportBody>,
) -> Result<Json<hk_core::distributed::Exchange>, ApiError> {
    require_token(&state)?;
    blocking(move || {
        let reply = Library::new(state.home.join(".harnesskit"))
            .import_exchange(&state.node_name, &body.bundle)
            .map_err(failed)?;
        // Apply what just arrived now rather than at the next background pass.
        std::thread::spawn(move || {
            let host = hk_core::distributed::Host {
                store: &state.store,
                adapters: &state.adapters,
            };
            if let Err(error) =
                Library::new(state.home.join(".harnesskit")).sync_pass(&host, &state.node_name)
            {
                eprintln!("Library sync: {error:#}");
            }
        });
        Ok(reply)
    })
    .await
}
