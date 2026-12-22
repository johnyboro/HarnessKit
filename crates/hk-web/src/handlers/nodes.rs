use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use hk_core::HkError;
use hk_core::distributed::{NewNode, NodeRegistry, NodeStatus, NodeView};
use serde::Deserialize;
use uuid::Uuid;

use crate::router::{ApiError, blocking};
use crate::state::WebState;

fn registry(state: &WebState) -> Result<NodeRegistry, ApiError> {
    // Nodes carry credentials for other machines, so the registry is only
    // available behind this instance's own token.
    if state.token.is_none() {
        return Err(ApiError::forbidden(
            "Connecting environments requires web token authentication",
        ));
    }
    Ok(NodeRegistry::new(&state.home.join(".harnesskit")))
}

#[derive(Deserialize)]
pub struct NodeId {
    pub id: Uuid,
}

pub async fn list_nodes(State(state): State<WebState>) -> Result<Json<Vec<NodeView>>, ApiError> {
    let registry = registry(&state)?;
    blocking(move || registry.list()).await
}

#[derive(Deserialize)]
pub struct AddNode {
    #[serde(flatten)]
    node: NewNode,
    #[serde(default)]
    allow_offline: bool,
}

pub async fn add_node(
    State(state): State<WebState>,
    Json(request): Json<AddNode>,
) -> Result<Json<NodeView>, ApiError> {
    let registry = registry(&state)?;
    blocking(move || {
        let view = registry.add(request.node)?;
        if !request.allow_offline {
            let status = registry.status(view.id);
            if !status.online {
                let _ = registry.remove(view.id);
                return Err(HkError::Network(
                    status
                        .error
                        .unwrap_or_else(|| "The environment is unreachable".into()),
                ));
            }
        }
        Ok(view)
    })
    .await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RenameNode {
    id: Uuid,
    name: String,
}

pub async fn rename_node(
    State(state): State<WebState>,
    Json(request): Json<RenameNode>,
) -> Result<Json<NodeView>, ApiError> {
    let registry = registry(&state)?;
    blocking(move || registry.rename(request.id, &request.name)).await
}

pub async fn remove_node(
    State(state): State<WebState>,
    Json(request): Json<NodeId>,
) -> Result<Json<()>, ApiError> {
    let registry = registry(&state)?;
    blocking(move || registry.remove(request.id)).await
}

pub async fn node_status(
    State(state): State<WebState>,
    Json(request): Json<NodeId>,
) -> Result<Json<NodeStatus>, ApiError> {
    let registry = registry(&state)?;
    blocking(move || Ok(registry.status(request.id))).await
}

/// `POST /api/node/{id}/{command}`: run a HarnessKit command on another node.
pub async fn forward(
    State(state): State<WebState>,
    Path((id, command)): Path<(Uuid, String)>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, ApiError> {
    if headers.contains_key("x-hk-forwarded") {
        return Err(ApiError::forbidden("Requests are not forwarded twice"));
    }
    let registry = registry(&state)?;
    let (status, body) =
        tokio::task::spawn_blocking(move || registry.forward(id, &command, body.to_vec()))
            .await
            .map_err(|e| ApiError::from(HkError::Internal(e.to_string())))??;
    // 401 from the remote means *its* token is wrong; surface that as a bad
    // gateway so the UI does not mistake it for a lost local session.
    let status = match StatusCode::from_u16(status) {
        Ok(StatusCode::UNAUTHORIZED) => StatusCode::BAD_GATEWAY,
        Ok(code) => code,
        Err(_) => StatusCode::BAD_GATEWAY,
    };
    let body = if status == StatusCode::BAD_GATEWAY && body.is_empty() {
        serde_json::to_vec(&HkError::Network(
            "The environment rejected the saved access token".into(),
        ))
        .unwrap_or_default()
    } else {
        body
    };
    Ok((status, [(header::CONTENT_TYPE, "application/json")], body).into_response())
}
