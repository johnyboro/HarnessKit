use axum::{extract::Request, http::StatusCode, middleware::Next, response::Response};

use crate::state::WebState;

/// Middleware that checks Bearer token when auth is enabled.
/// Skips auth for static asset requests (no /api/ prefix).
pub async fn require_token(
    axum::extract::State(state): axum::extract::State<WebState>,
    request: Request,
    next: Next,
) -> Result<Response, StatusCode> {
    let path = request.uri().path();
    if !path.starts_with("/api/") {
        return Ok(next.run(request).await);
    }
    let expected = if path == hk_core::distributed::PEER_STATUS_PATH {
        state.peer_token.as_ref().ok_or(StatusCode::NOT_FOUND)?
    } else if let Some(token) = &state.token {
        token
    } else {
        return Ok(next.run(request).await);
    };

    let auth_header = request
        .headers()
        .get("authorization")
        .and_then(|v| v.to_str().ok());

    match auth_header {
        Some(h)
            if h.strip_prefix("Bearer ")
                .is_some_and(|t| same_secret(t, expected)) =>
        {
            Ok(next.run(request).await)
        }
        _ => Err(StatusCode::UNAUTHORIZED),
    }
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
