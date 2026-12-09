//! Knowledge bases and versioned articles (manual authoring and document upload).

use super::commit;
use crate::auth::{OrgCtx, audit};
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use axum::extract::{Path, Query, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::json;
use systemowl_database::repo::knowledge;
use systemowl_domain::roles::Permission;
use uuid::Uuid;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/knowledge-bases", get(list_kbs).post(create_kb))
        .route("/articles", get(list_articles).post(create_article))
        .route("/articles/upload", post(upload))
        .route("/articles/search", get(search))
        .route("/articles/{id}", get(get_article).put(update_article).delete(delete_article))
        .route("/articles/{id}/publish", post(publish))
        .route("/articles/{id}/archive", post(archive))
}

async fn list_kbs(State(s): State<AppState>, ctx: OrgCtx) -> ApiResult<Json<Vec<knowledge::KbRow>>> {
    ctx.require(Permission::KnowledgeRead)?;
    let mut tx = s.db.tenant_tx(ctx.org).await?;
    Ok(Json(knowledge::list_kbs(&mut tx).await?))
}

#[derive(Deserialize, utoipa::ToSchema)]
pub struct KbInput {
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// Set for customer-specific knowledge bases.
    #[schema(value_type = Option<String>)]
    pub customer_id: Option<Uuid>,
}

async fn create_kb(State(s): State<AppState>, ctx: OrgCtx, Json(k): Json<KbInput>) -> ApiResult<Json<serde_json::Value>> {
    ctx.require(Permission::KnowledgeWrite)?;
    if k.name.trim().is_empty() {
        return Err(ApiError::BadRequest("Name is required.".into()));
    }
    let mut tx = s.db.tenant_tx(ctx.org).await?;
    let id = knowledge::create_kb(&mut tx, ctx.org_uuid(), k.customer_id, k.name.trim(), &k.description).await?;
    commit(tx).await?;
    audit(&s, &ctx, "knowledge_base.created", "knowledge_base", id, json!({})).await?;
    Ok(Json(json!({"id": id})))
}

#[derive(Deserialize)]
pub struct ArticleFilter {
    pub knowledge_base_id: Option<Uuid>,
    pub q: Option<String>,
    pub customer_id: Option<Uuid>,
}

async fn list_articles(
    State(s): State<AppState>,
    ctx: OrgCtx,
    Query(f): Query<ArticleFilter>,
) -> ApiResult<Json<Vec<knowledge::ArticleRow>>> {
    ctx.require(Permission::KnowledgeRead)?;
    let mut tx = s.db.tenant_tx(ctx.org).await?;
    Ok(Json(knowledge::list_articles(&mut tx, f.knowledge_base_id, f.q.as_deref()).await?))
}

/// Preview what the agent would retrieve for a query (optionally as a given customer).
async fn search(State(s): State<AppState>, ctx: OrgCtx, Query(f): Query<ArticleFilter>) -> ApiResult<Json<serde_json::Value>> {
    ctx.require(Permission::KnowledgeRead)?;
    let q = f.q.unwrap_or_default();
    let mut tx = s.db.tenant_tx(ctx.org).await?;
    let hits = knowledge::search(&mut tx, f.customer_id, &q, 10).await?;
    Ok(Json(json!(
        hits.into_iter()
            .map(
                |h| json!({"id": h.id, "title": h.title, "excerpt": h.excerpt, "customer_specific": h.customer_specific, "score": h.score})
            )
            .collect::<Vec<_>>()
    )))
}

