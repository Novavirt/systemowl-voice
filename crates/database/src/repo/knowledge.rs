//! Knowledge bases, versioned articles, keyword search (PostgreSQL full text),
//! and chunk storage for semantic search (pgvector).

use super::Conn;
use crate::{DbError, DbResult};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, sqlx::FromRow, utoipa::ToSchema)]
pub struct KbRow {
    #[schema(value_type = String)]
    pub id: Uuid,
    #[schema(value_type = Option<String>)]
    pub customer_id: Option<Uuid>,
    pub customer_name: Option<String>,
    pub name: String,
    pub description: String,
    pub article_count: i64,
}

pub async fn create_kb(c: &mut Conn, org: Uuid, customer: Option<Uuid>, name: &str, description: &str) -> DbResult<Uuid> {
    let id = Uuid::now_v7();
    sqlx::query("INSERT INTO knowledge_bases (id, organization_id, customer_id, name, description) VALUES ($1, $2, $3, $4, $5)")
        .bind(id)
        .bind(org)
        .bind(customer)
        .bind(name)
        .bind(description)
        .execute(c)
        .await
        .map_err(DbError::from_sqlx)?;
    Ok(id)
}

pub async fn list_kbs(c: &mut Conn) -> DbResult<Vec<KbRow>> {
    Ok(sqlx::query_as::<_, KbRow>(
        "SELECT kb.id, kb.customer_id, cu.name AS customer_name, kb.name, kb.description,
                (SELECT count(*) FROM knowledge_articles a WHERE a.knowledge_base_id = kb.id) AS article_count
         FROM knowledge_bases kb LEFT JOIN customers cu ON cu.id = kb.customer_id ORDER BY kb.name",
    )
    .fetch_all(c)
    .await?)
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow, utoipa::ToSchema)]
pub struct ArticleRow {
    #[schema(value_type = String)]
    pub id: Uuid,
    #[schema(value_type = String)]
    pub knowledge_base_id: Uuid,
    #[schema(value_type = Option<String>)]
    pub customer_id: Option<Uuid>,
    pub category: String,
    pub status: String,
    pub title: String,
    pub latest_version: i32,
    pub published_version: Option<i32>,
    pub updated_at: DateTime<Utc>,
}

const ARTICLE_COLS: &str = "id, knowledge_base_id, customer_id, category, status, title, latest_version, published_version, updated_at";

