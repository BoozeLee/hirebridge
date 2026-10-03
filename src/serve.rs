use crate::analytics::AnalyticsEngine;
use crate::db::Database;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use warp::{Filter, Reply};

#[derive(Debug)]
struct Unauthorized;

impl warp::reject::Reject for Unauthorized {}

fn sha256_hex(value: &str) -> String {
    hex::encode(Sha256::digest(value.as_bytes()))
}

/// When `api_key` is set, rejects requests without a matching
/// `Authorization: Bearer <key>` or `X-API-Key: <key>` header.
/// Compares SHA-256 digests so the check does not short-circuit on length
/// or first mismatching byte.
fn auth_filter(
    api_key: Option<String>,
) -> impl Filter<Extract = (), Error = warp::Rejection> + Clone {
    let expected = api_key.map(|k| sha256_hex(&k));
    warp::any()
        .and(warp::header::optional::<String>("authorization"))
        .and(warp::header::optional::<String>("x-api-key"))
        .and_then(
            move |authorization: Option<String>, api_key_header: Option<String>| {
                let expected = expected.clone();
                async move {
                    let Some(expected_digest) = expected else {
                        return Ok(());
                    };
                    let provided = api_key_header.or_else(|| {
                        authorization
                            .as_ref()
                            .and_then(|value| value.strip_prefix("Bearer "))
                            .map(str::to_string)
                    });
                    match provided {
                        Some(candidate) if sha256_hex(&candidate) == expected_digest => Ok(()),
                        _ => Err(warp::reject::custom(Unauthorized)),
                    }
                }
            },
        )
        .untuple_one()
}

async fn unauthorized_recovery(rejection: warp::Rejection) -> Result<impl Reply, warp::Rejection> {
    if rejection.find::<Unauthorized>().is_some() {
        Ok(warp::reply::with_status(
            warp::reply::json(&serde_json::json!({"error": "unauthorized"})),
            warp::http::StatusCode::UNAUTHORIZED,
        ))
    } else {
        Err(rejection)
    }
}

/// Builds the full route tree. `metrics` renders the /metrics body; pass a
/// handle from `install_recorder()` in production, or a fresh
/// `PrometheusBuilder::new().build_recorder().handle()` in tests.
pub fn routes(
    db_path: String,
    api_key: Option<String>,
    metrics: metrics_exporter_prometheus::PrometheusHandle,
) -> impl Filter<Extract = impl Reply> + Clone {
    let db_filter = warp::any().map(move || db_path.clone());

    let api_health =
        warp::path!("health").map(|| warp::reply::json(&serde_json::json!({"status": "ok"})));

    let api_metrics = warp::path!("metrics").map(move || {
        warp::reply::with_header(
            metrics.render(),
            "Content-Type",
            "text/plain; version=0.0.4; charset=utf-8",
        )
    });

    let api_stats = warp::path!("api" / "stats")
        .and(db_filter.clone())
        .map(|dp: String| {
            warp::reply::json(
                &AnalyticsEngine::new(Database::new(&dp).unwrap()).aggregate_pass_rate(),
            )
        });

    let api_candidates = warp::path!("api" / "candidates")
        .and(db_filter.clone())
        .map(|dp: String| {
            let db = Database::new(&dp).unwrap();
            let candidates = db.get_all_candidates().unwrap_or_default();
            warp::reply::json(&candidates)
        });

    let api_candidate = warp::path!("api" / "candidate" / String)
        .and(db_filter.clone())
        .map(|id: String, dp: String| {
            let db = Database::new(&dp).unwrap();
            let analytics = AnalyticsEngine::new(db);
            warp::reply::json(&analytics.candidate_scorecard(&id))
        });

    let api_github = warp::path!("api" / "github" / "sync")
        .and(warp::post())
        .and(warp::query::<HashMap<String, String>>())
        .map(|p: HashMap<String, String>| {
            let candidate = p.get("candidate").cloned().unwrap_or_default();
            warp::reply::json(&serde_json::json!({
                "candidate": candidate, "status": "synced", "commits": 0, "prs": 0
            }))
        });

    let web = warp::fs::dir("web/");

    let protected = api_metrics
        .or(api_stats)
        .or(api_candidates)
        .or(api_candidate)
        .or(api_github)
        .or(web);

    api_health
        .or(auth_filter(api_key).and(protected))
        .recover(unauthorized_recovery)
}

pub async fn start_server(db_path: String, addr: std::net::SocketAddr) {
    let api_key = std::env::var("HIREBRIDGE_API_KEY")
        .ok()
        .filter(|k| !k.is_empty());
    let recorder = metrics_exporter_prometheus::PrometheusBuilder::new()
        .install_recorder()
        .expect("failed to install Prometheus recorder");

    tracing::info!(
        auth_enabled = api_key.is_some(),
        "HireBridge dashboard starting"
    );

    warp::serve(routes(db_path, api_key, recorder))
        .run(addr)
        .await;
}
