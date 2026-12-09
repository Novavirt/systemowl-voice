//! Registration, login, sessions, email verification, password reset, invitations.

use crate::auth::{AuthUser, SESSION_COOKIE, client_ip, password};
use crate::error::{ApiError, ApiResult};
use crate::mail::Email;
use crate::state::AppState;
use axum::extract::{Path, State};
use axum::http::request::Parts;
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use axum_extra::extract::CookieJar;
use axum_extra::extract::cookie::{Cookie, SameSite};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::time::Duration;
use systemowl_database::repo::{auth as repo, orgs, usage};
use systemowl_database::tokens::{hash_token, random_token};
use systemowl_domain::OrgId;
use uuid::Uuid;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/auth/register", post(register))
        .route("/auth/login", post(login))
        .route("/auth/logout", post(logout))
        .route("/auth/me", get(me))
        .route("/auth/verify-email", post(verify_email))
        .route("/auth/resend-verification", post(resend_verification))
        .route("/auth/password-reset/request", post(reset_request))
        .route("/auth/password-reset/confirm", post(reset_confirm))
        .route("/auth/change-password", post(change_password))
        .route("/auth/sessions", get(sessions))
        .route("/auth/sessions/{id}", delete(revoke_session))
        .route("/auth/sessions/revoke-others", post(revoke_others))
        .route("/invitations/accept", post(accept_invitation))
}

/// Extracts the client IP for rate limiting.
pub struct ClientIp(pub String);

impl axum::extract::FromRequestParts<AppState> for ClientIp {
    type Rejection = ApiError;
    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Self::Rejection> {
        Ok(ClientIp(client_ip(parts, state.cfg.trust_proxy).unwrap_or_else(|| "unknown".into())))
    }
}

#[derive(Serialize, utoipa::ToSchema)]
pub struct MeResponse {
    #[schema(value_type = String)]
    pub user_id: Uuid,
    pub email: String,
    pub display_name: String,
    pub email_verified: bool,
    pub is_platform_admin: bool,
    pub csrf_token: String,
    pub memberships: Vec<orgs::MembershipRow>,
}

async fn me_response(state: &AppState, user_id: Uuid, csrf: String) -> ApiResult<MeResponse> {
    let mut tx = state.db.global_tx().await?;
    let u = repo::user_by_id(&mut tx, user_id).await?.ok_or(ApiError::Unauthorized)?;
    let memberships = orgs::memberships_for_user(&mut tx, user_id).await?;
    Ok(MeResponse {
        user_id,
        email: u.email,
        display_name: u.display_name,
        email_verified: u.email_verified_at.is_some(),
        is_platform_admin: u.is_platform_admin,
        csrf_token: csrf,
        memberships,
    })
}

fn session_cookie(state: &AppState, token: String) -> Cookie<'static> {
    Cookie::build((SESSION_COOKIE, token))
        .http_only(true)
        .secure(state.cfg.cookie_secure)
        .same_site(SameSite::Strict)
        .path("/")
        .max_age(time_duration(state.cfg.session_ttl_hours))
        .build()
}

fn time_duration(hours: i64) -> time::Duration {
    time::Duration::hours(hours)
}

async fn start_session(state: &AppState, jar: CookieJar, user_id: Uuid, ip: &str, ua: Option<&str>) -> ApiResult<(CookieJar, String)> {
    let token = random_token();
    let csrf = random_token();
    let mut tx = state.db.global_tx().await?;
    repo::create_session(&mut tx, user_id, &hash_token(&token), &csrf, chrono::Duration::hours(state.cfg.session_ttl_hours), Some(ip), ua)
        .await?;
    tx.commit().await.map_err(|e| ApiError::Internal(e.to_string()))?;
    Ok((jar.add(session_cookie(state, token)), csrf))
}

fn valid_email(e: &str) -> bool {
    let e = e.trim();
    e.len() <= 254 && e.split_once('@').is_some_and(|(l, d)| !l.is_empty() && d.contains('.') && !d.starts_with('.') && !e.contains(' '))
}

async fn send_verification(state: &AppState, user_id: Uuid, email: &str) -> ApiResult<()> {
    let token = random_token();
    let mut tx = state.db.global_tx().await?;
    repo::create_email_token(&mut tx, user_id, "verify_email", &hash_token(&token), chrono::Duration::hours(48)).await?;
    tx.commit().await.map_err(|e| ApiError::Internal(e.to_string()))?;
    let link = format!("{}/verify-email?token={token}", state.cfg.public_base_url);
    let _ = state
        .mailer
        .send(Email {
            to: email.into(),
            subject: "Verify your SystemOwl Voice email".into(),
            body: format!("Confirm your email address:\n\n{link}\n\nThis link expires in 48 hours."),
        })
        .await;
    Ok(())
}

