use crate::claim::{Evidence, VerificationStatus};
use crate::exec;
use crate::metrics;
use anyhow::{bail, Context, Result};
use chrono::Utc;
use std::path::Path;
use std::time::Instant;

pub struct Task {
    pub id: String,
    pub title: String,
    pub description: String,
    pub repo_url: Option<String>,
    pub setup_commands: Vec<String>,
    pub verify_commands: Vec<String>,
    pub timeout_seconds: u64,
    pub expected_outcome: ExpectedOutcome,
}

pub enum ExpectedOutcome {
    Pass(String),
    ExitCode(i32),
    Both(String, i32),
}

/// Rejects an expectation that can never fail.
///
/// `Pass("")` and `Both("", _)` ask whether an output contains the empty string,
/// which every output does, so the task reported `Pass` no matter what the
/// command did. `ExitCode` on its own is a real check and is allowed through.
pub fn require_expected_outcome(outcome: &ExpectedOutcome) -> Result<()> {
    let unfailable = match outcome {
        ExpectedOutcome::Pass(expected) | ExpectedOutcome::Both(expected, _) => expected.is_empty(),
        ExpectedOutcome::ExitCode(_) => false,
    };
    if unfailable {
        bail!(
            "a task expectation of \"\" can never fail, because every output contains the empty \
             string; pass --expected <TEXT>, or use --outcome exit --exit-code <N> to check the \
             exit code alone"
        );
    }
    Ok(())
}

pub struct TaskResult {
    pub task_id: String,
    pub candidate_id: String,
    pub status: VerificationStatus,
    pub evidence: Vec<Evidence>,
    pub duration_seconds: u64,
    pub checksum: String,
    pub timestamp: chrono::DateTime<chrono::Utc>,
}

pub struct Harness {
    timeout_seconds: u64,
}

impl Harness {
    pub fn new(timeout_seconds: u64) -> Self {
        Harness { timeout_seconds }
    }

    /// Runs the task end to end and reports it as the `harness` metric layer.
    pub fn execute_task(&self, task: &Task, candidate_id: &str) -> Result<TaskResult> {
        let started = Instant::now();
        let result = self.run_task(task, candidate_id);
        let outcome = match &result {
            Ok(ran) => metrics::outcome_of(Some(&ran.status), &ran.evidence),
            Err(_) => metrics::Outcome::Error,
        };
        metrics::record_verification(metrics::Layer::Harness, outcome, started.elapsed());
        result
    }

    fn run_task(&self, task: &Task, candidate_id: &str) -> Result<TaskResult> {
        require_expected_outcome(&task.expected_outcome)?;
        let start = Instant::now();
        let temp_dir = tempfile::tempdir().context("Failed to create temp dir")?;
        if let Some(url) = &task.repo_url {
            if let Err(clone_err) = exec::clone_repo(url, temp_dir.path(), CLONE_TIMEOUT_SECS) {
                return Ok(TaskResult {
                    task_id: task.id.clone(),
                    candidate_id: candidate_id.to_string(),
                    status: VerificationStatus::Fail,
                    evidence: vec![Evidence {
                        command: format!("git clone --depth 1 {}", url),
                        output: format!("clone failed: {}", clone_err),
                        exit_code: 1,
                        timestamp: Utc::now(),
                    }],
                    duration_seconds: start.elapsed().as_secs(),
                    checksum: String::new(),
                    timestamp: Utc::now(),
                });
            }
        }
        let repo_path = temp_dir.path().to_path_buf();

        let mut evidence = Vec::new();
        for cmd in &task.setup_commands {
            let result = self.run_command(cmd, &repo_path)?;
            evidence.push(result);
        }

        let mut all_passed = true;
        for cmd in &task.verify_commands {
            let result = self.run_command(cmd, &repo_path)?;
            evidence.push(result.clone());

            let passed = match &task.expected_outcome {
                ExpectedOutcome::Pass(expected) => result.output.contains(expected),
                ExpectedOutcome::ExitCode(code) => result.exit_code == *code,
                ExpectedOutcome::Both(expected, code) => {
                    result.output.contains(expected) && result.exit_code == *code
                }
            };

            if !passed {
                all_passed = false;
            }
        }

        let duration = start.elapsed().as_secs();

        Ok(TaskResult {
            task_id: task.id.clone(),
            candidate_id: candidate_id.to_string(),
            status: if all_passed {
                VerificationStatus::Pass
            } else {
                VerificationStatus::Fail
            },
            evidence,
            duration_seconds: duration,
            checksum: String::new(),
            timestamp: Utc::now(),
        })
    }

    fn run_command(&self, command: &str, cwd: &Path) -> Result<Evidence> {
        let (output, exit_code, _elapsed) =
            crate::isolation::run(command, cwd, self.timeout_seconds)?;

        Ok(Evidence {
            command: command.to_string(),
            output,
            exit_code,
            timestamp: Utc::now(),
        })
    }
}

const CLONE_TIMEOUT_SECS: u64 = 120;
