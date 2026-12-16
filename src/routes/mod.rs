pub mod agents;
pub mod sessions;

use crate::state::AppState;
use axum::extract::{Request, State};
use axum::http::{StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{Html, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{Value, json};

pub fn build_router(state: AppState) -> Router {
    let protected = Router::new()
        .route(
            "/agents",
            get(agents::list_agents).post(agents::register_agent),
        )
        .route(
            "/agents/{id}",
            get(agents::get_agent)
                .put(agents::update_agent)
                .delete(agents::delete_agent),
        )
        .route("/agents/{id}/login", post(agents::start_agent_login))
        .route("/agents/logins/{login_id}", get(agents::get_login_status))
        .route(
            "/agents/logins/{login_id}/input",
            post(agents::send_login_input),
        )
        .route(
            "/sessions",
            get(sessions::list_sessions).post(sessions::create_session),
        )
        .route(
            "/sessions/{id}",
            get(sessions::get_session).delete(sessions::delete_session),
        )
        .route("/sessions/{id}/prompt", post(sessions::send_prompt))
        .route("/sessions/{id}/cancel", post(sessions::cancel_prompt))
        .route("/sessions/{id}/history", get(sessions::get_session_history))
        .route("/sessions/{id}/events", get(sessions::stream_events))
        .route(
            "/sessions/{id}/permissions/{perm_id}",
            post(sessions::resolve_permission),
        )
        .route("/sessions/{id}/repos/status", get(sessions::repo_statuses))
        .layer(middleware::from_fn_with_state(state.clone(), auth_middleware));

    Router::new()
        .route("/", get(ui_index))
        .route("/health", get(health))
        .merge(protected)
        .with_state(state)
}

async fn ui_index() -> Html<&'static str> {
    Html(include_str!("../../static/index.html"))
}

async fn health() -> Json<Value> {
    Json(json!({ "status": "ok" }))
}

async fn auth_middleware(
    State(state): State<AppState>,
    req: Request,
    next: Next,
) -> Result<Response, StatusCode> {
    let Some(expected) = &state.config.api_key else {
        return Ok(next.run(req).await);
    };

    let provided = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "));

    if provided == Some(expected.as_str()) {
        Ok(next.run(req).await)
    } else {
        Err(StatusCode::UNAUTHORIZED)
    }
}
