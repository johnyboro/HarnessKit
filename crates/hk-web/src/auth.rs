use axum::{extract::Request, http::StatusCode, middleware::Next, response::Response};

use crate::state::WebState;
use axum::extract::ConnectInfo;
use hk_core::distributed::RemoteAccess;
use std::net::SocketAddr;

#[derive(Clone, Copy)]
pub(crate) struct ReadOnly;
#[derive(Clone, Copy)]
pub(crate) struct NodeOnly;

fn inspection(path: &str) -> bool {
    matches!(
        path,
        "/api/health"
            | "/api/server_info"
            | "/api/library_items"
            | "/api/list_extensions"
            | "/api/list_agents"
            | "/api/get_dashboard_stats"
            | "/api/get_all_tags"
            | "/api/get_all_packs"
            | "/api/list_projects"
            | "/api/list_repositories"
            | "/api/list_kits"
            | "/api/list_audit_results"
            | "/api/get_cached_update_statuses"
            | "/api/list_agent_configs"
            | "/api/list_hermes_categories"
            | "/api/count_project_extensions"
    )
}

/// Middleware that checks Bearer token when auth is enabled.
/// Skips auth for static asset requests (no /api/ prefix).
pub async fn require_token(
    axum::extract::State(state): axum::extract::State<WebState>,
    mut request: Request,
    next: Next,
) -> Result<Response, StatusCode> {
    let path = request.uri().path();
    if !path.starts_with("/api/") {
        return Ok(next.run(request).await);
    }
    let bearer = request
        .headers()
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "));
    let node = state
        .node_token
        .as_deref()
        .zip(bearer)
        .is_some_and(|(key, given)| same_secret(given, key));
    if request.extensions().get::<NodeOnly>().is_some() && !node {
        return Err(StatusCode::UNAUTHORIZED);
    }
    if node
        && (path.starts_with("/api/node/")
            || hk_core::distributed::LOCAL_ONLY_COMMANDS
                .contains(&path.trim_start_matches("/api/")))
    {
        return Err(StatusCode::FORBIDDEN);
    }
    // Only the regular owner listener may opt in. Never elevate a peer or a
    // forwarded operation, even when it carries a legacy web credential.
    let direct_owner = !node
        && path != hk_core::distributed::PEER_STATUS_PATH
        && request
            .extensions()
            .get::<ConnectInfo<SocketAddr>>()
            .is_some_and(|addr| {
                addr.0.ip().is_loopback() || (state.allow_remote_owner && state.token.is_some())
            })
        && !request.headers().contains_key("x-hk-forwarded");
    let policy = matches!(path, "/api/get_remote_access" | "/api/set_remote_access");
    if policy && (!direct_owner || state.token.is_none()) {
        return Err(StatusCode::FORBIDDEN);
    }
    if path == hk_core::distributed::PEER_STATUS_PATH {
        let expected = state.peer_token.as_ref().ok_or(StatusCode::NOT_FOUND)?;
        if !bearer.is_some_and(|given| same_secret(given, expected)) {
            return Err(StatusCode::UNAUTHORIZED);
        }
    } else if !node
        && let Some(expected) = &state.token
        && !bearer.is_some_and(|given| same_secret(given, expected))
    {
        return Err(StatusCode::UNAUTHORIZED);
    }
    if !direct_owner {
        match RemoteAccess::load(&state.home.join(".harnesskit")) {
            RemoteAccess::Full => (),
            RemoteAccess::Disabled => return Err(StatusCode::FORBIDDEN),
            RemoteAccess::ReadOnly => {
                if state.token.is_none() {
                    return Err(StatusCode::FORBIDDEN);
                }
                if path == "/api/library_export" {
                    return Err(StatusCode::NO_CONTENT);
                }
                if !inspection(path) && path != hk_core::distributed::PEER_STATUS_PATH {
                    return Err(StatusCode::FORBIDDEN);
                }
                request.extensions_mut().insert(ReadOnly);
            }
        }
    }
    Ok(next.run(request).await)
}

/// Compare without stopping at the first difference.
fn same_secret(given: &str, expected: &str) -> bool {
    let (given, expected) = (given.as_bytes(), expected.as_bytes());
    let mut difference = given.len() ^ expected.len();
    for (index, byte) in expected.iter().enumerate() {
        difference |= usize::from(byte ^ given.get(index).copied().unwrap_or(0));
    }
    difference == 0
}

#[cfg(test)]
mod tests {
    use super::same_secret;

    #[test]
    fn compares_whole_secrets() {
        assert!(same_secret("abc123", "abc123"));
        assert!(!same_secret("abc124", "abc123"));
        assert!(!same_secret("abc12", "abc123"));
        assert!(!same_secret("abc1234", "abc123"));
        assert!(!same_secret("", "abc123"));
    }
}
