use crate::claim::{Claim, Evidence, VerificationResult, VerificationStatus};
use crate::exec;
use crate::metrics;
use anyhow::{bail, Result};
use chrono::Utc;
use std::path::Path;
use std::time::Instant;
use tempfile::TempDir;

const DEFAULT_TIMEOUT_SECS: u64 = 60;
const CLONE_TIMEOUT_SECS: u64 = 120;

/// Rejects a claim that has nothing to verify.
///
/// A claim with no commands used to fall through the empty verification loop
/// with `all_passed` still true and come back `Pass`, so any claim in the
/// database verified successfully without a single command being run. There is
/// no honest result to report for "nothing was checked", so this is an error.
///
/// The empty-expectation check lives here rather than in `Claim::add_command`
/// because a claim loaded from the database never passes through that method,
/// so validating there would miss every persisted command. `--expect ""` makes
/// `output.contains(expected)` trivially true, which silently reduces the
/// command to an exit-code check while it still reads like a content assertion.
pub fn require_verification_commands(claim: &Claim) -> Result<()> {
    if claim.verification_commands.is_empty() {
        bail!(
            "claim {} has no verification commands, so there is nothing to verify; \
             re-submit it with at least one --verify command",
            claim.id
        );
    }
    if let Some(cmd) = claim
        .verification_commands
        .iter()
        .find(|cmd| cmd.expected_output.as_deref() == Some(""))
    {
        bail!(
            "claim {} command {:?} expects an empty string, which every output contains; \
             that command can never fail on its output. Pass --expect <TEXT>, or drop \
             --expect to check the exit code alone",
            claim.id,
            cmd.command
        );
    }
    Ok(())
}

pub struct Verifier {
    timeout_seconds: u64,
}

impl Default for Verifier {
    fn default() -> Self {
        Self::new()
    }
}

impl Verifier {
    pub fn new() -> Self {
        Verifier {
            timeout_seconds: DEFAULT_TIMEOUT_SECS,
        }
    }

    pub fn with_timeout(timeout_seconds: u64) -> Self {
        Verifier { timeout_seconds }
    }

    /// Clones the claim's repo (when it has one) into a temp dir and verifies
    /// there. A failed clone records a Fail result instead of verifying
    /// against an empty dir.
    ///
    /// This is the `gate` metric boundary: the recorded duration covers the
    /// clone and every command, which is what an operator waiting on the gate
    /// actually experiences.
    pub fn verify(&self, claim: &Claim) -> Result<VerificationResult> {
        let started = Instant::now();
        let result = self.verify_cloned(claim);
        let outcome = match &result {
            Ok(verified) => metrics::outcome_of(Some(&verified.status), &verified.evidence),
            Err(_) => metrics::Outcome::Error,
        };
        metrics::record_verification(metrics::Layer::Gate, outcome, started.elapsed());
        result
    }

    fn verify_cloned(&self, claim: &Claim) -> Result<VerificationResult> {
        require_verification_commands(claim)?;
        let temp_dir = TempDir::new()?;
        if let Some(url) = &claim.repo_url {
            if let Err(clone_err) = exec::clone_repo(url, temp_dir.path(), CLONE_TIMEOUT_SECS) {
                return Ok(self.failed_result(
                    claim,
                    Evidence {
                        command: format!("git clone --depth 1 {}", url),
                        output: format!("clone failed: {}", clone_err),
                        exit_code: 1,
                        timestamp: Utc::now(),
                    },
                ));
            }
        }
        self.verify_against(claim, temp_dir.path())
    }

    /// Runs the claim's verification commands inside `repo` without cloning.
    ///
    /// Deliberately un-instrumented: it is the shared primitive behind both
    /// `verify` and the tamper suite (which calls it six times per claim), so
    /// recording here would multiply every gate's counted time by seven.
    pub fn verify_against(&self, claim: &Claim, repo: &Path) -> Result<VerificationResult> {
        let mut evidence = Vec::new();
        let mut all_passed = true;

        for cmd in &claim.verification_commands {
            let (output, exit_code, _elapsed) =
                crate::isolation::run(&cmd.command, repo, self.timeout_seconds)?;
            let stdout_ok = cmd
                .expected_output
                .as_ref()
                .map(|expected| output.contains(expected))
                .unwrap_or(true);
            let passed = exit_code == 0 && stdout_ok;

            evidence.push(Evidence {
                command: cmd.command.clone(),
                output,
                exit_code,
                timestamp: Utc::now(),
            });

            if !passed {
                all_passed = false;
            }
        }

        Ok(VerificationResult {
            claim_id: claim.id.clone(),
            status: if all_passed {
                VerificationStatus::Pass
            } else {
                VerificationStatus::Fail
            },
            evidence,
            checksum: claim.checksum.clone(),
            timestamp: Utc::now(),
        })
    }

    fn failed_result(&self, claim: &Claim, evidence: Evidence) -> VerificationResult {
        VerificationResult {
            claim_id: claim.id.clone(),
            status: VerificationStatus::Fail,
            evidence: vec![evidence],
            checksum: claim.checksum.clone(),
            timestamp: Utc::now(),
        }
    }
}