#[derive(Deserialize, utoipa::ToSchema)]
pub struct RegisterRequest {
    pub email: String,
    pub password: String,
    pub display_name: String,
    pub organization_name: String,
    /// `msp` or `internal_it`.
    pub organization_kind: String,
    #[serde(default = "default_tz")]
    pub timezone: String,
}

fn default_tz() -> String {
    "America/New_York".into()
}

fn slugify(s: &str) -> String {
    let mut out = String::new();
    for c in s.to_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_matches('-').chars().take(40).collect()
}

async fn register(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    jar: CookieJar,
    Json(r): Json<RegisterRequest>,
) -> ApiResult<(CookieJar, Json<MeResponse>)> {
    if !state.cfg.allow_registration {
        return Err(ApiError::Forbidden);
    }
    if !state.limiter.check(&format!("register:{ip}"), 5, Duration::from_secs(3600)) {
        return Err(ApiError::RateLimited);
    }
    if !valid_email(&r.email) {
        return Err(ApiError::BadRequest("A valid email address is required.".into()));
    }
    password::validate(&r.password, &r.email).map_err(ApiError::BadRequest)?;
    if r.display_name.trim().is_empty() || r.organization_name.trim().len() < 2 || r.organization_name.len() > 120 {
        return Err(ApiError::BadRequest("Name and organization name are required.".into()));
    }
    if !matches!(r.organization_kind.as_str(), "msp" | "internal_it") {
        return Err(ApiError::BadRequest("organization_kind must be 'msp' or 'internal_it'.".into()));
    }
    if jiff::tz::TimeZone::get(&r.timezone).is_err() {
        return Err(ApiError::BadRequest("Unknown time zone.".into()));
    }
    let hash = password::hash(&r.password).map_err(ApiError::Internal)?;
    let mut tx = state.db.global_tx().await?;
    if repo::user_by_email(&mut tx, &r.email).await?.is_some() {
        return Err(ApiError::Conflict("An account with this email already exists.".into()));
    }
    let user = repo::create_user(&mut tx, &r.email, &r.display_name, &hash).await?;
    tx.commit().await.map_err(|e| ApiError::Internal(e.to_string()))?;

    let org_id = Uuid::now_v7();
    let mut tx = state.db.tenant_tx(OrgId(org_id)).await?;
    let slug = format!("{}-{}", slugify(&r.organization_name), &org_id.simple().to_string()[26..]);
    let org = orgs::create_org(&mut tx, org_id, &r.organization_name, &slug, &r.organization_kind, false).await?;
    orgs::add_member(&mut tx, org_id, user.id, "organization_owner").await?;
    orgs::bootstrap_org(&mut tx, &org, &r.timezone).await?;
    usage::audit(
        &mut tx,
        usage::AuditEntry {
            org: Some(org_id),
            actor_kind: "user",
            actor_user_id: Some(user.id),
            action: "organization.created",
            target_type: Some("organization"),
            target_id: Some(org_id.to_string()),
            metadata: json!({"kind": r.organization_kind}),
            ip: Some(&ip),
        },
    )
    .await?;
    tx.commit().await.map_err(|e| ApiError::Internal(e.to_string()))?;

    send_verification(&state, user.id, &user.email).await?;
    let (jar, csrf) = start_session(&state, jar, user.id, &ip, None).await?;
    Ok((jar, Json(me_response(&state, user.id, csrf).await?)))
}

#[derive(Deserialize, utoipa::ToSchema)]
pub struct LoginRequest {
    pub email: String,
    pub password: String,
}

