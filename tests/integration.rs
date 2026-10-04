use hirebridge::claim::{Claim, VerificationStatus};
use hirebridge::db::Database;
use hirebridge::exec;
use hirebridge::github::GitHubClient;
use hirebridge::harness::{ExpectedOutcome, Harness};
use hirebridge::serve::routes;
use hirebridge::tamper::{Mutation, TamperDetector};
use hirebridge::verify::Verifier;
use metrics_exporter_prometheus::PrometheusHandle;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Instant;

/// Leaks the tempdir so the DB path stays valid for the lifetime of the filter.
fn test_db_path() -> String {
    let dir: &'static tempfile::TempDir = Box::leak(Box::new(tempfile::tempdir().unwrap()));
    dir.path()
        .join("auth-test.db")
        .to_string_lossy()
        .to_string()
}

fn test_routes(api_key: Option<&str>) -> impl warp::Filter<Extract = impl warp::Reply> + Clone {
    let metrics = metrics_exporter_prometheus::PrometheusBuilder::new()
        .build_recorder()
        .handle();
    routes(test_db_path(), api_key.map(str::to_string), metrics)
}

/// Installs the process-wide recorder exactly once, via the same builder the
/// server uses. A private recorder would prove nothing here: the failure mode
/// this file guards is a recorder the handlers cannot see at all.
fn global_metrics() -> PrometheusHandle {
    static HANDLE: OnceLock<PrometheusHandle> = OnceLock::new();
    HANDLE
        .get_or_init(|| {
            hirebridge::metrics::prometheus_builder()
                .expect("bucket configuration is valid")
                .install_recorder()
                .expect("the global recorder installs once per process")
        })
        .clone()
}

/// Routes wired to the process-wide recorder, so `counter!`/`histogram!` calls
/// inside handlers land somewhere renderable.
fn test_routes_recording(
    api_key: Option<&str>,
) -> impl warp::Filter<Extract = impl warp::Reply> + Clone {
    routes(
        test_db_path(),
        api_key.map(str::to_string),
        global_metrics(),
    )
}

/// Value of the first exposition line for `series`, or `None` when the series
/// has never been touched. Counters render as absolute values, so callers must
/// compare deltas rather than absolutes — the recorder is process-wide.
fn series_value(body: &str, series: &str) -> Option<f64> {
    body.lines()
        .find(|line| line.starts_with(series) && line.contains("} "))
        .and_then(|line| line.split_whitespace().next_back())
        .and_then(|value| value.parse().ok())
}

/// True when some `_bucket` line of `metric` carries `needle` and the given
/// `le`. Label order inside the braces is not part of the Prometheus contract,
/// so the match is deliberately order-independent.
fn has_bucket(body: &str, metric: &str, needle: &str, le: &str) -> bool {
    let prefix = format!("{metric}_bucket{{");
    let bound = format!("le=\"{le}\"");
    body.lines()
        .filter(|line| line.starts_with(&prefix))
        .any(|line| line.contains(needle) && line.contains(&bound))
}

/// Serialises "record my observations, then render" between the tests that
/// read the shared recorder.
///
/// `PrometheusHandle::render` drains histograms before rendering, so two tests
/// that record and render independently race: whichever renders first takes the
/// other's samples. Holding this lock across record-then-render makes each
/// render self-consistent. Observations other tests recorded before the lock was
/// taken can still appear in the output, which every assertion here tolerates.
static RENDER_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[tokio::test]
async fn auth_locked_rejects_missing_and_wrong_key() {
    let api = test_routes(Some("secret-key"));

    let no_key = warp::test::request().path("/api/stats").reply(&api).await;
    assert_eq!(no_key.status(), 401);

    let wrong = warp::test::request()
        .path("/api/stats")
        .header("X-API-Key", "wrong")
        .reply(&api)
        .await;
    assert_eq!(wrong.status(), 401);

    let wrong_bearer = warp::test::request()
        .path("/metrics")
        .header("Authorization", "Bearer nope")
        .reply(&api)
        .await;
    assert_eq!(wrong_bearer.status(), 401);
}

#[tokio::test]
async fn auth_locked_accepts_correct_key_and_keeps_health_open() {
    let api = test_routes(Some("secret-key"));

    let via_header = warp::test::request()
        .path("/api/stats")
        .header("X-API-Key", "secret-key")
        .reply(&api)
        .await;
    assert_eq!(via_header.status(), 200);

    let via_bearer = warp::test::request()
        .path("/api/stats")
        .header("Authorization", "Bearer secret-key")
        .reply(&api)
        .await;
    assert_eq!(via_bearer.status(), 200);

    let health = warp::test::request().path("/health").reply(&api).await;
    assert_eq!(health.status(), 200);
}

#[tokio::test]
async fn auth_disabled_leaves_api_open() {
    let api = test_routes(None);
    let stats = warp::test::request().path("/api/stats").reply(&api).await;
    assert_eq!(stats.status(), 200);
}

