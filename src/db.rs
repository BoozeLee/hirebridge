use crate::claim::{Claim, Evidence, VerificationStatus};
use chrono::{DateTime, Utc};
use rusqlite::{params, Connection, Result};
use serde_json;

pub struct Database {
    conn: Connection,
}

impl Database {
    pub fn new(path: &str) -> Result<Self> {
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "busy_timeout", 5000)?;

        conn.execute(
            "CREATE TABLE IF NOT EXISTS claims (
                id TEXT PRIMARY KEY,
                candidate_id TEXT NOT NULL,
                claim_text TEXT NOT NULL,
                repo_url TEXT,
                status TEXT NOT NULL,
                evidence TEXT,
                checksum TEXT NOT NULL,
                created_at TEXT DEFAULT (datetime('now'))
            )",
            [],
        )?;

        conn.execute(
            "CREATE TABLE IF NOT EXISTS candidates (
                id TEXT PRIMARY KEY,
                name TEXT,
                email TEXT,
                claims_count INTEGER DEFAULT 0,
                pass_count INTEGER DEFAULT 0,
                fail_count INTEGER DEFAULT 0,
                created_at TEXT DEFAULT (datetime('now'))
            )",
            [],
        )?;

        Ok(Database { conn })
    }

    pub fn insert_claim(&self, claim: &Claim) -> Result<()> {
        let evidence_json = serde_json::to_string(&claim.evidence).unwrap_or_default();
        self.conn.execute(
            "INSERT INTO claims (id, candidate_id, claim_text, repo_url, status, evidence, checksum, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                claim.id,
                claim.candidate_id,
                claim.claim_text,
                claim.repo_url,
                claim.status.to_string(),
                evidence_json,
                claim.checksum,
                claim.created_at.to_rfc3339(),
            ],
        )?;
        self.conn.execute(
            "INSERT INTO candidates (id, claims_count) VALUES (?1, 1)
             ON CONFLICT(id) DO UPDATE SET claims_count = claims_count + 1",
            params![claim.candidate_id],
        )?;
        Ok(())
    }

    pub fn record_verification(
        &self,
        claim_id: &str,
        status: &str,
        evidence_json: &str,
    ) -> Result<usize> {
        let candidate_row = self.conn.query_row(
            "SELECT candidate_id FROM claims WHERE id = ?1",
            [claim_id],
            |row| row.get::<_, String>(0),
        );
        if let Ok(candidate_id) = candidate_row {
            let counter = if status == "Pass" {
                "pass_count"
            } else {
                "fail_count"
            };
            let sql = format!("UPDATE candidates SET {counter} = {counter} + 1 WHERE id = ?1");
            self.conn.execute(&sql, params![candidate_id])?;
        }
        self.conn.execute(
            "UPDATE claims SET status = ?2, evidence = ?3 WHERE id = ?1",
            params![claim_id, status, evidence_json],
        )
    }

    pub fn get_verified_claims(&self, candidate_id: &str) -> Result<Vec<Claim>> {
        let mut stmt = self
            .conn
            .prepare("SELECT * FROM claims WHERE candidate_id = ?1 AND status = 'Pass'")?;
        let claims = stmt
            .query_map([candidate_id], |row| {
                let evidence_str: String = row.get(5)?;
                let evidence: Vec<Evidence> =
                    serde_json::from_str(&evidence_str).unwrap_or_default();
                let created_at_str: String = row.get(7)?;
                let created_at = DateTime::parse_from_rfc3339(&created_at_str)
                    .map(|dt| dt.with_timezone(&Utc))
                    .unwrap_or(Utc::now());
                Ok(Claim {
                    id: row.get(0)?,
                    candidate_id: row.get(1)?,
                    claim_text: row.get(2)?,
                    repo_url: row.get(3)?,
                    code_snippet: None,
                    verification_commands: Vec::new(),
                    status: VerificationStatus::Pass,
                    evidence,
                    checksum: row.get(6)?,
                    created_at,
                })
            })?
            .collect::<Result<Vec<_>>>()?;

        Ok(claims)
    }

    pub fn get_candidate_stats(&self, candidate_id: &str) -> Result<(i64, i64, i64)> {
        let mut stmt = self
            .conn
            .prepare("SELECT claims_count, pass_count, fail_count FROM candidates WHERE id = ?1")?;
        let stats = stmt.query_row([candidate_id], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, i64>(2)?,
            ))
        });

        match stats {
            Ok(s) => Ok(s),
            Err(_) => Ok((0, 0, 0)),
        }
    }

    pub fn get_all_candidates(&self) -> Result<Vec<serde_json::Value>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, claims_count, pass_count, fail_count FROM candidates")?;
        let rows = stmt
            .query_map([], |row| {
                Ok(serde_json::json!({
                    "id": row.get::<_, String>(0)?,
                    "claims_count": row.get::<_, i64>(1)?,
                    "pass_count": row.get::<_, i64>(2)?,
                    "fail_count": row.get::<_, i64>(3)?,
                    "pass_rate": if row.get::<_, i64>(1)? > 0 {
                        row.get::<_, i64>(2)? as f64 / row.get::<_, i64>(1)? as f64 * 100.0
                    } else {
                        0.0
                    }
                }))
            })?
            .collect::<Result<Vec<_>>>()?;
        Ok(rows)
    }
}
