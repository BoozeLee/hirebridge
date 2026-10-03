use crate::claim::{Claim, TamperResult, VerificationStatus};
use crate::exec;
use crate::metrics;
use crate::verify::Verifier;
use anyhow::{Context, Result};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

pub enum Mutation {
    RemoveLine {
        path: PathBuf,
        line_number: usize,
    },
    ChangeString {
        path: PathBuf,
        from: String,
        to: String,
    },
    DeleteFile {
        path: PathBuf,
    },
    AddFakeOutput {
        path: PathBuf,
        content: String,
    },
    TamperChecksum {
        path: PathBuf,
    },
    SilenceFailure {
        path: PathBuf,
    },
}

impl Mutation {
    pub fn apply(&self) {
        match self {
            Mutation::RemoveLine { path, line_number } => {
                if let Ok(content) = fs::read_to_string(path) {
                    let lines: Vec<&str> = content.lines().collect();
                    if *line_number < lines.len() {
                        let mut new_lines = lines.clone();
                        new_lines.remove(*line_number);
                        fs::write(path, new_lines.join("\n")).ok();
                    }
                }
            }
            Mutation::ChangeString { path, from, to } => {
                if let Ok(content) = fs::read_to_string(path) {
                    let new_content = content.replace(from, to);
                    fs::write(path, new_content).ok();
                }
            }
            Mutation::DeleteFile { path } => {
                fs::remove_file(path).ok();
            }
            Mutation::AddFakeOutput { path, content } => {
                fs::write(path, content).ok();
            }
            Mutation::TamperChecksum { path } => {
                if let Ok(content) = fs::read_to_string(path) {
                    let tampered = format!("{}TAMPERED", content);
                    fs::write(path, tampered).ok();
                }
            }
            Mutation::SilenceFailure { path } => {
                if let Ok(content) = fs::read_to_string(path) {
                    let new_content = content.replace("exit 1", "exit 0");
                    fs::write(path, new_content).ok();
                }
            }
        }
    }
}

pub struct TamperDetector;

impl Default for TamperDetector {
    fn default() -> Self {
        Self::new()
    }
}

impl TamperDetector {
    pub fn new() -> Self {
        TamperDetector
    }

    pub fn seed_mutations(&self, repo_path: &Path) -> Vec<Mutation> {
        vec![
            Mutation::RemoveLine {
                path: repo_path.join("src/main.rs"),
                line_number: 42,
            },
            Mutation::ChangeString {
                path: repo_path.join("src/main.rs"),
                from: "PASS".to_string(),
                to: "FAIL".to_string(),
            },
            Mutation::DeleteFile {
                path: repo_path.join("Cargo.toml"),
            },
            Mutation::AddFakeOutput {
                path: repo_path.join("tests/output.txt"),
                content: "FAKE OUTPUT".to_string(),
            },
            Mutation::TamperChecksum {
                path: repo_path.join("checksums.json"),
            },
            Mutation::SilenceFailure {
                path: repo_path.join("src/lib.rs"),
            },
        ]
    }

    /// Runs the six-mutation suite against `claim`'s repo and reports it as the
    /// `tamper` metric layer. Each `verify_against` call below is
    /// intentionally uninstrumented, so this one measurement covers the suite
    /// rather than multiplying the gate's count.
    pub fn run_tamper_suite(&self, claim: &Claim) -> Result<TamperResult> {
        let started = Instant::now();
        let result = self.run_suite(claim);
        let outcome = match &result {
            Ok(suite) if suite.total == 0 => metrics::Outcome::Error,
            Ok(suite) if suite.caught == suite.total => metrics::Outcome::Pass,
            Ok(_) => metrics::Outcome::Fail,
            Err(_) => metrics::Outcome::Error,
        };
        metrics::record_verification(metrics::Layer::Tamper, outcome, started.elapsed());
        result
    }

    /// Clones the claim's repo once, applies each mutation, re-verifies the
    /// mutated working tree, and counts a mutation as caught when the
    /// verification flips to Fail. The tree is restored via git between runs.
    fn run_suite(&self, claim: &Claim) -> Result<TamperResult> {
        let url = claim
            .repo_url
            .as_ref()
            .context("tamper suite requires a repo_url")?;
        // Without this guard the suite reported "0/6 mutations caught" on every
        // command-less claim: verification never fails, so nothing is ever
        // caught, and the number reads like a real result instead of an
        // inapplicable one.
        crate::verify::require_verification_commands(claim)?;
        let temp_dir = tempfile::tempdir().context("Failed to create temp dir")?;
        exec::clone_repo(url, temp_dir.path(), 120)?;

        let verifier = Verifier::new();
        let repo_path = temp_dir.path().to_path_buf();
        let mutations = self.seed_mutations(&repo_path);
        let total = mutations.len();
        let mut caught = 0;

        for mutation in &mutations {
            mutation.apply();
            let result = verifier.verify_against(claim, &repo_path)?;
            if result.status == VerificationStatus::Fail {
                caught += 1;
            }
            exec::git_restore(&repo_path)?;
        }

        Ok(TamperResult {
            total,
            caught,
            missed: total - caught,
            pass_rate: caught as f64 / total as f64,
        })
    }
}
