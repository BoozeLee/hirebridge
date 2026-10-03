use crate::claim::{Claim, Evidence, VerificationResult, VerificationStatus};
use crate::exec;
use anyhow::Result;
use chrono::Utc;
use std::path::Path;
use tempfile::TempDir;

const DEFAULT_TIMEOUT_SECS: u64 = 60;
const CLONE_TIMEOUT_SECS: u64 = 120;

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

    /// Clones the claim's repo (when it has one) into a temp dir and verifies there.
    /// A failed clone records a Fail result instead of verifying against an empty dir.
    pub fn verify(&self, claim: &Claim) -> Result<VerificationResult> {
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
    pub fn verify_against(&self, claim: &Claim, repo: &Path) -> Result<VerificationResult> {
        let mut evidence = Vec::new();
        let mut all_passed = true;

        for cmd in &claim.verification_commands {
            let (output, exit_code) = exec::run_timed(&cmd.command, repo, self.timeout_seconds)?;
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