/// An unopenable database must produce a 500 that says so, not a panic.
///
/// Every API handler used to call `Database::new(&dp).unwrap()`. That unwrap
/// panicked inside the tokio worker serving the request, so a request against
/// a bad database path took the worker down rather than answering. It was not
/// hypothetical: the published container image defaulted to a `/data` directory
/// it never created, so every `/api` request in a fresh `docker run` panicked.
/// Repeated requests would have drained the worker pool and hung the server,
/// which makes it a denial of service reachable by anyone who can open the
/// port.
#[tokio::test]
async fn unopenable_database_is_a_500_not_a_panic() {
    // A path under a file, so the parent directory cannot be a directory.
    let dir: &'static tempfile::TempDir = Box::leak(Box::new(tempfile::tempdir().unwrap()));
    let blocker = dir.path().join("not-a-dir");
    std::fs::write(&blocker, b"x").unwrap();
    let db_path = blocker
        .join("nested/hirebridge.db")
        .to_string_lossy()
        .to_string();
    assert!(
        Database::new(&db_path).is_err(),
        "fixture must actually be unopenable, or this test proves nothing"
    );

    let metrics = metrics_exporter_prometheus::PrometheusBuilder::new()
        .build_recorder()
        .handle();
    let api = routes(db_path, None, metrics);

    // Liveness is independent of the database and must stay open, or an
    // orchestrator would restart-loop a server that is merely misconfigured.
    let health = warp::test::request().path("/health").reply(&api).await;
    assert_eq!(
        health.status(),
        200,
        "/health should not depend on the database"
    );

    for path in ["/api/stats", "/api/candidates", "/api/candidate/anyone"] {
        let res = warp::test::request().path(path).reply(&api).await;
        assert_eq!(res.status(), 500, "{path} should report a 500");
        let body = res.body();
        let parsed: serde_json::Value = serde_json::from_slice(body).unwrap_or_else(|e| {
            panic!("{path} should return a JSON error body, got {body:?}: {e}")
        });
        assert_eq!(
            parsed["error"], "database_unavailable",
            "{path} should name the failure, not leave the reader guessing"
        );
        assert!(
            !body.is_empty() && !parsed.is_null(),
            "{path} must not answer as if the database were merely empty"
        );
    }
}

/// A read that fails must not be laundered into empty data.
///
/// This is the subtler half of the same defect, and it survived the first fix.
/// Opening the database could panic, so that got fixed; but *reading* it did
/// `unwrap_or_default()`, which turned a failed read into an empty list. On
/// `/api/candidates` and `/api/stats` an empty result is a perfectly ordinary
/// page — "no candidates yet" — so a broken database rendered exactly like a
/// fresh one, and the dashboard said so in plain English: no candidates. A
/// reader had no way to tell "nothing has been submitted" from "this server
/// cannot read its own database".
///
/// The fixture needs care. `Database::new` runs `CREATE TABLE IF NOT EXISTS`
/// for the whole schema, so opening a blank SQLite file heals it and the read
/// legitimately succeeds -- a schema-less file cannot produce a failed read,
/// and a test built on one would pass without testing anything. So
/// `candidates` is pre-created as a *view* over a table that does not exist.
/// The name is taken, so the migration skips it, the open succeeds, and the
/// SELECT fails at prepare time. Open succeeds, read fails: the only shape
/// that exercises the seam this test is about.
#[tokio::test]
async fn a_failed_read_is_not_reported_as_an_empty_database() {
    let dir: &'static tempfile::TempDir = Box::leak(Box::new(tempfile::tempdir().unwrap()));
    let db_path = dir.path().join("unreadable-candidates.db");
    {
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "CREATE VIEW candidates AS SELECT id, claims_count, pass_count, fail_count \
             FROM table_that_does_not_exist;",
        )
        .unwrap();
    }
    // Assert the fixture is the shape we believe it is, so this test cannot go
    // green for the wrong reason.
    assert!(
        Database::new(&db_path.to_string_lossy()).is_ok(),
        "the open must succeed, or this would be re-testing the panic fix"
    );
    {
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        assert!(
            conn.query_row("SELECT 1 FROM candidates", [], |_| Ok(()))
                .is_err(),
            "the read must fail, or this test proves nothing"
        );
    }

    let metrics = metrics_exporter_prometheus::PrometheusBuilder::new()
        .build_recorder()
        .handle();
    let api = routes(db_path.to_string_lossy().to_string(), None, metrics);

    for path in ["/api/stats", "/api/candidates", "/api/candidate/anyone"] {
        let res = warp::test::request().path(path).reply(&api).await;
        assert_eq!(
            res.status(),
            500,
            "{path} read the database and failed, so it must not answer 200 as if the data were empty"
        );
        let parsed: serde_json::Value = serde_json::from_slice(res.body())
            .unwrap_or_else(|e| panic!("{path} should return a JSON error body: {e}"));
        assert_eq!(
            parsed["error"], "database_unavailable",
            "{path} should name the failure"
        );
    }
}

