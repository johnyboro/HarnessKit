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
    /// `HK_UPDATE_REPO` decides, so the choice can't be changed here.
    locked: bool,
}

fn source(state: &WebState) -> Source {
    Source {
        repo: update::source(&state.home.join(".harnesskit")),
        default: update::DEFAULT_REPO,
        locked: update::source_from_environment().is_some(),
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
        if update::source_from_environment().is_some() {
            return Err(HkError::Conflict(
                "HK_UPDATE_REPO decides where updates come from".into(),
            ));
        }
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

#[derive(Deserialize)]
pub struct InstallBody {
    /// The release the person saw. A newer one that appeared since is not
    /// installed unseen.
    tag: Option<String>,
}

/// Replace this program with the release that was offered. It runs after a
/// restart. Whoever holds the token can choose the source and install from it,
/// so this is as powerful as running a program on this machine.
pub async fn install_update(
    State(state): State<WebState>,
    body: Option<Json<InstallBody>>,
) -> Result<update::Check> {
    let seen = body.and_then(|Json(body)| body.tag);
    if state.token.is_none() {
        return Err(ApiError::forbidden(
            "Updating requires web token authentication",
        ));
    }
    blocking(move || {
        let repo = source(&state).repo;
        let mut found = update::check(&repo).map_err(|e| HkError::Network(e.to_string()))?;
        if seen.is_some_and(|tag| tag != found.tag) {
            return Err(HkError::Conflict(
                "A different release is available now; check again".into(),
            ));
        }
        if found.available {
            update::install(&found).map_err(|e| HkError::Internal(e.to_string()))?;
            found.available = false;
        }
        Ok(found)
    })
    .await
}
