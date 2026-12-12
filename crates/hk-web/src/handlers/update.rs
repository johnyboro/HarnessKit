use axum::Json;
use axum::extract::State;
use hk_core::{HkError, update};
use serde::{Deserialize, Serialize};

use crate::router::{ApiError, blocking};
use crate::state::WebState;

type Result<T> = std::result::Result<Json<T>, ApiError>;

#[derive(Serialize)]
pub struct Source {
    repo: String,
    default: &'static str,
}

fn source(state: &WebState) -> Source {
    Source {
        repo: update::source(&state.home.join(".harnesskit")),
        default: update::DEFAULT_REPO,
    }
}

pub async fn get_update_source(State(state): State<WebState>) -> Result<Source> {
    blocking(move || Ok(source(&state))).await
}

#[derive(Deserialize)]
pub struct SourceBody {
    /// `owner/name`; empty goes back to the default.
    repo: String,
}

pub async fn set_update_source(
    State(state): State<WebState>,
    Json(SourceBody { repo }): Json<SourceBody>,
) -> Result<Source> {
    if state.token.is_none() {
        return Err(ApiError::forbidden(
            "Changing where updates come from requires web token authentication",
        ));
    }
    blocking(move || {
        let dir = state.home.join(".harnesskit");
        let repo = repo.trim();
        if repo.is_empty() || repo == update::DEFAULT_REPO {
            update::clear_source(&dir);
        } else if update::valid_repo(repo) {
            update::save_source(&dir, repo).map_err(|e| HkError::Internal(e.to_string()))?;
        } else {
            return Err(HkError::Validation("Use the form owner/name".into()));
        }
        Ok(source(&state))
    })
    .await
}

pub async fn check_update(State(state): State<WebState>) -> Result<update::Check> {
    blocking(move || {
        let repo = source(&state).repo;
        update::check(&repo).map_err(|e| HkError::Network(e.to_string()))
    })
    .await
}

/// Replace this program with the newest release. It runs after a restart.
pub async fn install_update(State(state): State<WebState>) -> Result<update::Check> {
    if state.token.is_none() {
        return Err(ApiError::forbidden(
            "Updating requires web token authentication",
        ));
    }
    blocking(move || {
        let repo = source(&state).repo;
        let mut found = update::check(&repo).map_err(|e| HkError::Network(e.to_string()))?;
        if found.available {
            update::install(&found).map_err(|e| HkError::Internal(e.to_string()))?;
            found.available = false;
        }
        Ok(found)
    })
    .await
}