/// The negative control for the test above: the same requests must be cheap to
/// serve, because the point of not panicking is that the server is still there
/// afterwards. A handler that unwrapped would fail this by taking the worker
/// with it, so this also pins "the server still answers after a bad request".
#[tokio::test]
async fn the_server_still_answers_after_repeated_database_failures() {
    let dir: &'static tempfile::TempDir = Box::leak(Box::new(tempfile::tempdir().unwrap()));
    let blocker = dir.path().join("not-a-dir");
    std::fs::write(&blocker, b"x").unwrap();
    let db_path = blocker
        .join("nested/hirebridge.db")
        .to_string_lossy()
        .to_string();

    let metrics = metrics_exporter_prometheus::PrometheusBuilder::new()
        .build_recorder()
        .handle();
    let api = routes(db_path, None, metrics);

    for _ in 0..25 {
        let res = warp::test::request().path("/api/stats").reply(&api).await;
        assert_eq!(res.status(), 500);
    }

    // Still serving, both the failing path and the independent one.
    assert_eq!(
        warp::test::request()
            .path("/health")
            .reply(&api)
            .await
            .status(),
        200
    );
    let good_metrics = metrics_exporter_prometheus::PrometheusBuilder::new()
        .build_recorder()
        .handle();
    let good = routes(test_db_path(), None, good_metrics);
    assert_eq!(
        warp::test::request()
            .path("/api/stats")
            .reply(&good)
            .await
            .status(),
        200,
        "a healthy instance must be unaffected by the failing one"
    );
}

fn make_git_repo(dir: &Path) -> PathBuf {
    make_git_repo_with(dir, &[("Cargo.toml", "[package]\nname = \"fixture\"\n")])
}

/// Same as `make_git_repo` but lets the caller choose the tracked files, so a
/// test can aim the tamper suite at a repo whose tracked files and verification
/// commands do or do not line up.
fn make_git_repo_with(dir: &Path, files: &[(&str, &str)]) -> PathBuf {
    let run = |args: &[&str]| {
        let status = std::process::Command::new("git")
            .args(args)
            .current_dir(dir)
            .env("GIT_AUTHOR_NAME", "hb-test")
            .env("GIT_AUTHOR_EMAIL", "hb-test@example.com")
            .env("GIT_COMMITTER_NAME", "hb-test")
            .env("GIT_COMMITTER_EMAIL", "hb-test@example.com")
            .status()
            .expect("git should spawn");
        assert!(status.success(), "git {:?} failed", args);
    };
    std::fs::create_dir_all(dir).unwrap();
    run(&["init", "-q"]);
    for (path, contents) in files {
        std::fs::write(dir.join(path), contents).unwrap();
    }
    run(&["add", "."]);
    run(&["commit", "-q", "-m", "init"]);
    dir.to_path_buf()
}

#[test]
fn claim_compute_checksum_is_deterministic() {
    let c1 = Claim::new(
        "cand-1",
        "I know Rust",
        Some("https://github.com/test/repo"),
    );
    let c2 = Claim::new(
        "cand-1",
        "I know Rust",
        Some("https://github.com/test/repo"),
    );
    assert_eq!(c1.checksum, c2.checksum);
}

#[test]
fn claim_checksum_changes_with_text() {
    let c1 = Claim::new("cand-1", "I know Rust", None);
    let c2 = Claim::new("cand-1", "I know Python", None);
    assert_ne!(c1.checksum, c2.checksum);
}

#[test]
fn verification_status_default_is_pending() {
    assert_eq!(VerificationStatus::default(), VerificationStatus::Pending);
}

/// Mutations are now seeded from what git actually tracks, so the count follows
/// the repo instead of a hardcoded list. The old suite aimed at a fixed Rust
/// layout and counted every miss as a detection failure, which is how a repo it
/// had never touched printed "0/6 mutations caught".
#[test]
fn tamper_detector_seeds_two_mutations_per_tracked_file_up_to_the_cap() {
    let detector = TamperDetector::new();

    let one = tempfile::tempdir().unwrap();
    make_git_repo(one.path());
    let mutations = detector.seed_mutations(one.path()).unwrap();
    assert_eq!(
        mutations.len(),
        2,
        "one tracked file yields delete + corrupt"
    );
    assert!(mutations.iter().all(|m| m.target().ends_with("Cargo.toml")));

    let two = tempfile::tempdir().unwrap();
    make_git_repo_with(
        two.path(),
        &[
            ("Cargo.toml", "[package]\nname = \"fixture\"\n"),
            ("notes.md", "also tracked\n"),
        ],
    );
    assert_eq!(detector.seed_mutations(two.path()).unwrap().len(), 4);

    let many = tempfile::tempdir().unwrap();
    make_git_repo_with(
        many.path(),
        &[
            ("a.txt", "a\n"),
            ("b.txt", "b\n"),
            ("c.txt", "c\n"),
            ("d.txt", "d\n"),
            ("e.txt", "e\n"),
        ],
    );
    // Capped: every mutation costs a full verification pass over a cloned repo.
    assert_eq!(detector.seed_mutations(many.path()).unwrap().len(), 6);
}

#[test]
fn github_client_repo_path_parses_url() {
    let client = GitHubClient::new().unwrap();
    assert_eq!(
        client.repo_path("https://github.com/user/repo.git"),
        "user/repo"
    );
    assert_eq!(
        client.repo_path("git@github.com:org/project.git"),
        "org/project"
    );
    assert_eq!(client.repo_path("https://github.com/foo/bar"), "foo/bar");
}

