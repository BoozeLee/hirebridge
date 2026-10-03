use hirebridge::claim::{Claim, VerificationStatus};
use hirebridge::db::Database;
use hirebridge::exec;
use hirebridge::github::GitHubClient;
use hirebridge::mission::{Difficulty, Mission, MissionEvaluator, MissionType};
use hirebridge::profdev::{
    CompetencyGap, CompetencyProfile, ProfessionalDevEngine, SkillLevel, SkillProficiency,
};
use hirebridge::serve::routes;
use hirebridge::tamper::TamperDetector;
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

fn make_git_repo(dir: &Path) -> PathBuf {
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
    std::fs::write(dir.join("Cargo.toml"), "[package]\nname = \"fixture\"\n").unwrap();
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

#[test]
fn tamper_detector_seeds_six_mutations() {
    let detector = TamperDetector::new();
    let repo_path = PathBuf::from("/tmp/test-repo");
    let mutations = detector.seed_mutations(&repo_path);
    assert_eq!(mutations.len(), 6);
}

#[test]
fn mission_evaluator_add_and_evaluate() {
    let mut evaluator = MissionEvaluator::new();
    let mission = Mission {
        id: "test-mission".to_string(),
        title: "Test Mission".to_string(),
        description: "A test".to_string(),
        mission_type: MissionType::StrategicPlanning,
        difficulty: Difficulty::Medium,
        duration_minutes: 30,
        success_criteria: vec!["completed".to_string()],
        failure_criteria: vec!["failed".to_string()],
    };
    evaluator.add_mission(mission);
    let result = evaluator.evaluate("test-mission", "cand-1", "completed successfully with a longer output that exceeds 100 characters threshold for triggering adaptive challenge scenarios in the mission evaluation system").unwrap();
    assert_eq!(result.status, VerificationStatus::Pass);
    assert!(result.adaptive_challenge_triggered);
}

#[test]
fn mission_evaluator_fails_on_failure_criterion() {
    let mut evaluator = MissionEvaluator::new();
    let mission = Mission {
        id: "test-mission-2".to_string(),
        title: "Test Mission 2".to_string(),
        description: "A test".to_string(),
        mission_type: MissionType::StrategicPlanning,
        difficulty: Difficulty::Medium,
        duration_minutes: 30,
        success_criteria: vec!["completed".to_string()],
        failure_criteria: vec!["failed".to_string()],
    };
    evaluator.add_mission(mission);
    let result = evaluator
        .evaluate("test-mission-2", "cand-1", "completed but failed")
        .unwrap();
    assert_eq!(result.status, VerificationStatus::Fail);
}

#[test]
fn profdev_analyzes_gaps_correctly() {
    let engine = ProfessionalDevEngine::new();
    let candidate = CompetencyProfile {
        candidate_id: "cand-1".to_string(),
        skills: vec![SkillProficiency {
            name: "Rust".to_string(),
            level: SkillLevel::Advanced,
            years_experience: 3.0,
        }],
        experience_years: 4.0,
        certifications: vec![],
        role_target: "Engineer".to_string(),
    };
    let required = vec![
        SkillProficiency {
            name: "Rust".to_string(),
            level: SkillLevel::Expert,
            years_experience: 5.0,
        },
        SkillProficiency {
            name: "Python".to_string(),
            level: SkillLevel::Intermediate,
            years_experience: 2.0,
        },
    ];
    let gaps = engine.analyze_gaps(&candidate, &required);
    assert_eq!(gaps.len(), 2);
    assert!(gaps
        .iter()
        .any(|g| g.skill_name == "Rust" && g.gap_magnitude == 1));
    assert!(gaps
        .iter()
        .any(|g| g.skill_name == "Python" && g.gap_magnitude == 3));
}

#[test]
fn profdev_recommends_learning_for_gaps() {
    let engine = ProfessionalDevEngine::new();
    let gaps = vec![CompetencyGap {
        skill_name: "Rust".to_string(),
        required_level: SkillLevel::Intermediate,
        current_level: SkillLevel::Beginner,
        gap_magnitude: 2,
    }];
    let resources = engine.recommend_learning(&gaps);
    assert!(!resources.is_empty());
    assert!(resources.iter().all(|r| r.skill_name == "Rust"));
}

#[test]
fn profdev_finds_mentors_for_gap_skills() {
    let engine = ProfessionalDevEngine::new();
    let gaps = vec![CompetencyGap {
        skill_name: "Rust".to_string(),
        required_level: SkillLevel::Advanced,
        current_level: SkillLevel::Beginner,
        gap_magnitude: 2,
    }];
    let matches = engine.find_mentors(&gaps);
    assert!(!matches.is_empty());
    assert!(matches[0].match_score > 0.0);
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
fn tamper_suite_catches_mutations_and_restores_repo() {
    let repo = tempfile::tempdir().unwrap();
    make_git_repo(repo.path());
    let mut claim = Claim::new(
        "cand-tamper",
        "Tamper target",
        Some(&format!("file://{}", repo.path().display())),
    );
    claim.add_command("cat Cargo.toml", Some("fixture"), 5);

    let result = TamperDetector::new().run_tamper_suite(&claim).unwrap();
    assert_eq!(result.total, 6);
    // Exactly the Cargo.toml deletion flips verification; if restore between
    // mutations were broken, every later mutation would also count as caught.
    assert_eq!(result.caught, 1, "caught: {caught}", caught = result.caught);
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

    let stats = AnalyticsEngine::new(db).aggregate_pass_rate();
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