pub async fn list_articles(c: &mut Conn, kb: Option<Uuid>, q: Option<&str>) -> DbResult<Vec<ArticleRow>> {
    Ok(sqlx::query_as::<_, ArticleRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {ARTICLE_COLS} FROM knowledge_articles
         WHERE ($1::uuid IS NULL OR knowledge_base_id = $1) AND ($2::text IS NULL OR title ILIKE '%' || $2 || '%')
         ORDER BY updated_at DESC LIMIT 500"
    )))
    .bind(kb)
    .bind(q)
    .fetch_all(c)
    .await?)
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow, utoipa::ToSchema)]
pub struct ArticleVersionRow {
    pub version: i32,
    pub title: String,
    pub body: String,
    pub format: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct ArticleDetail {
    #[serde(flatten)]
    pub article: ArticleRow,
    pub versions: Vec<ArticleVersionRow>,
}

pub async fn get_article(c: &mut Conn, id: Uuid) -> DbResult<Option<ArticleDetail>> {
    let Some(article) =
        sqlx::query_as::<_, ArticleRow>(sqlx::AssertSqlSafe(format!("SELECT {ARTICLE_COLS} FROM knowledge_articles WHERE id = $1")))
            .bind(id)
            .fetch_optional(&mut *c)
            .await?
    else {
        return Ok(None);
    };
    let versions = sqlx::query_as::<_, ArticleVersionRow>(
        "SELECT version, title, body, format, created_at FROM knowledge_article_versions WHERE article_id = $1 ORDER BY version DESC",
    )
    .bind(id)
    .fetch_all(c)
    .await?;
    Ok(Some(ArticleDetail { article, versions }))
}

#[derive(Debug, Clone, Deserialize, utoipa::ToSchema)]
pub struct ArticleInput {
    #[schema(value_type = String)]
    pub knowledge_base_id: Uuid,
    pub title: String,
    pub body: String,
    #[serde(default = "general")]
    pub category: String,
    #[serde(default = "md")]
    pub format: String,
    #[serde(default)]
    pub publish: bool,
}

fn general() -> String {
    "general".into()
}
fn md() -> String {
    "markdown".into()
}

pub async fn create_article(c: &mut Conn, org: Uuid, i: &ArticleInput, user: Option<Uuid>) -> DbResult<Uuid> {
    let customer: Option<Option<Uuid>> = sqlx::query_scalar("SELECT customer_id FROM knowledge_bases WHERE id = $1")
        .bind(i.knowledge_base_id)
        .fetch_optional(&mut *c)
        .await?;
    let customer = customer.ok_or(DbError::NotFound)?;
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO knowledge_articles (id, organization_id, knowledge_base_id, customer_id, category, title) VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(id)
    .bind(org)
    .bind(i.knowledge_base_id)
    .bind(customer)
    .bind(&i.category)
    .bind(i.title.trim())
    .execute(&mut *c)
    .await
    .map_err(DbError::from_sqlx)?;
    insert_version(c, org, id, 1, &i.title, &i.body, &i.format, user).await?;
    if i.publish {
        publish_article(c, org, id).await?;
    }
    Ok(id)
}

#[allow(clippy::too_many_arguments)]
async fn insert_version(
    c: &mut Conn,
    org: Uuid,
    article: Uuid,
    v: i32,
    title: &str,
    body: &str,
    format: &str,
    user: Option<Uuid>,
) -> DbResult<()> {
    sqlx::query(
        "INSERT INTO knowledge_article_versions (id, organization_id, article_id, version, title, body, format, created_by)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
    )
    .bind(Uuid::now_v7())
    .bind(org)
    .bind(article)
    .bind(v)
    .bind(title.trim())
    .bind(body)
    .bind(format)
    .bind(user)
    .execute(c)
    .await
    .map_err(DbError::from_sqlx)?;
    Ok(())
}

/// Save edits as a new draft version (published content is unchanged until publish).
pub async fn update_article(c: &mut Conn, org: Uuid, id: Uuid, i: &ArticleInput, user: Option<Uuid>) -> DbResult<bool> {
    let next: Option<i32> = sqlx::query_scalar(
        "UPDATE knowledge_articles SET latest_version = latest_version + 1, title = $2, category = $3,
            status = CASE WHEN status = 'archived' THEN 'draft' ELSE status END, updated_at = now()
         WHERE id = $1 RETURNING latest_version",
    )
    .bind(id)
    .bind(i.title.trim())
    .bind(&i.category)
    .fetch_optional(&mut *c)
    .await?;
    let Some(v) = next else { return Ok(false) };
    insert_version(&mut *c, org, id, v, &i.title, &i.body, &i.format, user).await?;
    if i.publish {
        publish_article(c, org, id).await?;
    }
    Ok(true)
}

/// Publish the latest version and rebuild chunks (embeddings filled asynchronously).
pub async fn publish_article(c: &mut Conn, org: Uuid, id: Uuid) -> DbResult<i32> {
    let (version, title, body): (i32, String, String) = sqlx::query_as(
        "SELECT v.version, v.title, v.body FROM knowledge_article_versions v JOIN knowledge_articles a ON a.id = v.article_id
         WHERE a.id = $1 AND v.version = a.latest_version",
    )
    .bind(id)
    .fetch_optional(&mut *c)
    .await?
    .ok_or(DbError::NotFound)?;
    sqlx::query(
        "UPDATE knowledge_articles SET status = 'published', published_version = $2, published_title = $3, published_body = $4, updated_at = now()
         WHERE id = $1",
    )
    .bind(id)
    .bind(version)
    .bind(&title)
    .bind(&body)
    .execute(&mut *c)
    .await?;
    sqlx::query("DELETE FROM knowledge_chunks WHERE article_id = $1").bind(id).execute(&mut *c).await?;
    for (idx, chunk) in chunk_text(&format!("{title}\n\n{body}"), 1200).into_iter().enumerate() {
        sqlx::query(
            "INSERT INTO knowledge_chunks (id, organization_id, article_id, version, chunk_index, content) VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(Uuid::now_v7())
        .bind(org)
        .bind(id)
        .bind(version)
        .bind(idx as i32)
        .bind(chunk)
        .execute(&mut *c)
        .await?;
    }
    Ok(version)
}

pub async fn archive_article(c: &mut Conn, id: Uuid) -> DbResult<bool> {
    Ok(sqlx::query(
        "UPDATE knowledge_articles SET status = 'archived', published_title = NULL, published_body = NULL, updated_at = now() WHERE id = $1",
    )
    .bind(id)
    .execute(c)
    .await?
    .rows_affected()
        > 0)
}

pub async fn delete_article(c: &mut Conn, id: Uuid) -> DbResult<bool> {
    Ok(sqlx::query("DELETE FROM knowledge_articles WHERE id = $1").bind(id).execute(c).await?.rows_affected() > 0)
}

/// Split text on paragraph boundaries into chunks of at most ~`max` characters.
pub fn chunk_text(text: &str, max: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for para in text.split("\n\n") {
        if !cur.is_empty() && cur.len() + para.len() + 2 > max {
            out.push(std::mem::take(&mut cur));
        }
        if para.len() > max {
            for piece in para.as_bytes().chunks(max) {
                out.push(String::from_utf8_lossy(piece).into_owned());
            }
            continue;
        }
        if !cur.is_empty() {
            cur.push_str("\n\n");
        }
        cur.push_str(para);
    }
    if !cur.trim().is_empty() {
        out.push(cur);
    }
    out
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct SearchHit {
    pub id: Uuid,
    pub title: String,
    pub excerpt: String,
    pub customer_specific: bool,
    pub score: f32,
}

/// Keyword search over *published* articles. Customer-specific articles are
/// included only when `customer` is provided (verified caller of that customer).
pub async fn search(c: &mut Conn, customer: Option<Uuid>, query: &str, limit: i64) -> DbResult<Vec<SearchHit>> {
    let hits = sqlx::query_as::<_, SearchHit>(
        "SELECT id, published_title AS title,
                ts_headline('english', published_body, websearch_to_tsquery('english', $1), 'MaxWords=40, MinWords=15') AS excerpt,
                (customer_id IS NOT NULL) AS customer_specific,
                (ts_rank(search_tsv, websearch_to_tsquery('english', $1)) + CASE WHEN customer_id IS NOT NULL THEN 0.05 ELSE 0 END)::real AS score
         FROM knowledge_articles
         WHERE status = 'published' AND (customer_id IS NULL OR customer_id = $2)
           AND search_tsv @@ websearch_to_tsquery('english', $1)
         ORDER BY score DESC LIMIT $3",
    )
    .bind(query)
    .bind(customer)
    .bind(limit)
    .fetch_all(&mut *c)
    .await?;
    if !hits.is_empty() {
        return Ok(hits);
    }
    // Fallback: OR-match individual words (spoken queries are often verbose).
    let words: Vec<String> = query.split(|ch: char| !ch.is_alphanumeric()).filter(|w| w.len() > 2).map(|w| w.to_lowercase()).collect();
    if words.is_empty() {
        return Ok(vec![]);
    }
    let or_query = words.join(" OR ");
    Ok(sqlx::query_as::<_, SearchHit>(
        "SELECT id, published_title AS title, left(published_body, 300) AS excerpt, (customer_id IS NOT NULL) AS customer_specific,
                ts_rank(search_tsv, websearch_to_tsquery('english', $1))::real AS score
         FROM knowledge_articles
         WHERE status = 'published' AND (customer_id IS NULL OR customer_id = $2)
           AND search_tsv @@ websearch_to_tsquery('english', $1)
         ORDER BY score DESC LIMIT $3",
    )
    .bind(or_query)
    .bind(customer)
    .bind(limit)
    .fetch_all(c)
    .await?)
}

/// Semantic search over chunk embeddings (pgvector cosine distance).
pub async fn semantic_search(c: &mut Conn, customer: Option<Uuid>, embedding: &[f32], limit: i64) -> DbResult<Vec<SearchHit>> {
    let vec_literal = format!("[{}]", embedding.iter().map(|f| f.to_string()).collect::<Vec<_>>().join(","));
    Ok(sqlx::query_as::<_, SearchHit>(
        "SELECT DISTINCT ON (a.id) a.id, a.published_title AS title, left(ch.content, 300) AS excerpt,
                (a.customer_id IS NOT NULL) AS customer_specific, (1 - (ch.embedding <=> $1::vector))::real AS score
         FROM knowledge_chunks ch JOIN knowledge_articles a ON a.id = ch.article_id AND ch.version = a.published_version
         WHERE a.status = 'published' AND ch.embedding IS NOT NULL AND (a.customer_id IS NULL OR a.customer_id = $2)
         ORDER BY a.id, ch.embedding <=> $1::vector LIMIT $3",
    )
    .bind(vec_literal)
    .bind(customer)
    .bind(limit)
    .fetch_all(c)
    .await?)
}

pub async fn chunks_missing_embeddings(c: &mut Conn, limit: i64) -> DbResult<Vec<(Uuid, String)>> {
    Ok(sqlx::query_as("SELECT id, content FROM knowledge_chunks WHERE embedding IS NULL ORDER BY created_at LIMIT $1")
        .bind(limit)
        .fetch_all(c)
        .await?)
}

pub async fn set_chunk_embedding(c: &mut Conn, id: Uuid, embedding: &[f32], model: &str) -> DbResult<()> {
    let lit = format!("[{}]", embedding.iter().map(|f| f.to_string()).collect::<Vec<_>>().join(","));
    sqlx::query("UPDATE knowledge_chunks SET embedding = $2::vector, embedding_model = $3 WHERE id = $1")
        .bind(id)
        .bind(lit)
        .bind(model)
        .execute(c)
        .await?;
    Ok(())
}

/// Published content of an article, enforcing the same customer visibility rule as search.
pub async fn published_content(c: &mut Conn, customer: Option<Uuid>, id: Uuid) -> DbResult<Option<(String, String)>> {
    Ok(sqlx::query_as(
        "SELECT published_title, published_body FROM knowledge_articles
         WHERE id = $1 AND status = 'published' AND (customer_id IS NULL OR customer_id = $2)",
    )
    .bind(id)
    .bind(customer)
    .fetch_optional(c)
    .await?)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn chunks() {
        let text = (0..10).map(|i| format!("Paragraph {i} {}", "x".repeat(300))).collect::<Vec<_>>().join("\n\n");
        let ch = chunk_text(&text, 1200);
        assert!(ch.len() >= 3);
        assert!(ch.iter().all(|c| c.len() <= 1200));
    }
}