#[test]
fn run_timed_returns_output_and_zero_exit() {
    let tmp = tempfile::tempdir().unwrap();
    let (output, code, elapsed) = exec::run_timed("echo ok", tmp.path(), 5).unwrap();
    assert_eq!(code, 0);
    assert!(output.contains("ok"), "output was: {output}");
    assert!(
        elapsed < std::time::Duration::from_secs(5),
        "reported duration {elapsed:?} exceeded the enforced timeout"
    );
}

#[test]
fn run_timed_kills_hanging_command() {
    let tmp = tempfile::tempdir().unwrap();
    let start = Instant::now();
    let (output, code, elapsed) = exec::run_timed("sleep 30", tmp.path(), 1).unwrap();
    assert_eq!(code, exec::TIMEOUT_EXIT_CODE);
    assert!(output.contains("timed out"), "output was: {output}");
    assert!(start.elapsed().as_secs() < 10, "timeout was not enforced");
    assert!(
        elapsed.as_secs_f64() >= 1.0,
        "reported duration {elapsed:?} is shorter than the enforced timeout"
    );
}

#[test]
fn verify_fails_when_clone_fails() {
    let mut claim = Claim::new(
        "cand-clone",
        "I built this repo",
        Some("file:///nonexistent/hb-nope"),
    );
    claim.add_command("echo hi", None, 5);
    let result = Verifier::new().verify(&claim).unwrap();
    assert_eq!(result.status, VerificationStatus::Fail);
    assert!(result.evidence[0].command.starts_with("git clone"));
}

#[test]
fn verify_passes_against_real_local_repo() {
    let repo = tempfile::tempdir().unwrap();
    make_git_repo(repo.path());
    let mut claim = Claim::new(
        "cand-real",
        "Fixture builds",
        Some(&format!("file://{}", repo.path().display())),
    );
    claim.add_command("cat Cargo.toml", Some("fixture"), 5);
    let result = Verifier::new().verify(&claim).unwrap();
    assert_eq!(
        result.status,
        VerificationStatus::Pass,
        "evidence: {:?}",
        result.evidence
    );
}

#[test]
fn tamper_suite_catches_every_mutation_it_actually_applied() {
    let repo = tempfile::tempdir().unwrap();
    make_git_repo(repo.path());
    let mut claim = Claim::new(
        "cand-tamper",
        "Tamper target",
        Some(&format!("file://{}", repo.path().display())),
    );
    claim.add_command("cat Cargo.toml", Some("fixture"), 5);

    let result = TamperDetector::new().run_tamper_suite(&claim).unwrap();

    // One tracked file yields exactly two mutations: delete it and corrupt it.
    // Both change something, so `applied` equals `total` and nothing is
    // silently skipped -- that is the invariant the old `.ok()`-swallowing
    // mutations violated.
    assert_eq!(result.total, 2);
    assert_eq!(
        result.applied, 2,
        "every mutation must land on a tracked file"
    );
    assert_eq!(result.inapplicable, 0);
    // Deleting Cargo.toml makes `cat` fail; corrupting it removes "fixture".
    assert_eq!(result.caught, 2, "caught: {caught}", caught = result.caught);
    assert_eq!(result.undetected, 0);
    assert_eq!(result.detection_rate(), 1.0);
}

/// Regression: a corruption that overwrote the file with a fixed marker string
/// left the expected substring inside the corrupted file, so the gate passed and
/// the suite reported a defeat for a tamper that never worked. Found by running
/// the release binary against `--expect hirebridge` while the marker read
/// "[hirebridge] this file was replaced by the tamper suite".
#[test]
fn a_corruption_cannot_leave_the_expected_token_in_the_file_it_corrupts() {
    let repo = tempfile::tempdir().unwrap();
    make_git_repo_with(
        repo.path(),
        &[("Cargo.toml", "[package]\nname = \"hirebridge\"\n")],
    );
    let mut claim = Claim::new(
        "cand-marker",
        "Tamper target named after the tool itself",
        Some(&format!("file://{}", repo.path().display())),
    );
    // The expected token is the tool's own name, which is exactly what a
    // marker-based corruption used to write into the file.
    claim.add_command("cat Cargo.toml", Some("hirebridge"), 5);

    let result = TamperDetector::new().run_tamper_suite(&claim).unwrap();

    assert_eq!(result.applied, 2);
    assert_eq!(
        result.caught, 2,
        "truncating a file must not accidentally satisfy a substring check"
    );
    assert_eq!(result.undetected, 0);
}

