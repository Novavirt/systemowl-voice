//! Administrative REST API (`/api`). Organization-scoped routes live under
//! `/api/orgs/{org_id}/…`; access is derived from membership (see `OrgCtx`).

pub mod auth;
pub mod directory;
pub mod knowledge;
pub mod org;
pub mod platform;
pub mod policies;
pub mod service;
pub mod voice;

use crate::error::ApiError;
use crate::state::AppState;
use axum::Router;
use systemowl_database::Tx;

pub fn routes() -> Router<AppState> {
    Router::new().merge(auth::routes()).merge(platform::routes()).nest(
        "/orgs/{org_id}",
        Router::new()
            .merge(org::routes())
            .merge(voice::routes())
            .merge(directory::routes())
            .merge(service::routes())
            .merge(knowledge::routes())
            .merge(policies::routes()),
    )
}

pub(crate) async fn commit(tx: Tx) -> Result<(), ApiError> {
    tx.commit().await.map_err(|e| ApiError::Internal(e.to_string()))
}
