use crate::templates::ErrorPage;
use askama::Template;
use axum::{
    extract::Request,
    http::{StatusCode, header::InvalidHeaderValue},
    middleware::Next,
    response::{Html, IntoResponse, Redirect, Response},
};
use thiserror::Error;

#[derive(Error, Debug)]
pub enum AppError {
    #[error("Database error: {0}")]
    Database(#[from] sqlx::Error),

    #[error("Template render error: {0}")]
    Template(#[from] askama::Error),

    #[error("Invalid header value: {0}")]
    InvalidHeader(#[from] InvalidHeaderValue),

    #[error("Session error: {0}")]
    Session(#[from] tower_sessions::session::Error),

    #[error("Not authenticated")]
    Unauthorized,

    #[error("Resource not found: {0}")]
    NotFound(String),

    #[error("Bad request: {0}")]
    BadRequest(String),
}

/// Der Satz für den Menschen, damit `error_pages` ihn in eine Seite setzen kann.
#[derive(Clone)]
struct UserMessage(String);

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let (status, message) = match self {
            AppError::NotFound(message) => (StatusCode::NOT_FOUND, message),
            AppError::BadRequest(message) => (StatusCode::BAD_REQUEST, message),
            AppError::Unauthorized => (StatusCode::UNAUTHORIZED, "Wähle zuerst dein Profil.".into()),
            internal => {
                tracing::error!("{internal}");
                let message = "Das hat nicht geklappt. Versuch es gleich noch einmal.";
                (StatusCode::INTERNAL_SERVER_ERROR, message.into())
            }
        };
        let mut response = (status, message.clone()).into_response();
        response.extensions_mut().insert(UserMessage(message));
        response
    }
}

/// HTMX bekommt den Fehlersatz als Text, ein Seitenaufruf eine ganze Seite.
/// Ohne Anmeldung geht es zur Profilwahl.
pub async fn error_pages(request: Request, next: Next) -> Response {
    let line = format!("{} {}", request.method(), request.uri().path());
    let from_htmx = request.headers().contains_key("HX-Request");
    let response = next.run(request).await;
    let status = response.status();
    if !line.contains(" /static/") && !line.ends_with(" /health") {
        tracing::info!("{} {line}", status.as_u16());
    }
    let Some(UserMessage(message)) = response.extensions().get().cloned() else { return response };
    if from_htmx {
        return response;
    }
    if status == StatusCode::UNAUTHORIZED {
        return Redirect::to("/users").into_response();
    }
    let page = ErrorPage { status_code: status.as_u16(), message, current_user: None };
    match page.render() {
        Ok(html) => (status, Html(html)).into_response(),
        Err(_) => response,
    }
}

pub async fn unknown_page() -> AppError {
    AppError::NotFound("Diese Seite gibt es nicht.".into())
}