async fn login(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    jar: CookieJar,
    Json(r): Json<LoginRequest>,
) -> ApiResult<(CookieJar, Json<MeResponse>)> {
    if !state.limiter.check(&format!("login-ip:{ip}"), 20, Duration::from_secs(900))
        || !state.limiter.check(&format!("login-email:{}", r.email.to_lowercase()), 10, Duration::from_secs(900))
    {
        return Err(ApiError::RateLimited);
    }
    let invalid = || ApiError::BadRequest("Invalid email or password.".into());
    let mut tx = state.db.global_tx().await?;
    let Some(user) = repo::user_by_email(&mut tx, &r.email).await? else {
        password::dummy_verify(&r.password);
        return Err(invalid());
    };
    if user.disabled_at.is_some() || user.locked_until.is_some_and(|t| t > chrono::Utc::now()) {
        password::dummy_verify(&r.password);
        return Err(invalid());
    }
    if !password::verify(&r.password, &user.password_hash) {
        repo::record_login_failure(&mut tx, user.id).await?;
        tx.commit().await.map_err(|e| ApiError::Internal(e.to_string()))?;
        return Err(invalid());
    }
    repo::record_login_success(&mut tx, user.id).await?;
    tx.commit().await.map_err(|e| ApiError::Internal(e.to_string()))?;
    let (jar, csrf) = start_session(&state, jar, user.id, &ip, None).await?;
    Ok((jar, Json(me_response(&state, user.id, csrf).await?)))
}

async fn logout(State(state): State<AppState>, user: AuthUser, jar: CookieJar) -> ApiResult<(CookieJar, Json<serde_json::Value>)> {
    let mut tx = state.db.global_tx().await?;
    repo::revoke_session(&mut tx, user.user_id, user.session_id).await?;
    tx.commit().await.map_err(|e| ApiError::Internal(e.to_string()))?;
    Ok((jar.remove(Cookie::build(SESSION_COOKIE).path("/").build()), Json(json!({"ok": true}))))
}

async fn me(State(state): State<AppState>, user: AuthUser) -> ApiResult<Json<MeResponse>> {
    Ok(Json(me_response(&state, user.user_id, user.csrf_token).await?))
}

#[derive(Deserialize, utoipa::ToSchema)]
pub struct TokenRequest {
    pub token: String,
}

async fn verify_email(State(state): State<AppState>, Json(r): Json<TokenRequest>) -> ApiResult<Json<serde_json::Value>> {
    let mut tx = state.db.global_tx().await?;
    let user = repo::consume_email_token(&mut tx, "verify_email", &hash_token(&r.token))
        .await?
        .ok_or_else(|| ApiError::BadRequest("This link is invalid or has expired.".into()))?;
    repo::mark_email_verified(&mut tx, user).await?;
    tx.commit().await.map_err(|e| ApiError::Internal(e.to_string()))?;
    Ok(Json(json!({"ok": true})))
}

async fn resend_verification(State(state): State<AppState>, user: AuthUser) -> ApiResult<Json<serde_json::Value>> {
    if !state.limiter.check(&format!("resend:{}", user.user_id), 3, Duration::from_secs(3600)) {
        return Err(ApiError::RateLimited);
    }
    if !user.email_verified {
        send_verification(&state, user.user_id, &user.email).await?;
    }
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize, utoipa::ToSchema)]
pub struct ResetRequest {
    pub email: String,
}

/// Always responds identically to avoid account enumeration.
async fn reset_request(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    Json(r): Json<ResetRequest>,
) -> ApiResult<Json<serde_json::Value>> {
    if !state.limiter.check(&format!("reset-ip:{ip}"), 10, Duration::from_secs(3600))
        || !state.limiter.check(&format!("reset-email:{}", r.email.to_lowercase()), 3, Duration::from_secs(3600))
    {
        return Ok(Json(json!({"ok": true})));
    }
    let mut tx = state.db.global_tx().await?;
    if let Some(u) = repo::user_by_email(&mut tx, &r.email).await?.filter(|u| u.disabled_at.is_none()) {
        let token = random_token();
        repo::create_email_token(&mut tx, u.id, "password_reset", &hash_token(&token), chrono::Duration::minutes(30)).await?;
        tx.commit().await.map_err(|e| ApiError::Internal(e.to_string()))?;
        let link = format!("{}/reset-password?token={token}", state.cfg.public_base_url);
        let _ = state
            .mailer
            .send(Email {
                to: u.email,
                subject: "Reset your SystemOwl Voice password".into(),
                body: format!("Reset your password using this link (valid for 30 minutes):\n\n{link}\n\nIf you didn't request this, ignore this email."),
            })
            .await;
    }
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize, utoipa::ToSchema)]
pub struct ResetConfirm {
    pub token: String,
    pub password: String,
}