/// A repo whose tracked files are NOT all read by the verification commands is
/// the case the old single-denominator report hid: two mutations were caught and
/// two passed unnoticed, but the old output could only say "0/6" or a rate whose
/// denominator included files the gate never looked at.
#[test]
fn tamper_suite_separates_caught_from_undetected_when_commands_miss_files() {
    let repo = tempfile::tempdir().unwrap();
    make_git_repo_with(
        repo.path(),
        &[
            ("Cargo.toml", "[package]\nname = \"fixture\"\n"),
            ("notes.md", "nothing here is checked\n"),
        ],
    );
    let mut claim = Claim::new(
        "cand-tamper-miss",
        "Tamper target with an unread file",
        Some(&format!("file://{}", repo.path().display())),
    );
    claim.add_command("cat Cargo.toml", Some("fixture"), 5);

    let result = TamperDetector::new().run_tamper_suite(&claim).unwrap();

    assert_eq!(result.total, 4);
    assert_eq!(result.applied, 4);
    assert_eq!(
        result.caught, 2,
        "only the Cargo.toml mutations are visible"
    );
    assert_eq!(result.undetected, 2, "notes.md mutations pass unnoticed");
    assert_eq!(result.detection_rate(), 0.5);
}

/// A mutation the suite never landed must never be counted as evidence about the
/// gate's strength. This is the negative control for `apply` reporting honestly.
#[test]
fn a_mutation_reports_whether_it_actually_landed() {
    let repo = tempfile::tempdir().unwrap();
    make_git_repo(repo.path());
    let missing = Mutation::DeleteFile {
        path: repo.path().join("not-tracked.txt"),
    };

    assert!(
        !missing.apply().unwrap(),
        "deleting a file that is not there changed nothing"
    );

    let corrupt = Mutation::CorruptFile {
        path: repo.path().join("Cargo.toml"),
    };
    assert!(
        corrupt.apply().unwrap(),
        "a first corruption changes the file"
    );
    assert_eq!(
        std::fs::metadata(repo.path().join("Cargo.toml"))
            .unwrap()
            .len(),
        0,
        "a corruption must leave nothing of the original content behind"
    );
    assert!(
        !corrupt.apply().unwrap(),
        "corrupting an already-corrupt file changed nothing"
    );

    // Corrupting a file that is not there is an I/O error, not an inapplicable
    // mutation: something is wrong with the working tree and the suite must say
    // so instead of quietly scoring it as a pass.
    let corrupt_missing = Mutation::CorruptFile {
        path: repo.path().join("not-tracked.txt"),
    };
    assert!(
        corrupt_missing.apply().is_err(),
        "a real I/O error must not be reported as 'nothing changed'"
    );

    let present = Mutation::DeleteFile {
        path: repo.path().join("Cargo.toml"),
    };
    assert!(
        present.apply().unwrap(),
        "deleting a file that exists must report that it landed"
    );
    assert!(!repo.path().join("Cargo.toml").exists());
}

/// The defect this guards: the suite used to score mutations against repos that
/// failed verification before anyone touched them, so a "caught" could just be a
/// pre-existing failure and an "undetected" could be a repo that was already
/// broken.
#[test]
fn tamper_suite_refuses_a_repo_that_does_not_pass_before_any_mutation() {
    let repo = tempfile::tempdir().unwrap();
    make_git_repo(repo.path());
    let mut claim = Claim::new(
        "cand-tamper-baseline",
        "Claims something the repo does not contain",
        Some(&format!("file://{}", repo.path().display())),
    );
    claim.add_command("cat Cargo.toml", Some("never-written-string"), 5);

    let err = TamperDetector::new().run_tamper_suite(&claim).unwrap_err();

    assert!(
        err.to_string().contains("before any mutation"),
        "expected a baseline refusal, got: {err}"
    );
}

/// A repo with no tracked files has nothing to mutate. The claim below verifies
/// with a command that reads no file, so the baseline passes and the run reaches
/// the "applied none" guard -- which is the case the old suite rendered as
/// "0/6 mutations caught".
#[test]
fn tamper_suite_refuses_to_report_a_rate_over_zero_applied_mutations() {
    let empty = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| {
        let status = std::process::Command::new("git")
            .args(args)
            .current_dir(empty.path())
            .env("GIT_AUTHOR_NAME", "hb-test")
            .env("GIT_AUTHOR_EMAIL", "hb-test@example.com")
            .env("GIT_COMMITTER_NAME", "hb-test")
            .env("GIT_COMMITTER_EMAIL", "hb-test@example.com")
            .status()
            .expect("git should spawn");
        assert!(status.success(), "git {:?} failed", args);
    };
    run(&["init", "-q"]);
    run(&["commit", "-q", "--allow-empty", "-m", "empty"]);

    let mut claim = Claim::new(
        "cand-tamper-vacuous",
        "Verified without reading any file",
        Some(&format!("file://{}", empty.path().display())),
    );
    claim.add_command("echo ok", Some("ok"), 5);

    let err = TamperDetector::new().run_tamper_suite(&claim).unwrap_err();

    assert!(
        err.to_string().contains("applied none of its"),
        "expected an explicit refusal over zero applied mutations, got: {err}"
    );
}

