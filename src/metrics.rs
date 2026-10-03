use crate::claim::{Evidence, VerificationStatus};
use crate::exec;
use metrics::{counter, histogram};
use metrics_exporter_prometheus::{BuildError, Matcher, PrometheusBuilder};
use std::time::Duration;

pub const HTTP_REQUESTS_TOTAL: &str = "http_requests_total";
pub const HTTP_REQUEST_DURATION_SECONDS: &str = "http_request_duration_seconds";
pub const VERIFICATION_DURATION_SECONDS: &str = "verification_duration_seconds";

/// Dashboard requests are local and synchronous; anything past 5s is an
/// outlier that lands in `+Inf` and needs a look, not a bucket.
pub const HTTP_DURATION_BUCKETS: &[f64] = &[0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0];

/// A verification includes a shallow git clone plus the candidate's own
/// commands, so its spread is two orders of magnitude wider than an HTTP call.
pub const VERIFICATION_DURATION_BUCKETS: &[f64] = &[0.1, 0.5, 1.0, 2.5, 5.0, 10.0, 30.0, 60.0];

/// Recorder with a distinct bucket set per metric.
///
/// Only `set_buckets_for_metric` is used, never the global `set_buckets`:
/// a global set suppresses per-metric overrides, which would silently turn
/// both histograms into summaries and emit no `_bucket` series at all.
pub fn prometheus_builder() -> Result<PrometheusBuilder, BuildError> {
    PrometheusBuilder::new()
        .set_buckets_for_metric(
            Matcher::Full(HTTP_REQUEST_DURATION_SECONDS.to_string()),
            HTTP_DURATION_BUCKETS,
        )?
        .set_buckets_for_metric(
            Matcher::Full(VERIFICATION_DURATION_SECONDS.to_string()),
            VERIFICATION_DURATION_BUCKETS,
        )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layer {
    Gate,
    Harness,
    Mission,
    Tamper,
}

impl Layer {
    pub fn as_str(self) -> &'static str {
        match self {
            Layer::Gate => "gate",
            Layer::Harness => "harness",
            Layer::Mission => "mission",
            Layer::Tamper => "tamper",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Pass,
    Fail,
    Timeout,
    Error,
}

impl Outcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Outcome::Pass => "pass",
            Outcome::Fail => "fail",
            Outcome::Timeout => "timeout",
            Outcome::Error => "error",
        }
    }
}

/// Maps a layer entry point's result to a metric outcome.
///
/// A timed-out command outranks the pass/fail status: "we killed it at 60s"
/// and "it answered with the wrong text" are different operational stories,
/// and a gate that only ever reports `fail` hides every slow clone.
pub fn outcome_of(status: Option<&VerificationStatus>, evidence: &[Evidence]) -> Outcome {
    if evidence
        .iter()
        .any(|item| item.exit_code == exec::TIMEOUT_EXIT_CODE)
    {
        return Outcome::Timeout;
    }
    match status {
        Some(VerificationStatus::Pass) => Outcome::Pass,
        Some(VerificationStatus::Fail) => Outcome::Fail,
        Some(VerificationStatus::Unverifiable) | Some(VerificationStatus::Pending) | None => {
            Outcome::Error
        }
    }
}

pub fn record_verification(layer: Layer, outcome: Outcome, duration: Duration) {
    histogram!(
        VERIFICATION_DURATION_SECONDS,
        "layer" => layer.as_str(),
        "outcome" => outcome.as_str()
    )
    .record(duration.as_secs_f64());
}

/// `route` is `&'static str` on purpose: `metrics`' label values are stored in
/// `Cow<'static, str>`, so a borrowed label cannot compile at all. That turns
/// the bounded-cardinality rule into a type check instead of a comment.
pub fn record_http_request(method: &str, route: &'static str, status: u16, duration: Duration) {
    let method = intern_method(method);
    let class = status_class(status);
    counter!(
        HTTP_REQUESTS_TOTAL,
        "method" => method,
        "route" => route,
        "status_class" => class
    )
    .increment(1);
    histogram!(
        HTTP_REQUEST_DURATION_SECONDS,
        "method" => method,
        "route" => route,
        "status_class" => class
    )
    .record(duration.as_secs_f64());
}

/// Every `http::Method` variant warp can produce, plus `OTHER`. Interning
/// keeps the label set closed even if a client sends an extension method.
fn intern_method(method: &str) -> &'static str {
    match method {
        "GET" => "GET",
        "POST" => "POST",
        "PUT" => "PUT",
        "DELETE" => "DELETE",
        "HEAD" => "HEAD",
        "OPTIONS" => "OPTIONS",
        "PATCH" => "PATCH",
        "TRACE" => "TRACE",
        "CONNECT" => "CONNECT",
        _ => "OTHER",
    }
}

pub fn status_class(status: u16) -> &'static str {
    match status {
        100..=199 => "1xx",
        200..=299 => "2xx",
        300..=399 => "3xx",
        400..=499 => "4xx",
        _ => "5xx",
    }
}