async fn reset_confirm(State(state): State<AppState>, Json(r): Json<ResetConfirm>) -> ApiResult<Json<serde_json::Value>> {
    let mut tx = state.db.global_tx().await?;
    let user = repo::consume_email_token(&mut tx, "password_reset", &hash_token(&r.token))
        .await?
        .ok_or_else(|| ApiError::BadRequest("This link is invalid or has expired.".into()))?;
    let u = repo::user_by_id(&mut tx, user).await?.ok_or(ApiError::NotFound)?;
    password::validate(&r.password, &u.email).map_err(ApiError::BadRequest)?;
    repo::set_password(&mut tx, user, &password::hash(&r.password).map_err(ApiError::Internal)?).await?;
    repo::revoke_all_sessions(&mut tx, user, None).await?;
    tx.commit().await.map_err(|e| ApiError::Internal(e.to_string()))?;
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize, utoipa::ToSchema)]
pub struct ChangePassword {
    pub current_password: String,
    pub new_password: String,
}

async fn change_password(
    State(state): State<AppState>,
    user: AuthUser,
    Json(r): Json<ChangePassword>,
) -> ApiResult<Json<serde_json::Value>> {
    let mut tx = state.db.global_tx().await?;
    let u = repo::user_by_id(&mut tx, user.user_id).await?.ok_or(ApiError::Unauthorized)?;
    if !password::verify(&r.current_password, &u.password_hash) {
        return Err(ApiError::BadRequest("Current password is incorrect.".into()));
    }
    password::validate(&r.new_password, &u.email).map_err(ApiError::BadRequest)?;
    repo::set_password(&mut tx, u.id, &password::hash(&r.new_password).map_err(ApiError::Internal)?).await?;
    repo::revoke_all_sessions(&mut tx, u.id, Some(user.session_id)).await?;
    tx.commit().await.map_err(|e| ApiError::Internal(e.to_string()))?;
    Ok(Json(json!({"ok": true})))
}

async fn sessions(State(state): State<AppState>, user: AuthUser) -> ApiResult<Json<Vec<repo::SessionInfo>>> {
    let mut tx = state.db.global_tx().await?;
    Ok(Json(repo::list_sessions(&mut tx, user.user_id).await?))
}

async fn revoke_session(State(state): State<AppState>, user: AuthUser, Path(id): Path<Uuid>) -> ApiResult<Json<serde_json::Value>> {
    let mut tx = state.db.global_tx().await?;
    let ok = repo::revoke_session(&mut tx, user.user_id, id).await?;
    tx.commit().await.map_err(|e| ApiError::Internal(e.to_string()))?;
    if ok { Ok(Json(json!({"ok": true}))) } else { Err(ApiError::NotFound) }
}

async fn revoke_others(State(state): State<AppState>, user: AuthUser) -> ApiResult<Json<serde_json::Value>> {
    let mut tx = state.db.global_tx().await?;
    let n = repo::revoke_all_sessions(&mut tx, user.user_id, Some(user.session_id)).await?;
    tx.commit().await.map_err(|e| ApiError::Internal(e.to_string()))?;
    Ok(Json(json!({"ok": true, "revoked": n})))
}

async fn accept_invitation(
    State(state): State<AppState>,
    user: AuthUser,
    Json(r): Json<TokenRequest>,
) -> ApiResult<Json<serde_json::Value>> {
    let mut tx = state.db.global_tx().await?;
    let (org, role) = repo::accept_invitation(&mut tx, &hash_token(&r.token), user.user_id, &user.email)
        .await?
        .ok_or_else(|| ApiError::BadRequest("This invitation is invalid, expired, or for a different email address.".into()))?;
    tx.commit().await.map_err(|e| ApiError::Internal(e.to_string()))?;
    let mut atx = state.db.tenant_tx(OrgId(org)).await?;
    usage::audit(
        &mut atx,
        usage::AuditEntry {
            org: Some(org),
            actor_kind: "user",
            actor_user_id: Some(user.user_id),
            action: "member.joined",
            target_type: Some("user"),
            target_id: Some(user.user_id.to_string()),
            metadata: json!({"role": role}),
            ip: user.ip.as_deref(),
        },
    )
    .await?;
    atx.commit().await.map_err(|e| ApiError::Internal(e.to_string()))?;
    Ok(Json(json!({"ok": true, "organization_id": org, "role": role})))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn helpers() {
        assert_eq!(slugify("FringeIT, LLC!"), "fringeit-llc");
        assert!(valid_email("a@b.co"));
        assert!(!valid_email("a@b"));
        assert!(!valid_email("a b@c.com"));
    }
}
