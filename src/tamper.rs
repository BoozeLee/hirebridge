use crate::claim::{Claim, TamperResult, VerificationStatus};
use crate::exec;
use crate::metrics;
use crate::verify::Verifier;
use anyhow::{bail, Context, Result};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Instant;

/// Every mutation costs one full verification pass, so the target list is
/// capped. An uncapped list over a large repo turns a check into a long
/// clone-and-rerun, and the extra passes would not change the verdict.
const MAX_MUTATION_TARGETS: usize = 3;

// A corrupted file is truncated to zero bytes rather than overwritten with a
// marker string.
//
// A fixed marker looked neutral and was not: the first end-to-end run of this
// suite claimed `--expect hirebridge`, and the marker read "[hirebridge] this
// file was replaced by the tamper suite", so corrupting a file left the
// expected substring sitting in it and the gate passed. That reports a defeat
// for a tamper that did not work, which is the same class of lie this suite
// exists to remove. Truncation cannot contain any token, so a corruption is
// either caught or honestly counted as undetected.

/// A change to the working tree that a tamperer could plausibly make.
///
/// Every variant names a concrete path, and `apply` reports whether it changed
/// anything. The previous six mutations each hardcoded a path from a single
/// Rust layout and swallowed every failure with `.ok()`, so on any other repo
/// all six were silent no-ops that the suite then counted as defeats.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mutation {
    DeleteFile { path: PathBuf },
    CorruptFile { path: PathBuf },
}

impl Mutation {
    /// The file this mutation targets, for reporting.
    pub fn target(&self) -> &Path {
        match self {
            Mutation::DeleteFile { path } | Mutation::CorruptFile { path } => path,
        }
    }

    /// Applies the mutation, returning whether it changed the working tree.
    ///
    /// A `false` is information, not a failure: it means the target was not in
    /// the state this mutation needed. Callers count that separately instead of
    /// letting it masquerade as a missed detection. A genuine I/O error is
    /// still an error, because silently continuing past one would hide a
    /// broken working tree.
    pub fn apply(&self) -> Result<bool> {
        match self {
            Mutation::DeleteFile { path } => match fs::remove_file(path) {
                Ok(()) => Ok(true),
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
                Err(e) => Err(e).with_context(|| format!("failed to delete {}", path.display())),
            },
            Mutation::CorruptFile { path } => {
                let original =
                    fs::read(path).with_context(|| format!("failed to read {}", path.display()))?;
                if original.is_empty() {
                    return Ok(false);
                }
                fs::write(path, b"")
                    .with_context(|| format!("failed to truncate {}", path.display()))?;
                Ok(true)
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

    /// Mutations aimed at files `repo_path` actually tracks.
    ///
    /// The targets come from `git ls-files`, so a mutation is never built
    /// against a path the repo does not have. That is what makes `inapplicable`
    /// an anomaly rather than the normal case.
    pub fn seed_mutations(&self, repo_path: &Path) -> Result<Vec<Mutation>> {
        let tracked = exec::git_tracked_files(repo_path)?;
        Ok(tracked
            .iter()
            .take(MAX_MUTATION_TARGETS)
            .flat_map(|relative| {
                let path = repo_path.join(relative);
                [
                    Mutation::DeleteFile { path: path.clone() },
                    Mutation::CorruptFile { path },
                ]
            })
            .collect())
    }

    /// Runs the mutation suite against `claim`'s repo and reports it as the
    /// `tamper` metric layer. Each `verify_against` call below is
    /// intentionally uninstrumented, so this one measurement covers the suite
    /// rather than multiplying the gate's count.
    pub fn run_tamper_suite(&self, claim: &Claim) -> Result<TamperResult> {
        let started = Instant::now();
        let result = self.run_suite(claim);
        let outcome = match &result {
            Ok(suite) if suite.applied == 0 => metrics::Outcome::Error,
            Ok(suite) if suite.caught == suite.applied => metrics::Outcome::Pass,
            Ok(_) => metrics::Outcome::Fail,
            Err(_) => metrics::Outcome::Error,
        };
        metrics::record_verification(metrics::Layer::Tamper, outcome, started.elapsed());
        result
    }

    /// Clones the claim's repo once, mutates one file at a time, re-verifies the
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

        // A mutation result only means something measured against a repo that
        // passed to begin with. Without this baseline a "caught" could just be
        // a repo failing for unrelated reasons, and an "undetected" could be a
        // repo that was already broken before anyone touched it.
        let baseline = verifier.verify_against(claim, &repo_path)?;
        if baseline.status != VerificationStatus::Pass {
            bail!(
                "tamper suite needs a repo that passes verification before any mutation; claim {} \
                 reports {} on the pristine clone, so no mutation result would be interpretable",
                claim.id,
                baseline.status
            );
        }

        let mutations = self.seed_mutations(&repo_path)?;
        let total = mutations.len();
        let mut caught = 0usize;
        let mut applied = 0usize;
        let mut inapplicable = 0usize;

        for mutation in &mutations {
            if mutation.apply()? {
                applied += 1;
                let result = verifier.verify_against(claim, &repo_path)?;
                if result.status == VerificationStatus::Fail {
                    caught += 1;
                }
            } else {
                inapplicable += 1;
            }
            exec::git_restore(&repo_path)?;
        }

        if applied == 0 {
            bail!(
                "tamper suite applied none of its {total} mutations: every tracked file was \
                 already in the state each mutation needed, so this run tested nothing"
            );
        }

        Ok(TamperResult {
            total,
            applied,
            caught,
            inapplicable,
            undetected: applied - caught,
        })
    }
}
