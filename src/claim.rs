use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Claim {
    pub id: String,
    pub candidate_id: String,
    pub claim_text: String,
    pub repo_url: Option<String>,
    pub code_snippet: Option<String>,
    pub verification_commands: Vec<VerificationCommand>,
    pub status: VerificationStatus,
    pub evidence: Vec<Evidence>,
    pub checksum: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct VerificationCommand {
    pub command: String,
    pub expected_output: Option<String>,
    pub timeout_seconds: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub enum VerificationStatus {
    #[default]
    Pending,
    Pass,
    Fail,
    Unverifiable,
}

impl std::fmt::Display for VerificationStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            VerificationStatus::Pending => "Pending",
            VerificationStatus::Pass => "Pass",
            VerificationStatus::Fail => "Fail",
            VerificationStatus::Unverifiable => "Unverifiable",
        })
    }
}

impl std::str::FromStr for VerificationStatus {
    type Err = String;

    /// Parses a persisted status. Refuses unknown strings rather than
    /// defaulting, because a silently-defaulted status is how a claim loaded
    /// from the database ended up reported as `Pass` when it was never
    /// verified.
    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        match s {
            "Pending" => Ok(VerificationStatus::Pending),
            "Pass" => Ok(VerificationStatus::Pass),
            "Fail" => Ok(VerificationStatus::Fail),
            "Unverifiable" => Ok(VerificationStatus::Unverifiable),
            other => Err(format!("unknown verification status {other:?}")),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Evidence {
    pub command: String,
    pub output: String,
    pub exit_code: i32,
    pub timestamp: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VerificationResult {
    pub claim_id: String,
    pub status: VerificationStatus,
    pub evidence: Vec<Evidence>,
    pub checksum: String,
    pub timestamp: DateTime<Utc>,
}

/// What the tamper suite actually did, as separate counts.
///
/// The old struct had one denominator. It counted a mutation whose target file
/// did not exist the same as one the tamperer outsmarted, so a suite that
/// changed nothing at all printed "0/6 mutations caught" — a number that reads
/// as six defeats. Keeping `applied` and `inapplicable` apart is what makes
/// the headline mean something, and `undetected` separates "the gate held" from
/// "the gate was never looking at that file".
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TamperResult {
    /// Mutations attempted.
    pub total: usize,
    /// Mutations that actually changed the working tree.
    pub applied: usize,
    /// Applied mutations the gate caught (verification flipped to Fail).
    pub caught: usize,
    /// Mutations whose target was not in the state the mutation needed, so
    /// nothing changed. These are not detections and not defeats.
    pub inapplicable: usize,
    /// Applied mutations the gate did not catch: the claim's verification
    /// commands do not read whatever the mutation touched.
    pub undetected: usize,
}

impl TamperResult {
    /// Share of applied mutations the gate caught. Only meaningful when
    /// `applied > 0`, which `run_tamper_suite` refuses to return otherwise.
    pub fn detection_rate(&self) -> f64 {
        if self.applied == 0 {
            return 0.0;
        }
        self.caught as f64 / self.applied as f64
    }
}

impl Claim {
    /// Ids must be unique, and a bare second-resolution timestamp is not: two
    /// candidates claiming within the same second produced the same id and the
    /// second INSERT died on the primary key, losing the claim behind a raw
    /// SQLite error. Milliseconds plus a process-local counter makes a collision
    /// require two claims in the same millisecond on the same host.
    fn new_id(now: DateTime<Utc>) -> String {
        use std::sync::atomic::{AtomicU64, Ordering};
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        format!("claim-{}-{:x}", now.timestamp_millis(), seq)
    }

    pub fn new(candidate_id: &str, claim_text: &str, repo_url: Option<&str>) -> Self {
        let now = Utc::now();
        let mut claim = Claim {
            id: Self::new_id(now),
            candidate_id: candidate_id.to_string(),
            claim_text: claim_text.to_string(),
            repo_url: repo_url.map(|s| s.to_string()),
            code_snippet: None,
            verification_commands: Vec::new(),
            status: VerificationStatus::Pending,
            evidence: Vec::new(),
            checksum: String::new(),
            created_at: now,
        };
        claim.checksum = claim.compute_checksum();
        claim
    }

    pub fn compute_checksum(&self) -> String {
        let mut hasher = Sha256::new();
        hasher.update(&self.claim_text);
        hasher.update(self.repo_url.clone().unwrap_or_default());
        hasher.update(&self.candidate_id);
        // The commands decide what "verified" means, so they have to be inside
        // the checksum: otherwise editing the checks of a stored claim leaves
        // its checksum intact and nothing notices the claim now passes.
        for cmd in &self.verification_commands {
            hasher.update(&cmd.command);
            hasher.update(cmd.expected_output.clone().unwrap_or_default());
            hasher.update(cmd.timeout_seconds.to_string());
        }
        hex::encode(hasher.finalize())
    }

    pub fn add_command(&mut self, command: &str, expected_output: Option<&str>, timeout: u64) {
        self.verification_commands.push(VerificationCommand {
            command: command.to_string(),
            expected_output: expected_output.map(|s| s.to_string()),
            timeout_seconds: timeout,
        });
        // Recomputed here so the checksum can never lag the commands it covers.
        self.checksum = self.compute_checksum();
    }
}
