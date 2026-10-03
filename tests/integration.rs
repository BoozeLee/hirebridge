use hirebridge::claim::{Claim, VerificationStatus, Evidence};
use hirebridge::db::Database;
use hirebridge::exec;
use hirebridge::tamper::TamperDetector;
use hirebridge::mission::{MissionEvaluator, Mission, MissionType, Difficulty};
use hirebridge::profdev::{ProfessionalDevEngine, CompetencyProfile, SkillProficiency, SkillLevel, CompetencyGap};
use hirebridge::github::GitHubClient;
use hirebridge::verify::Verifier;
use std::path::{Path, PathBuf};
use std::time::Instant;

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
    let c1 = Claim::new("cand-1", "I know Rust", Some("https://github.com/test/repo"));
    let c2 = Claim::new("cand-1", "I know Rust", Some("https://github.com/test/repo"));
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
    let result = evaluator.evaluate("test-mission-2", "cand-1", "completed but failed").unwrap();
    assert_eq!(result.status, VerificationStatus::Fail);
}

#[test]
fn profdev_analyzes_gaps_correctly() {
    let engine = ProfessionalDevEngine::new();
    let candidate = CompetencyProfile {
        candidate_id: "cand-1".to_string(),
        skills: vec![
            SkillProficiency { name: "Rust".to_string(), level: SkillLevel::Advanced, years_experience: 3.0 },
        ],
        experience_years: 4.0,
        certifications: vec![],
        role_target: "Engineer".to_string(),
    };
    let required = vec![
        SkillProficiency { name: "Rust".to_string(), level: SkillLevel::Expert, years_experience: 5.0 },
        SkillProficiency { name: "Python".to_string(), level: SkillLevel::Intermediate, years_experience: 2.0 },
    ];
    let gaps = engine.analyze_gaps(&candidate, &required);
    assert_eq!(gaps.len(), 2);
    assert!(gaps.iter().any(|g| g.skill_name == "Rust" && g.gap_magnitude == 1));
    assert!(gaps.iter().any(|g| g.skill_name == "Python" && g.gap_magnitude == 3));
}

#[test]
fn profdev_recommends_learning_for_gaps() {
    let engine = ProfessionalDevEngine::new();
    let gaps = vec![
        CompetencyGap {
            skill_name: "Rust".to_string(),
            required_level: SkillLevel::Intermediate,
            current_level: SkillLevel::Beginner,
            gap_magnitude: 2,
        },
    ];
    let resources = engine.recommend_learning(&gaps);
    assert!(resources.len() > 0);
    assert!(resources.iter().all(|r| r.skill_name == "Rust"));
}

#[test]
fn profdev_finds_mentors_for_gap_skills() {
    let engine = ProfessionalDevEngine::new();
    let gaps = vec![
        CompetencyGap {
            skill_name: "Rust".to_string(),
            required_level: SkillLevel::Advanced,
            current_level: SkillLevel::Beginner,
            gap_magnitude: 2,
        },
    ];
    let matches = engine.find_mentors(&gaps);
    assert!(matches.len() > 0);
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
    assert_eq!(
        client.repo_path("https://github.com/foo/bar"),
        "foo/bar"
    );
}

#[test]
fn run_timed_returns_output_and_zero_exit() {
    let tmp = tempfile::tempdir().unwrap();
    let (output, code) = exec::run_timed("echo ok", tmp.path(), 5).unwrap();
    assert_eq!(code, 0);
    assert!(output.contains("ok"), "output was: {output}");
}

#[test]
fn run_timed_kills_hanging_command() {
    let tmp = tempfile::tempdir().unwrap();
    let start = Instant::now();
    let (output, code) = exec::run_timed("sleep 30", tmp.path(), 1).unwrap();
    assert_eq!(code, exec::TIMEOUT_EXIT_CODE);
    assert!(output.contains("timed out"), "output was: {output}");
    assert!(start.elapsed().as_secs() < 10, "timeout was not enforced");
}

#[test]
fn verify_fails_when_clone_fails() {
    let mut claim = Claim::new("cand-clone", "I built this repo", Some("file:///nonexistent/hb-nope"));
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
    assert_eq!(result.status, VerificationStatus::Pass, "evidence: {:?}", result.evidence);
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

    let updated = db
        .record_verification(&claim.id, "Pass", "[]")
        .unwrap();
    assert_eq!(updated, 1, "exactly one row should update");

    let verified = db.get_verified_claims("cand-persist").unwrap();
    assert_eq!(verified.len(), 1);
    assert_eq!(verified[0].id, claim.id);
}