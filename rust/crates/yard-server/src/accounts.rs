//! The web side of accounts: signing in and out, the gate every request
//! under /api passes when accounts are on, what the game's agent tells about
//! players, and what administrators set. The rules themselves are in
//! [`crate::auth`].

use crate::app::{agent_allowed, blocking, ApiError, AppState, ImportParams, ScaleParams, UploadParams};
use crate::auth::{cookie_of, Access, Me, Presence, Settings, Viewer, LINK_MINUTES};
use axum::body::Bytes;
use axum::extract::{Path as UrlPath, Query, Request, State};
use axum::http::{header, HeaderMap, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{delete, get, post, put};
use axum::{Extension, Json, Router};
use serde::Deserialize;
use std::sync::Arc;
use yard_core::api::{AdminView, ImportResult, JobStarted, LinkCode, NewDesign, Summary, ToPlayer};

type App = State<Arc<AppState>>;
type Who = Option<Extension<Viewer>>;

pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/auth/me", get(me))
        .route("/api/auth/login", post(login))
        .route("/api/auth/logout", post(logout))
        .route("/api/auth/email", post(email_link))
        .route("/api/auth/add-email", post(add_email))
        .route("/api/auth/password", post(set_password))
        .route("/api/auth/code", post(link_code))
        .route("/api/auth/page-code", post(page_code))
        .route("/api/auth/claim", post(claim_code))
        .route("/auth/link/{token}", get(follow_link))
        .route("/api/sync/players", post(players))
        .route("/api/sync/login-link", post(login_link))
        .route("/api/sync/link-player", post(link_player))
        .route("/api/admin", get(admin))
        .route("/api/admin/settings", put(admin_settings))
        .route("/api/admin/mail", put(admin_mail).delete(admin_mail_off))
        .route("/api/admin/mail/test", post(admin_mail_test))
        .route("/api/admin/users/{id}", delete(admin_remove_user))
        .route("/api/admin/designs/{id}/owner", post(admin_owner))
}

fn refuse(status: StatusCode, why: impl Into<String>) -> Response {
    ApiError(status, why.into()).into_response()
}

fn bad(why: String) -> ApiError {
    ApiError(StatusCode::BAD_REQUEST, why)
}

/// Every request passes here. With accounts off, or for the page's own
/// files, straight through. Otherwise the request must come from a signed-in
/// account with a player in the game, allowed to do what it asks; who it is
/// goes along with the request for the handlers that care.
pub async fn gate(State(state): App, mut request: Request, next: Next) -> Response {
    let auth = &state.auth;
    let path = request.uri().path().to_string();
    if !auth.enabled() || !path.starts_with("/api/") || path.starts_with("/api/auth/") {
        return next.run(request).await;
    }
    // The game's agent: known by the shared secret, which must be set.
    if path.starts_with("/api/sync") && state.sync_token.is_some() && agent_allowed(&state, request.headers()).is_ok() {
        return next.run(request).await;
    }
    let viewer = match auth.viewer(&cookie_of(request.headers())) {
        Ok(viewer) => viewer,
        Err(true) => return refuse(StatusCode::FORBIDDEN, "Link your player in the game to this account first."),
        Err(false) => return refuse(StatusCode::UNAUTHORIZED, "Sign in first."),
    };
    if let Err(why) = allowed(&state, &viewer, request.method(), &path, request.uri().query().unwrap_or("")) {
        return refuse(StatusCode::FORBIDDEN, why);
    }
    request.extensions_mut().insert(viewer);
    next.run(request).await
}