#[test]
fn record_verification_updates_claim_status() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::new(&tmp.path().join("hb-test.db").to_string_lossy()).unwrap();
    let claim = Claim::new("cand-persist", "Persisted claim", None);
    db.insert_claim(&claim).unwrap();

    let updated = db.record_verification(&claim.id, "Pass", "[]").unwrap();
    assert_eq!(updated, 1, "exactly one row should update");

    let verified = db.get_verified_claims("cand-persist").unwrap();
    assert_eq!(verified.len(), 1);
    assert_eq!(verified[0].id, claim.id);
}

#[test]
fn verification_commands_survive_a_database_round_trip() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::new(&tmp.path().join("hb-test.db").to_string_lossy()).unwrap();
    let mut claim = Claim::new("cand-roundtrip", "Round trip", Some("file:///repo"));
    claim.add_command("cargo test", Some("test result: ok"), 90);
    claim.add_command("grep -q TODO README.md", None, 5);
    let submitted = claim.verification_commands.clone();
    db.insert_claim(&claim).unwrap();

    let loaded = db
        .get_claim(&claim.id)
        .unwrap()
        .expect("claim must be findable");

    assert_eq!(loaded.verification_commands, submitted);
    assert_eq!(loaded.status, VerificationStatus::Pending);
    assert_eq!(loaded.checksum, claim.checksum);
}

/// The defect this guards: verification commands were never persisted, so every
/// reloaded claim had an empty command list and verified nothing.
#[test]
fn claim_without_verification_commands_is_refused_not_passed() {
    let claim = Claim::new(
        "cand-empty",
        "I am the prime developer of the Linux kernel",
        None,
    );

    let err = Verifier::new().verify(&claim).unwrap_err();

    assert!(
        err.to_string().contains("no verification commands"),
        "expected an explicit refusal, got: {err}"
    );
}

/// `--expect ""` makes `output.contains("")` trivially true, so the command
/// silently degrades to an exit-code check while still reading like a content
/// assertion. It must be refused rather than quietly accepted.
#[test]
fn a_command_expecting_the_empty_string_is_refused() {
    let repo = tempfile::tempdir().unwrap();
    make_git_repo(repo.path());
    let mut claim = Claim::new(
        "cand-blank-expect",
        "Tamper target",
        Some(&format!("file://{}", repo.path().display())),
    );
    claim.add_command("cat Cargo.toml", Some(""), 5);

    let err = Verifier::new().verify(&claim).unwrap_err();
    assert!(
        err.to_string().contains("expects an empty string"),
        "expected an explicit refusal, got: {err}"
    );

    // The tamper path shares the same gate, so it must refuse too.
    let tamper_err = TamperDetector::new().run_tamper_suite(&claim).unwrap_err();
    assert!(
        tamper_err.to_string().contains("expects an empty string"),
        "expected the tamper suite to refuse as well, got: {tamper_err}"
    );
}

/// A command with no `--expect` at all is a legitimate exit-code-only check and
/// must keep working; the refusal above is about the empty string, not about
/// having no expectation.
#[test]
fn a_command_with_no_expected_output_still_verifies_on_its_exit_code() {
    let repo = tempfile::tempdir().unwrap();
    make_git_repo(repo.path());
    let mut claim = Claim::new(
        "cand-exit-only",
        "Exit-code-only claim",
        Some(&format!("file://{}", repo.path().display())),
    );
    claim.add_command("cat Cargo.toml", None, 5);

    let verified = Verifier::new().verify(&claim).unwrap();
    assert_eq!(verified.status, VerificationStatus::Pass);

    let failing = Claim::new(
        "cand-exit-only-fail",
        "Exit-code-only claim that fails",
        Some(&format!("file://{}", repo.path().display())),
    );
    let mut failing = failing;
    failing.add_command("cat not-there.toml", None, 5);
    assert_eq!(
        Verifier::new().verify(&failing).unwrap().status,
        VerificationStatus::Fail,
        "an exit-code-only command must still be able to fail"
    );
}

#[test]
fn tamper_suite_refuses_a_claim_with_nothing_to_verify() {
    let repo = tempfile::tempdir().unwrap();
    make_git_repo(repo.path());
    let claim = Claim::new(
        "cand-tamper-empty",
        "Nothing to check",
        Some(&format!("file://{}", repo.path().display())),
    );

    let err = TamperDetector::new().run_tamper_suite(&claim).unwrap_err();

    assert!(
        err.to_string().contains("no verification commands"),
        "an inert suite must not report \"0/6 caught\"; got: {err}"
    );
}

/// The defect this guards: `verify` looked claims up by candidate id filtered
/// on `status = 'Pass'`, so a freshly submitted Pending claim was unreachable.
#[test]
fn a_pending_claim_is_reachable_by_its_own_id() {
    let repo = tempfile::tempdir().unwrap();
    make_git_repo(repo.path());
    let tmp = tempfile::tempdir().unwrap();
    let db = Database::new(&tmp.path().join("hb-test.db").to_string_lossy()).unwrap();
    let mut claim = Claim::new(
        "cand-pending",
        "Fixture builds",
        Some(&format!("file://{}", repo.path().display())),
    );
    claim.add_command("cat Cargo.toml", Some("fixture"), 5);
    db.insert_claim(&claim).unwrap();

    let loaded = db
        .get_claim(&claim.id)
        .unwrap()
        .expect("Pending claim must load");

    assert_eq!(loaded.status, VerificationStatus::Pending);
    assert_eq!(loaded.id, claim.id);
    let result = Verifier::new().verify(&loaded).unwrap();
    assert_eq!(result.status, VerificationStatus::Pass);
    assert_eq!(result.evidence.len(), 1);
    assert!(!result.evidence[0].output.trim().is_empty());
}

