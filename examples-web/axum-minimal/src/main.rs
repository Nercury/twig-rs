//! The smallest useful twig-rs app on axum: one shared `Environment`, one route, template errors as a 500.
//! `cargo run -p example-axum-minimal`, then open http://127.0.0.1:3000/?name=you

use std::collections::HashMap;

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Response};
use axum::{Router, routing::get};
use twig::{Environment, EnvironmentOptions, FilesystemLoader, context};

/// A template error as a response (the orphan rule rules out `impl IntoResponse for twig::Error`).
struct AppError(twig::Error);

impl From<twig::Error> for AppError {
    fn from(error: twig::Error) -> Self {
        AppError(error)
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        // `{:#}` is the report with the template lines around the error
        eprintln!("{:#}", self.0);
        (StatusCode::INTERNAL_SERVER_ERROR, "Internal Server Error").into_response()
    }
}

async fn hello(
    State(env): State<Environment>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Html<String>, AppError> {
    let name = query.get("name").map_or("world", String::as_str);
    Ok(Html(
        env.render("minimal/hello.html.twig", context! { name })?,
    ))
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let loader = FilesystemLoader::new([concat!(env!("CARGO_MANIFEST_DIR"), "/../templates")])?;
    // debug builds: `auto_reload` (it follows `debug`) compiles edited templates again on the next request
    let env = Environment::with_options(
        loader,
        EnvironmentOptions {
            debug: cfg!(debug_assertions),
            ..Default::default()
        },
    );
    // an `Environment` is a cheap handle (an `Arc`): it is the state as it is
    let app = Router::new().route("/", get(hello)).with_state(env);
    let port = std::env::var("PORT").unwrap_or_else(|_| "3000".into());
    let listener = tokio::net::TcpListener::bind(format!("127.0.0.1:{port}")).await?;
    axum::serve(listener, app).await?;
    Ok(())
}