/// Whether this viewer may make this request, or why not.
fn allowed(state: &AppState, viewer: &Viewer, method: &Method, path: &str, query: &str) -> Result<(), String> {
    let auth = &state.auth;
    if viewer.admin {
        return Ok(());
    }
    let s = auth.settings();
    let reading = method == Method::GET || method == Method::HEAD;
    let need = |design: &str, least: Access| {
        let have = auth.access(Some(viewer), design);
        if have >= least {
            Ok(())
        } else if have == Access::None {
            Err("That design is not yours to see.".to_string())
        } else if least == Access::Own {
            Err("Only the design's owner or an administrator can do that.".to_string())
        } else {
            Err("You can look at that design but not change it.".to_string())
        }
    };
    let may = |on: bool, what: &str| if on { Ok(()) } else { Err(format!("This shipyard's administrators have turned off {what} for players.")) };
    // An upload in a design's place changes that design.
    let replaced = || query.split('&').find_map(|pair| pair.strip_prefix("replace=")).filter(|id| !id.is_empty()).map_or(Ok(()), |id| need(id, Access::Edit));
    let parts: Vec<&str> = path.trim_start_matches("/api/").split('/').collect();
    match parts.as_slice() {
        ["admin", ..] => Err("That is for administrators.".into()),
        // Only the game's agent says these things.
        ["sync", "players" | "login-link" | "link-player" | "report" | "blueprints" | "done", ..] => Err("That is for the game's agent.".into()),
        ["sync", "yards", "take" | "given" | "trouble"] => Err("That is for the game's agent.".into()),
        ["sync", "yards", "bring"] => may(s.sync, "the exchange with the game").and_then(|()| may(s.create, "starting and uploading designs")),
        ["sync", "designs", ..] => Err("That is for the game's agent.".into()),
        ["designs"] if reading => Ok(()),
        ["designs"] | ["designs", "new"] => may(s.create, "starting and uploading designs").and_then(|()| replaced()),
        ["designs", "import" | "import-job" | "import-preview"] => may(s.import, "making designs from 3D models").and_then(|()| replaced()),
        ["designs", id, rest @ ..] => match rest {
            _ if reading => need(id, Access::See),
            [] if method == Method::DELETE => may(s.delete, "deleting designs").and_then(|()| need(id, Access::Own)),
            ["history", _, "copy"] => may(s.create, "starting and uploading designs").and_then(|()| need(id, Access::See)),
            ["scale-job"] => may(s.create, "starting and uploading designs").and_then(|()| need(id, Access::See)),
            ["rename"] => need(id, Access::Own),
            ["chat", ..] => may(s.assistant, "the assistant").and_then(|()| need(id, Access::Edit)),
            ["sync", ..] | ["yard"] | ["yard", "push"] => may(s.sync, "the exchange with the game").and_then(|()| need(id, Access::Edit)),
            _ => need(id, Access::Edit),
        },
        _ => Ok(()),
    }
}

/// A design made by this request is the asker's.
fn claim(state: &AppState, who: &Who, design: &str) {
    if let Some(Extension(viewer)) = who {
        state.auth.own_if_free(design, &viewer.player);
    }
}