#[test]
fn a_claim_checksum_changes_when_its_commands_change() {
    // Without the commands inside the checksum, editing what a stored claim is
    // checked against leaves its checksum intact and nothing notices.
    let mut claim = Claim::new("cand-cover", "Checksum covers the checks", None);
    claim.add_command("cargo test", Some("ok"), 60);
    let with_test = claim.checksum.clone();

    claim.add_command("grep -q TODO README.md", None, 5);
    assert_ne!(with_test, claim.checksum);

    let mut swapped = Claim::new("cand-cover", "Checksum covers the checks", None);
    swapped.add_command("echo trivially-true", None, 5);
    assert_ne!(
        swapped.checksum, with_test,
        "a command that proves nothing must not checksum the same as one that runs the tests"
    );
}

#[test]
fn an_unknown_verification_status_is_rejected_rather_than_defaulted() {
    // The root cause of the "every claim came back Pass" behaviour: a status
    // read out of the database that is not a known variant must fail, not
    // silently become the default.
    assert_eq!(
        "Pass".parse::<VerificationStatus>().unwrap(),
        VerificationStatus::Pass
    );
    assert_eq!(
        "Pending".parse::<VerificationStatus>().unwrap(),
        VerificationStatus::Pending
    );
    let err = "TotallyVerified"
        .parse::<VerificationStatus>()
        .expect_err("an unknown status must not parse");
    assert!(err.contains("unknown verification status"), "got: {err}");
    assert_ne!(
        VerificationStatus::default(),
        VerificationStatus::Pass,
        "the default must not be Pass, or a missing status reads as verified"
    );
}

#[test]
fn aggregate_stats_reflect_recorded_claims() {
    use hirebridge::analytics::AnalyticsEngine;

    let tmp = tempfile::tempdir().unwrap();
    let db = Database::new(&tmp.path().join("hb-stats.db").to_string_lossy()).unwrap();
    let mut a = Claim::new("cand-a", "I know Rust", None);
    let mut b = Claim::new("cand-b", "I know Go", None);
    b.id.push_str("-b");
    a.id.push_str("-a");
    db.insert_claim(&a).unwrap();
    db.insert_claim(&b).unwrap();
    db.record_verification(&a.id, "Pass", "[]").unwrap();

    let stats = AnalyticsEngine::new(db)
        .aggregate_pass_rate()
        .expect("a readable database should aggregate");
    assert_eq!(stats.total_candidates, 2);
    assert_eq!(stats.total_claims, 2);
    assert_eq!(stats.total_passes, 1);
    assert_eq!(stats.total_fails, 0);
    assert!((stats.overall_pass_rate - 50.0).abs() < 1e-9);
}

#[tokio::test]
async fn http_metrics_render_real_series_with_the_http_bucket_set() {
    let api = test_routes_recording(None);

    for _ in 0..10 {
        let res = warp::test::request()
            .path("/api/candidates")
            .reply(&api)
            .await;
        assert_eq!(res.status(), 200, "/api/candidates should answer 200");
    }

    let _guard = RENDER_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let body = global_metrics().render();
    // `/api/candidates` is not touched by any other test in this binary, so the
    // delta below is exact rather than "at least".
    let series =
        "http_requests_total{method=\"GET\",route=\"/api/candidates\",status_class=\"2xx\"}";
    assert_eq!(
        series_value(&body, series),
        Some(10.0),
        "counter must move by exactly the requests made:\n{body}"
    );

    let duration = "route=\"/api/candidates\"";
    assert!(
        has_bucket(&body, "http_request_duration_seconds", duration, "0.05"),
        "http histogram is missing its finest bucket:\n{body}"
    );
    assert!(
        has_bucket(&body, "http_request_duration_seconds", duration, "5"),
        "http histogram is missing its coarsest finite bucket:\n{body}"
    );
    assert!(
        !has_bucket(&body, "http_request_duration_seconds", duration, "60"),
        "the verification histogram's 60s bound leaked into the http histogram:\n{body}"
    );

    // Negative control: a route no request ever reached must have no series at
    // all, otherwise "the counter moved" proves nothing. The control is the
    // POST variant of a route that IS exercised, so the control proves the
    // absence is about the method that was never used and not about the route
    // being unvisited by luck.
    assert_eq!(
        series_value(
            &body,
            "http_requests_total{method=\"POST\",route=\"/api/stats\""
        ),
        None,
        "a method+route combination no request used must not have a series:\n{body}"
    );
}

