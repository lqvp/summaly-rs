mod config;
mod plugins;
mod scrape;
mod summary;

use crate::{config::Config, scrape::Summarizer};
use axum::{
    Json, Router,
    extract::{Query, State},
    http::{HeaderValue, StatusCode, header::CACHE_CONTROL},
    response::{IntoResponse, Response},
    routing::get,
};
use clap::Parser;
use serde::Deserialize;
use std::path::PathBuf;

#[derive(Parser)]
#[command(version, about = "Misskey summaly compatible summary proxy")]
struct Args {
    /// Path to YAML configuration file
    #[arg(short, long, env = "SUMMALY_CONFIG")]
    config: Option<PathBuf>,
}

#[derive(Clone)]
struct AppState {
    summarizer: Summarizer,
}

#[derive(Deserialize)]
struct SummaryQuery {
    url: Option<String>,
    lang: Option<String>,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt::init();
    let args = Args::parse();
    let config = Config::load(args.config.as_deref())?;
    let listen = format!("{}:{}", config.host, config.port);
    let summarizer = Summarizer::new(config)?;
    let app = Router::new()
        .route("/", get(summary_handler))
        .route("/url", get(summary_handler))
        .with_state(AppState { summarizer });

    let listener = tokio::net::TcpListener::bind(&listen).await?;
    tracing::info!(%listen, "summaly-rs listening");
    axum::serve(listener, app).await?;
    Ok(())
}

async fn summary_handler(
    State(state): State<AppState>,
    Query(query): Query<SummaryQuery>,
) -> Response {
    let Some(url) = query.url.filter(|url| !url.is_empty()) else {
        return (StatusCode::BAD_REQUEST, "url is required").into_response();
    };

    match state
        .summarizer
        .summarize(&url, query.lang.as_deref())
        .await
    {
        Ok(summary) => {
            let mut response = Json(summary).into_response();
            response.headers_mut().insert(
                CACHE_CONTROL,
                HeaderValue::from_static("public, max-age=604800"),
            );
            response
        }
        Err(error) => {
            tracing::warn!(%url, %error, "summary failed");
            let mut response = (StatusCode::UNPROCESSABLE_ENTITY, "error").into_response();
            response.headers_mut().insert(
                CACHE_CONTROL,
                HeaderValue::from_static("public, max-age=3600"),
            );
            response
        }
    }
}