/// A design a background job makes is the asker's, once it is there.
fn claim_when_made(state: &Arc<AppState>, who: &Who, job: &str) {
    let (Some(Extension(viewer)), Some(job)) = (who, state.jobs.get(job)) else { return };
    let (state, player) = (state.clone(), viewer.player.clone());
    tokio::spawn(async move {
        loop {
            let status = job.status();
            if let Some(design) = &status.design {
                state.auth.own_if_free(design, &player);
            }
            if status.state != yard_core::api::JobState::Running {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        }
    });
}

pub async fn new_design(who: Who, state: App, body: Json<NewDesign>) -> Result<Json<Summary>, ApiError> {
    let app = state.0.clone();
    let mut made = crate::app::new_design(state, body).await?;
    claim(&app, &who, &made.0.id);
    made.0.owner = app.auth.owner(&made.0.id).filter(|_| app.auth.enabled());
    Ok(made)
}

pub async fn upload_design(who: Who, state: App, params: Query<UploadParams>, body: Bytes) -> Result<Json<Summary>, ApiError> {
    let app = state.0.clone();
    let made = crate::app::upload_design(state, params, body).await?;
    claim(&app, &who, &made.0.id);
    Ok(made)
}

pub async fn import_model(who: Who, state: App, params: Query<ImportParams>, body: Bytes) -> Result<Json<ImportResult>, ApiError> {
    let app = state.0.clone();
    let made = crate::app::import_model(state, params, body).await?;
    claim(&app, &who, &made.0.summary.id);
    Ok(made)
}

pub async fn import_job(who: Who, state: App, params: Query<ImportParams>, body: Bytes) -> Result<Json<JobStarted>, ApiError> {
    let app = state.0.clone();
    let started = crate::app::import_job(state, params, body).await?;
    claim_when_made(&app, &who, &started.0.job);
    Ok(started)
}

pub async fn scale_job(who: Who, state: App, id: UrlPath<String>, params: Query<ScaleParams>) -> Result<Json<JobStarted>, ApiError> {
    let app = state.0.clone();
    let started = crate::app::scale_job(state, id, params).await?;
    claim_when_made(&app, &who, &started.0.job);
    Ok(started)
}

pub async fn copy_version(who: Who, state: App, at: UrlPath<(String, u64)>) -> Result<Json<Summary>, ApiError> {
    let app = state.0.clone();
    let made = crate::app::copy_version(state, at).await?;
    claim(&app, &who, &made.0.id);
    Ok(made)
}

// ---- signing in ----

async fn me(State(state): App, headers: HeaderMap) -> Json<Me> {
    Json(state.auth.me(&cookie_of(&headers)))
}

fn signed_in(state: &AppState, session: &str) -> Response {
    ([(header::SET_COOKIE, state.auth.cookie(session))], Json(state.auth.me(session))).into_response()
}

#[derive(Deserialize)]
struct Login {
    /// An email address or a player's name.
    name: String,
    password: String,
}

async fn login(State(state): App, Json(login): Json<Login>) -> Result<Response, ApiError> {
    // Checking a password is slow on purpose.
    blocking(move || {
        let session = state.auth.sign_in(&login.name, &login.password).map_err(|why| ApiError(StatusCode::FORBIDDEN, why))?;
        Ok(signed_in(&state, &session))
    })
    .await
}

async fn logout(State(state): App, headers: HeaderMap) -> Response {
    state.auth.sign_out(&cookie_of(&headers));
    ([(header::SET_COOKIE, state.auth.cookie(""))], StatusCode::NO_CONTENT).into_response()
}

#[derive(Deserialize)]
struct Address {
    email: String,
}

fn mail_on(state: &AppState) -> Result<(), ApiError> {
    if state.auth.mail().is_some() {
        Ok(())
    } else {
        Err(ApiError(StatusCode::NOT_IMPLEMENTED, "This shipyard sends no email. Sign in from the game: type /shipyard in its chat.".into()))
    }
}

/// Sends a sign-in link. The answer is the same whether or not the address
/// has an account.
async fn email_link(State(state): App, Json(address): Json<Address>) -> Result<StatusCode, ApiError> {
    mail_on(&state)?;
    blocking(move || state.auth.email_link(&address.email).map(|()| StatusCode::NO_CONTENT).map_err(bad)).await
}

async fn add_email(State(state): App, headers: HeaderMap, Json(address): Json<Address>) -> Result<StatusCode, ApiError> {
    mail_on(&state)?;
    let session = cookie_of(&headers);
    blocking(move || state.auth.add_email(&session, &address.email).map(|()| StatusCode::NO_CONTENT).map_err(bad)).await
}

#[derive(Deserialize)]
struct NewPassword {
    password: String,
}

async fn set_password(State(state): App, headers: HeaderMap, Json(new): Json<NewPassword>) -> Result<StatusCode, ApiError> {
    let session = cookie_of(&headers);
    blocking(move || state.auth.set_password(&session, &new.password).map(|()| StatusCode::NO_CONTENT).map_err(bad)).await
}

async fn link_code(State(state): App, headers: HeaderMap) -> Result<Json<LinkCode>, ApiError> {
    let code = state.auth.link_code(&cookie_of(&headers)).map_err(|why| ApiError(StatusCode::UNAUTHORIZED, why))?;
    Ok(Json(LinkCode { code, minutes: LINK_MINUTES, secret: None }))
}

/// A code for the sign-in page: the player who types it in the game is
/// signed in on the browser that shows it.
async fn page_code(State(state): App) -> Json<LinkCode> {
    let (code, secret) = state.auth.page_code();
    Json(LinkCode { code, minutes: LINK_MINUTES, secret: Some(secret) })
}

#[derive(Deserialize)]
struct Claim {
    secret: String,
}

/// The sign-in page asking whether its code was typed: signed in, not yet
/// (204), or the code is no more (410).
async fn claim_code(State(state): App, Json(claim): Json<Claim>) -> Response {
    match state.auth.claim(&claim.secret) {
        Ok(Some(session)) => signed_in(&state, &session),
        Ok(None) => StatusCode::NO_CONTENT.into_response(),
        Err(why) => ApiError(StatusCode::GONE, why).into_response(),
    }
}

/// A link from the game or from an email: signs the browser in and goes to
/// the shipyard, or says why not.
async fn follow_link(State(state): App, UrlPath(token): UrlPath<String>) -> Response {
    match state.auth.follow_link(&token) {
        Ok(session) => ([(header::SET_COOKIE, state.auth.cookie(&session))], Redirect::to("/")).into_response(),
        Err(why) => {
            let why = why.replace('&', "&amp;").replace('<', "&lt;");
            (StatusCode::GONE, Html(format!("<!doctype html><meta charset=utf-8><title>Shipyard</title><body style=\"font:16px system-ui;background:#0d1014;color:#d7dde6;padding:3em;max-width:36em\"><h1>That link does not work</h1><p>{why}</p><p><a style=\"color:#4fa3ff\" href=\"/\">To the shipyard</a></p>"))).into_response()
        }
    }
}

// ---- the game's agent ----

/// These need the shared secret to be set: without one, anybody could ask
/// for a link that signs them in as any player.
fn agent_only(state: &AppState, headers: &HeaderMap) -> Result<(), ApiError> {
    if state.sync_token.is_none() {
        return Err(ApiError(StatusCode::FORBIDDEN, "This shipyard has no sync secret set (YARD_SYNC_TOKEN), so it takes no word about players.".into()));
    }
    agent_allowed(state, headers)
}

async fn players(State(state): App, headers: HeaderMap, Json(presence): Json<Presence>) -> Result<StatusCode, ApiError> {
    agent_only(&state, &headers)?;
    state.auth.heard(presence);
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct ForPlayer {
    player: String,
    #[serde(default)]
    code: String,
}

async fn login_link(State(state): App, headers: HeaderMap, Json(ask): Json<ForPlayer>) -> Result<Json<ToPlayer>, ApiError> {
    agent_only(&state, &headers)?;
    if !state.auth.enabled() {
        return Ok(Json(ToPlayer { url: state.auth.config.public_url.clone().unwrap_or_default(), message: "This shipyard is open to everyone: no sign-in is needed.".into() }));
    }
    let url = state.auth.player_link(&ask.player).map_err(|why| ApiError(StatusCode::CONFLICT, why))?;
    Ok(Json(ToPlayer { url, message: format!("Open this link to use the shipyard as {}. It works once, for {LINK_MINUTES} minutes.", ask.player) }))
}

async fn link_player(State(state): App, headers: HeaderMap, Json(ask): Json<ForPlayer>) -> Result<Json<ToPlayer>, ApiError> {
    agent_only(&state, &headers)?;
    let message = state.auth.link_player(&ask.player, &ask.code).map_err(|why| ApiError(StatusCode::CONFLICT, why))?;
    Ok(Json(ToPlayer { url: String::new(), message }))
}

// ---- administrators ----

async fn admin(State(state): App) -> Json<AdminView> {
    let unowned = state.store.list().iter().filter(|s| state.auth.owner(&s.id).is_none()).count();
    Json(AdminView { settings: state.auth.settings(), users: state.auth.users(), admins: state.auth.config.admins.clone(), unowned, mail: state.auth.mail_view() })
}

async fn admin_settings(State(state): App, Json(settings): Json<Settings>) -> Json<Settings> {
    state.auth.set_settings(settings);
    Json(state.auth.settings())
}

async fn admin_mail(State(state): App, Json(change): Json<yard_core::api::MailChange>) -> Result<Json<yard_core::api::MailView>, ApiError> {
    state.auth.set_mail(change).map_err(bad)?;
    Ok(Json(state.auth.mail_view()))
}

async fn admin_mail_off(State(state): App) -> Json<yard_core::api::MailView> {
    state.auth.clear_mail();
    Json(state.auth.mail_view())
}

/// Sends a test mail, and says what the mail server said if it did not leave.
async fn admin_mail_test(State(state): App, Json(to): Json<Address>) -> Result<StatusCode, ApiError> {
    blocking(move || state.auth.test_mail(&to.email).map(|()| StatusCode::NO_CONTENT).map_err(|why| ApiError(StatusCode::BAD_GATEWAY, why))).await
}

async fn admin_remove_user(State(state): App, UrlPath(id): UrlPath<String>) -> StatusCode {
    if state.auth.remove_user(&id) { StatusCode::NO_CONTENT } else { StatusCode::NOT_FOUND }
}

#[derive(Deserialize)]
struct NewOwner {
    /// The player's name; nothing to make the design nobody's.
    #[serde(default)]
    player: Option<String>,
}

async fn admin_owner(State(state): App, UrlPath(id): UrlPath<String>, Json(new): Json<NewOwner>) -> Result<StatusCode, ApiError> {
    if state.store.summary(&id).is_none() {
        return Err(ApiError(StatusCode::NOT_FOUND, "No such design.".into()));
    }
    match new.player.map(|p| p.trim().to_string()).filter(|p| !p.is_empty()) {
        Some(player) => state.auth.own(&id, &player),
        None => state.auth.disown(&id),
    }
    Ok(StatusCode::NO_CONTENT)
}
