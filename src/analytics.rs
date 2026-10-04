use crate::db::Database;
use chrono::{DateTime, Utc};
use rusqlite::Result;
use std::collections::HashMap;

pub struct AnalyticsEngine {
    db: Database,
}

impl AnalyticsEngine {
    pub fn new(db: Database) -> Self {
        AnalyticsEngine { db }
    }

    /// Scores a candidate.
    ///
    /// This is fallible on purpose. It used to swallow every database error
    /// and answer zeros: `.unwrap_or((0, 0, 0))` for the counts and
    /// `.unwrap_or_default()` for the claims. Through the API that rendered as
    /// a scorecard for a candidate who had done nothing, which is
    /// indistinguishable from a real result — a broken database and an empty
    /// one produced the same page. A failed read is now an error the caller
    /// has to answer for.
    pub fn candidate_scorecard(&self, candidate_id: &str) -> Result<Scorecard> {
        let stats = self.db.get_candidate_stats(candidate_id)?;
        let claims = self.db.get_verified_claims(candidate_id)?;
        let total = stats.0.max(1);
        let pass_rate = stats.1 as f64 / total as f64 * 100.0;

        let mut skill_counts: HashMap<String, u64> = HashMap::new();
        for claim in &claims {
            let word = claim.claim_text.to_lowercase();
            for skill in [
                "rust",
                "typescript",
                "python",
                "go",
                "java",
                "react",
                "node",
            ] {
                if word.contains(skill) {
                    *skill_counts.entry(skill.to_string()).or_insert(0) += 1;
                }
            }
        }

        let top_skill = skill_counts
            .iter()
            .max_by_key(|(_, v)| **v)
            .map(|(k, _)| k.clone());

        Ok(Scorecard {
            candidate_id: candidate_id.to_string(),
            total_claims: stats.0,
            pass_count: stats.1,
            fail_count: stats.2,
            pass_rate,
            top_skill,
            generated_at: Utc::now(),
        })
    }

    /// Aggregates pass rate across every candidate.
    ///
    /// Fallible for the same reason as `candidate_scorecard`: it used to
    /// answer all zeros when the read failed, and "no candidates yet" is a
    /// perfectly ordinary page for this endpoint to show. A database error
    /// must not be able to pose as an empty one.
    pub fn aggregate_pass_rate(&self) -> Result<AggregateStats> {
        let candidates = self.db.get_all_candidates()?;
        let total_candidates = candidates.len() as i64;
        let field = |c: &serde_json::Value, key: &str| c[key].as_i64().unwrap_or(0);
        let total_claims: i64 = candidates.iter().map(|c| field(c, "claims_count")).sum();
        let total_passes: i64 = candidates.iter().map(|c| field(c, "pass_count")).sum();
        let total_fails: i64 = candidates.iter().map(|c| field(c, "fail_count")).sum();
        let overall_pass_rate = if total_claims > 0 {
            total_passes as f64 / total_claims as f64 * 100.0
        } else {
            0.0
        };
        let avg_claims_per_candidate = if total_candidates > 0 {
            total_claims as f64 / total_candidates as f64
        } else {
            0.0
        };
        Ok(AggregateStats {
            total_candidates,
            overall_pass_rate,
            avg_claims_per_candidate,
            total_claims,
            total_passes,
            total_fails,
        })
    }

    pub fn trend_analysis(&self, _days: i64) -> Vec<TrendPoint> {
        vec![]
    }

    pub fn top_skills(&self) -> Vec<SkillCount> {
        vec![]
    }
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct Scorecard {
    pub candidate_id: String,
    pub total_claims: i64,
    pub pass_count: i64,
    pub fail_count: i64,
    pub pass_rate: f64,
    pub top_skill: Option<String>,
    pub generated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct AggregateStats {
    pub total_candidates: i64,
    pub overall_pass_rate: f64,
    pub avg_claims_per_candidate: f64,
    pub total_claims: i64,
    pub total_passes: i64,
    pub total_fails: i64,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct TrendPoint {
    pub date: String,
    pub claims: u64,
    pub passes: u64,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct SkillCount {
    pub skill: String,
    pub count: u64,
}