#[test]
fn verification_histogram_reports_gate_pass_and_fail_with_its_own_buckets() {
    let repo = tempfile::tempdir().unwrap();
    make_git_repo(repo.path());
    let mut passing = Claim::new(
        "cand-metrics-pass",
        "Metrics pass",
        Some(&format!("file://{}", repo.path().display())),
    );
    passing.add_command("cat Cargo.toml", Some("fixture"), 5);

    let mut failing = Claim::new(
        "cand-metrics-fail",
        "Metrics fail",
        Some("file:///nonexistent/hb-nope"),
    );
    failing.add_command("echo hi", None, 5);

    let verifier = Verifier::new();
    let _guard = RENDER_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    assert_eq!(
        verifier.verify(&passing).unwrap().status,
        VerificationStatus::Pass
    );
    assert_eq!(
        verifier.verify(&failing).unwrap().status,
        VerificationStatus::Fail
    );

    let body = global_metrics().render();
    for outcome in ["pass", "fail"] {
        let series = format!("layer=\"gate\",outcome=\"{outcome}\"");
        assert!(
            has_bucket(&body, "verification_duration_seconds", &series, "0.1"),
            "verification histogram missing le=0.1 for {series}:\n{body}"
        );
        assert!(
            has_bucket(&body, "verification_duration_seconds", &series, "60"),
            "verification histogram missing le=60 for {series}:\n{body}"
        );
        assert!(
            !has_bucket(&body, "verification_duration_seconds", &series, "0.05"),
            "the http histogram's 0.05 bound leaked into the verification histogram for {series}:\n{body}"
        );
    }
}

#[tokio::test]
async fn github_sync_refuses_instead_of_claiming_a_sync_it_never_did() {
    let routes = test_routes(None);

    let response = warp::test::request()
        .method("POST")
        .path("/api/github/sync?candidate=octocat")
        .reply(&routes)
        .await;

    assert_eq!(
        response.status(),
        501,
        "an unimplemented sync must not answer 200"
    );

    let body = String::from_utf8(response.body().to_vec()).unwrap();
    assert!(
        !body.contains("\"synced\""),
        "the response still claims a completed sync: {body}"
    );
    assert!(
        body.contains("not_implemented"),
        "the response must name its own status: {body}"
    );
}

#[test]
fn two_claims_in_the_same_second_get_different_ids() {
    // A bare second-resolution timestamp made these collide, and the second
    // INSERT then died on the primary key and lost the claim.
    let first = Claim::new("c1", "same text", None);
    let second = Claim::new("c2", "same text", None);
    assert_ne!(
        first.id, second.id,
        "claims created in the same second must not share an id"
    );
}

/// A pull request exactly as GitHub's *list* endpoint returns it: `merged` is
/// absent, and only `merged_at` says whether it was merged. Declaring a `merged`
/// field made every list element fail to deserialize, so `git-hub-sync` could
/// never succeed against a real repository.
const GITHUB_LIST_PR: &str = r#"{
  "number": 1,
  "title": "Fix the gate",
  "state": "closed",
  "created_at": "2026-01-02T03:04:05Z",
  "merged_at": "2026-01-03T04:05:06Z",
  "user": { "login": "octocat", "id": 583231, "avatar_url": null }
}"#;

#[test]
fn a_pull_request_from_the_list_endpoint_deserializes_without_a_merged_field() {
    let pr: hirebridge::github::GitHubPR =
        serde_json::from_str(GITHUB_LIST_PR).expect("the list endpoint sends no `merged` field");
    assert_eq!(pr.number, 1);
    assert_eq!(pr.state, "closed");
    assert!(
        pr.merged(),
        "merged_at is present, so this pull request was merged"
    );
}

#[test]
fn merged_is_derived_from_merged_at_not_deserialized() {
    let unmerged = GITHUB_LIST_PR.replace("\"2026-01-03T04:05:06Z\"", "null");
    let open: hirebridge::github::GitHubPR = serde_json::from_str(&unmerged).unwrap();
    assert!(
        !open.merged(),
        "an unmerged pull request has a null merged_at"
    );
}

fn harness_task(outcome: ExpectedOutcome) -> hirebridge::harness::Task {
    hirebridge::harness::Task {
        id: "task-expectation".to_string(),
        title: "prove the expectation matters".to_string(),
        description: "fixture".to_string(),
        repo_url: None,
        setup_commands: Vec::new(),
        verify_commands: vec!["printf 'zzz-unrelated'".to_string()],
        timeout_seconds: 30,
        expected_outcome: outcome,
    }
}

#[test]
fn a_task_that_expects_nothing_is_refused_rather_than_always_passing() {
    let harness = Harness::new(30);
    let result = harness.execute_task(&harness_task(ExpectedOutcome::Pass(String::new())), "alice");
    let Err(err) = result else {
        panic!("an empty expectation can never fail, so it must not be accepted");
    };
    assert!(
        err.to_string().contains("can never fail"),
        "unhelpful error: {err}"
    );
}

#[test]
fn a_task_checking_only_its_exit_code_is_still_allowed() {
    let harness = Harness::new(30);
    let result = harness
        .execute_task(&harness_task(ExpectedOutcome::ExitCode(0)), "alice")
        .expect("an exit-code check is a real check, not a neutered one");
    assert_eq!(result.status, VerificationStatus::Pass);
}
