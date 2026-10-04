use crate::analytics::AnalyticsEngine;
use crate::db::Database;
use crate::metrics;
use metrics_exporter_prometheus::PrometheusHandle;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::time::Instant;
use warp::reply::Response;
use warp::{Filter, Rejection, Reply};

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

/// Returns a bare `Response`, not a one-tuple, and that shape is load-bearing:
/// `warp::Recover` builds `Extract = (Either<T::Extract, (Ok,)>,)` and `Either`
/// is `pub(crate)`, so `unify()` can only collapse it when `T::Extract` equals
/// `(Ok,)`. Returning `(Response,)` here would make the two sides different
/// types and leave the `Either` impossible to name.
async fn unauthorized_recovery(rejection: Rejection) -> Result<Response, Rejection> {
    if rejection.find::<Unauthorized>().is_some() {
        Ok(warp::reply::with_status(
            warp::reply::json(&serde_json::json!({"error": "unauthorized"})),
            warp::http::StatusCode::UNAUTHORIZED,
        )
        .into_response())
    } else {
        Err(rejection)
    }
}

/// Wraps the route tree in the RED pair.
///
/// Sits outside `recover` on purpose: a 401, a 404 and a 405 are exactly the
/// responses an operator needs to see counted, and they never reach a handler,
/// so instrumenting the handlers would miss them entirely.
fn with_metrics<F>(inner: F) -> impl Filter<Extract = ((Response,),), Error = Rejection> + Clone
where
    F: Filter<Extract = (Response,), Error = Rejection> + Clone + Send,
{
    warp::method()
        .and(warp::path::full())
        // Filter order guarantees this is evaluated before the handler runs.
        .and(warp::any().map(Instant::now))
        .and(inner)
        .map(
            |method: warp::http::Method,
             path: warp::path::FullPath,
             started: Instant,
             response: Response| {
                metrics::record_http_request(
                    method.as_str(),
                    metrics::route_label(path.as_str()),
                    response.status().as_u16(),
                    started.elapsed(),
                );
                (response,)
            },
        )
}

/// The 500 every failed database read gets, on the open and on the read alike.
///
/// Both halves matter. The open used to panic; the read used to become an
/// empty list, which on these endpoints is indistinguishable from a real
/// "no candidates yet". A reader cannot tell a broken database from an empty
/// one, so the server has to tell them.
fn database_error(db_path: &str, cause: &dyn std::fmt::Display) -> Box<Response> {
    tracing::error!(%db_path, error = %cause, "database read failed");
    Box::new(
        warp::reply::with_status(
            warp::reply::json(&serde_json::json!({
                "error": "database_unavailable",
                "detail": format!("Could not read the database at {db_path}: {cause}"),
            })),
            warp::http::StatusCode::INTERNAL_SERVER_ERROR,
        )
        .into_response(),
    )
}

/// Runs a read against the database for a request, mapping any failure onto the
/// same 500. This is the seam that stops a failed read from being laundered
/// into empty data.
///
/// The error is boxed because `warp::reply::Response` is a large type and
/// clippy is right that putting one in every `Err` variant is a cost paid at
/// every call site for a path that is almost never taken.
fn read_db<T>(
    db_path: &str,
    read: impl FnOnce(Database) -> rusqlite::Result<T>,
) -> Result<T, Box<Response>> {
    let db = Database::new(db_path).map_err(|e| database_error(db_path, &e))?;
    read(db).map_err(|e| database_error(db_path, &e))
}

/// Builds the full route tree. `metrics_handle` renders the /metrics body;
/// pass a handle from `metrics::prometheus_builder()?.install_recorder()` in
/// production, or a `build_recorder().handle()` in tests.
pub fn routes(
    db_path: String,
    api_key: Option<String>,
    metrics_handle: PrometheusHandle,
) -> impl Filter<Extract = ((Response,),), Error = Rejection> + Clone {
    let db_filter = warp::any().map(move || db_path.clone());

    let api_health = warp::path!("health")
        .map(|| warp::reply::json(&serde_json::json!({"status": "ok"})).into_response());

    let api_metrics = warp::path!("metrics").map(move || {
        warp::reply::with_header(
            metrics_handle.render(),
            "Content-Type",
            "text/plain; version=0.0.4; charset=utf-8",
        )
        .into_response()
    });

    let api_stats = warp::path!("api" / "stats")
        .and(db_filter.clone())
        .map(|dp: String| {
            match read_db(&dp, |db| AnalyticsEngine::new(db).aggregate_pass_rate()) {
                Ok(stats) => warp::reply::json(&stats).into_response(),
                Err(response) => *response,
            }
        });

    let api_candidates = warp::path!("api" / "candidates")
        .and(db_filter.clone())
        .map(
            |dp: String| match read_db(&dp, |db| db.get_all_candidates()) {
                Ok(candidates) => warp::reply::json(&candidates).into_response(),
                Err(response) => *response,
            },
        );

    let api_candidate = warp::path!("api" / "candidate" / String)
        .and(db_filter.clone())
        .map(|id: String, dp: String| {
            match read_db(&dp, |db| AnalyticsEngine::new(db).candidate_scorecard(&id)) {
                Ok(scorecard) => warp::reply::json(&scorecard).into_response(),
                Err(response) => *response,
            }
        });

    // This endpoint used to answer `{"status":"synced","commits":0,"prs":0}`
    // without calling GitHub at all. A sync that reports success while doing
    // nothing is worse than no sync: a reader concludes the candidate's
    // history was checked and found empty. It now refuses, and says why.
    // `GitHubClient` in src/github.rs is real but has no route to it, because
    // wiring it needs a repo URL and a login that this endpoint never accepted.
    let api_github = warp::path!("api" / "github" / "sync")
        .and(warp::post())
        .and(warp::query::<HashMap<String, String>>())
        .map(|p: HashMap<String, String>| {
            let candidate = p.get("candidate").cloned().unwrap_or_default();
            warp::reply::with_status(
                warp::reply::json(&serde_json::json!({
                    "candidate": candidate,
                    "status": "not_implemented",
                    "detail": "GitHub sync is not implemented. No GitHub API call \
                               was made and no candidate history was read. \
                               Verify a claim with the CLI instead: \
                               hirebridge verify <claim-id>",
                })),
                warp::http::StatusCode::NOT_IMPLEMENTED,
            )
            .into_response()
        });

    let web = warp::fs::dir("web/").map(warp::Reply::into_response);

    let protected = api_metrics
        .or(api_stats)
        .unify()
        .or(api_candidates)
        .unify()
        .or(api_candidate)
        .unify()
        .or(api_github)
        .unify()
        .or(web)
        .unify();

    // `unify` after every `.or` and after `recover`: each of those introduces
    // a `warp::Either` that is crate-private, so `unify()` is the only public
    // way to get back to a single `(Response,)`. `auth_filter` already yields
    // `()`, which warp's `Combine` flattens away, so no `map` is needed.
    with_metrics(
        api_health
            .or(auth_filter(api_key).and(protected))
            .unify()
            .recover(unauthorized_recovery)
            .unify(),
    )
}

pub async fn start_server(db_path: String, addr: std::net::SocketAddr) {
    let api_key = std::env::var("HIREBRIDGE_API_KEY")
        .ok()
        .filter(|k| !k.is_empty());
    let recorder = metrics::prometheus_builder()
        .expect("invalid Prometheus bucket configuration")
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