async fn get_article(
    State(s): State<AppState>,
    ctx: OrgCtx,
    Path((_, id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<knowledge::ArticleDetail>> {
    ctx.require(Permission::KnowledgeRead)?;
    let mut tx = s.db.tenant_tx(ctx.org).await?;
    Ok(Json(knowledge::get_article(&mut tx, id).await?.ok_or(ApiError::NotFound)?))
}

fn check(a: &knowledge::ArticleInput) -> ApiResult<()> {
    if a.title.trim().is_empty() || a.title.len() > 300 {
        return Err(ApiError::BadRequest("Title is required (max 300 characters).".into()));
    }
    if a.body.len() > 200_000 {
        return Err(ApiError::BadRequest("Article body is too large (max 200 KB).".into()));
    }
    if !matches!(a.format.as_str(), "markdown" | "text") {
        return Err(ApiError::BadRequest("format must be markdown or text".into()));
    }
    Ok(())
}

async fn create_article(
    State(s): State<AppState>,
    ctx: OrgCtx,
    Json(a): Json<knowledge::ArticleInput>,
) -> ApiResult<Json<serde_json::Value>> {
    ctx.require(Permission::KnowledgeWrite)?;
    check(&a)?;
    let mut tx = s.db.tenant_tx(ctx.org).await?;
    let id = knowledge::create_article(&mut tx, ctx.org_uuid(), &a, Some(ctx.user.user_id)).await?;
    commit(tx).await?;
    audit(&s, &ctx, "article.created", "article", id, json!({"published": a.publish})).await?;
    Ok(Json(json!({"id": id})))
}

#[derive(Deserialize, utoipa::ToSchema)]
pub struct UploadInput {
    #[schema(value_type = String)]
    pub knowledge_base_id: Uuid,
    pub filename: String,
    /// File contents (UTF-8 text). Markdown (`.md`) and plain text (`.txt`) are supported.
    pub content: String,
    #[serde(default)]
    pub category: Option<String>,
    #[serde(default)]
    pub publish: bool,
}

async fn upload(State(s): State<AppState>, ctx: OrgCtx, Json(u): Json<UploadInput>) -> ApiResult<Json<serde_json::Value>> {
    ctx.require(Permission::KnowledgeWrite)?;
    let lower = u.filename.to_lowercase();
    let format = if lower.ends_with(".md") || lower.ends_with(".markdown") {
        "markdown"
    } else if lower.ends_with(".txt") {
        "text"
    } else {
        return Err(ApiError::BadRequest("Only .md and .txt documents are supported in v0.1.0.".into()));
    };
    // Title: first Markdown heading, else the file name.
    let title = u
        .content
        .lines()
        .find_map(|l| l.strip_prefix("# ").map(|t| t.trim().to_string()))
        .unwrap_or_else(|| u.filename.rsplit_once('.').map(|(n, _)| n).unwrap_or(&u.filename).replace(['-', '_'], " "));
    let input = knowledge::ArticleInput {
        knowledge_base_id: u.knowledge_base_id,
        title,
        body: u.content,
        category: u.category.unwrap_or_else(|| "general".into()),
        format: format.into(),
        publish: u.publish,
    };
    check(&input)?;
    let mut tx = s.db.tenant_tx(ctx.org).await?;
    let id = knowledge::create_article(&mut tx, ctx.org_uuid(), &input, Some(ctx.user.user_id)).await?;
    commit(tx).await?;
    audit(&s, &ctx, "article.uploaded", "article", id, json!({"filename": u.filename})).await?;
    Ok(Json(json!({"id": id})))
}

async fn update_article(
    State(s): State<AppState>,
    ctx: OrgCtx,
    Path((_, id)): Path<(Uuid, Uuid)>,
    Json(a): Json<knowledge::ArticleInput>,
) -> ApiResult<Json<serde_json::Value>> {
    ctx.require(Permission::KnowledgeWrite)?;
    check(&a)?;
    let mut tx = s.db.tenant_tx(ctx.org).await?;
    if !knowledge::update_article(&mut tx, ctx.org_uuid(), id, &a, Some(ctx.user.user_id)).await? {
        return Err(ApiError::NotFound);
    }
    commit(tx).await?;
    audit(&s, &ctx, "article.updated", "article", id, json!({"published": a.publish})).await?;
    Ok(Json(json!({"ok": true})))
}

async fn publish(State(s): State<AppState>, ctx: OrgCtx, Path((_, id)): Path<(Uuid, Uuid)>) -> ApiResult<Json<serde_json::Value>> {
    ctx.require(Permission::KnowledgeWrite)?;
    let mut tx = s.db.tenant_tx(ctx.org).await?;
    let v = knowledge::publish_article(&mut tx, ctx.org_uuid(), id).await?;
    commit(tx).await?;
    audit(&s, &ctx, "article.published", "article", id, json!({"version": v})).await?;
    Ok(Json(json!({"ok": true, "version": v})))
}

async fn archive(State(s): State<AppState>, ctx: OrgCtx, Path((_, id)): Path<(Uuid, Uuid)>) -> ApiResult<Json<serde_json::Value>> {
    ctx.require(Permission::KnowledgeWrite)?;
    let mut tx = s.db.tenant_tx(ctx.org).await?;
    if !knowledge::archive_article(&mut tx, id).await? {
        return Err(ApiError::NotFound);
    }
    commit(tx).await?;
    audit(&s, &ctx, "article.archived", "article", id, json!({})).await?;
    Ok(Json(json!({"ok": true})))
}

async fn delete_article(State(s): State<AppState>, ctx: OrgCtx, Path((_, id)): Path<(Uuid, Uuid)>) -> ApiResult<Json<serde_json::Value>> {
    ctx.require(Permission::KnowledgeWrite)?;
    let mut tx = s.db.tenant_tx(ctx.org).await?;
    if !knowledge::delete_article(&mut tx, id).await? {
        return Err(ApiError::NotFound);
    }
    commit(tx).await?;
    audit(&s, &ctx, "article.deleted", "article", id, json!({})).await?;
    Ok(Json(json!({"ok": true})))
}