/// Collapses a concrete request path onto its warp path pattern.
///
/// The `route` label must stay bounded: labelling `/api/candidate/<id>` with
/// the concrete id creates one series per candidate ever requested, which
/// grows the scraper's memory without bound. Returning `&'static str` (rather
/// than a `String`) is what makes that guarantee enforceable. The tests pin
/// every declared route so a newly added route that falls through to a
/// catch-all is caught instead of silently blending in.
pub fn route_label(path: &str) -> &'static str {
    let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    match segments.as_slice() {
        [] => "/",
        ["health"] => "/health",
        ["metrics"] => "/metrics",
        ["api", "stats"] => "/api/stats",
        ["api", "candidates"] => "/api/candidates",
        ["api", "candidate", _] => "/api/candidate/:id",
        ["api", "github", "sync"] => "/api/github/sync",
        ["api", ..] => "/api/unmatched",
        _ => "/static",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn evidence(exit_code: i32) -> Evidence {
        Evidence {
            command: "true".to_string(),
            output: String::new(),
            exit_code,
            timestamp: chrono::Utc::now(),
        }
    }

    /// Every route `serve::routes` declares, paired with the label it must
    /// produce. A new route added to the tree without a `route_label` arm
    /// fails here rather than collapsing into `/static` unnoticed.
    #[test]
    fn declared_routes_map_to_distinct_labels() {
        let declared = [
            ("/health", "/health"),
            ("/metrics", "/metrics"),
            ("/api/stats", "/api/stats"),
            ("/api/candidates", "/api/candidates"),
            ("/api/github/sync", "/api/github/sync"),
        ];
        for (path, expected) in declared {
            assert_eq!(route_label(path), expected, "path: {path}");
        }
        assert_eq!(route_label("/api/candidate/abc-123"), "/api/candidate/:id");
    }

    /// Anything the tree does not declare must still land on a bounded label.
    /// `/api/candidate/` is the interesting case: warp's `path::param()` rejects
    /// an empty segment with `not_found`, so the request 404s instead of
    /// reaching the candidate handler, and belongs with the unmatched API
    /// routes rather than with `/api/candidate/:id`.
    #[test]
    fn label_set_is_closed_over_catch_alls() {
        assert_eq!(route_label("/"), "/");
        assert_eq!(route_label("/index.html"), "/static");
        assert_eq!(route_label("/art.html"), "/static");
        assert_eq!(route_label("/api/unknown"), "/api/unmatched");
        assert_eq!(route_label("/api/candidate/"), "/api/unmatched");
        assert_eq!(route_label("/api/github/sync/extra"), "/api/unmatched");
    }

    #[test]
    fn candidate_ids_do_not_multiply_series() {
        let a = route_label("/api/candidate/alice");
        let b = route_label("/api/candidate/bob-9999");
        assert_eq!(a, b);
    }

    #[test]
    fn timeout_evidence_outranks_pass_status() {
        let outcome = outcome_of(
            Some(&VerificationStatus::Pass),
            &[evidence(exec::TIMEOUT_EXIT_CODE)],
        );
        assert_eq!(outcome, Outcome::Timeout);
    }

    #[test]
    fn clean_evidence_uses_status() {
        assert_eq!(
            outcome_of(Some(&VerificationStatus::Pass), &[evidence(0)]),
            Outcome::Pass
        );
        assert_eq!(
            outcome_of(Some(&VerificationStatus::Fail), &[evidence(1)]),
            Outcome::Fail
        );
        assert_eq!(
            outcome_of(Some(&VerificationStatus::Unverifiable), &[]),
            Outcome::Error
        );
        assert_eq!(outcome_of(None, &[]), Outcome::Error);
    }

    #[test]
    fn status_class_covers_every_class() {
        assert_eq!(status_class(100), "1xx");
        assert_eq!(status_class(204), "2xx");
        assert_eq!(status_class(301), "3xx");
        assert_eq!(status_class(401), "4xx");
        assert_eq!(status_class(500), "5xx");
        assert_eq!(status_class(503), "5xx");
    }

    /// True when some `_bucket` line of `metric` carries `needle` (a label
    /// fragment) and the given `le`. Label order inside the braces is not
    /// part of the Prometheus contract, so the match is order-independent.
    fn has_bucket(body: &str, metric: &str, needle: &str, le: &str) -> bool {
        let prefix = format!("{metric}_bucket{{");
        let bound = format!("le=\"{le}\"");
        body.lines()
            .filter(|line| line.starts_with(&prefix))
            .any(|line| line.contains(needle) && line.contains(&bound))
    }

    /// The two histograms need different bucket sets, so the per-metric
    /// override has to win over any global default.
    #[test]
    fn per_metric_buckets_beat_a_global_set() {
        let recorder = prometheus_builder().unwrap().build_recorder();
        metrics::with_local_recorder(&recorder, || {
            record_http_request("GET", "/health", 200, Duration::from_millis(10));
            record_verification(Layer::Gate, Outcome::Pass, Duration::from_secs(2));
        });
        let body = recorder.handle().render();

        assert!(
            has_bucket(
                &body,
                HTTP_REQUEST_DURATION_SECONDS,
                "route=\"/health\"",
                "0.05"
            ),
            "http histogram missing its finest bucket:\n{body}"
        );
        assert!(
            has_bucket(&body, VERIFICATION_DURATION_SECONDS, "layer=\"gate\"", "60"),
            "verification histogram missing its widest bucket:\n{body}"
        );
        assert!(
            !has_bucket(
                &body,
                VERIFICATION_DURATION_SECONDS,
                "layer=\"gate\"",
                "0.05"
            ),
            "verification histogram inherited the http bucket set:\n{body}"
        );
    }
}
