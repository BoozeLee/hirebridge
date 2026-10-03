use crate::claim::{Claim, Evidence, VerificationCommand, VerificationStatus};
use chrono::{DateTime, Utc};
use rusqlite::{params, Connection, Error as SqlError, Result, Row};
use serde_json;
use std::str::FromStr;

pub struct Database {
    conn: Connection,
}

/// Explicit column list. Positional `SELECT *` indexes broke silently when
/// `verification_commands` was appended to the table by the migration below.
const CLAIM_COLUMNS: &str = "id, candidate_id, claim_text, repo_url, status, \
                            evidence, checksum, created_at, verification_commands";

/// Builds a `Claim` from a row, parsing the persisted status and commands.
///
/// An unparseable status is an error rather than a default, because a defaulted
/// status is indistinguishable from a verified one.
fn claim_from_row(row: &Row<'_>) -> Result<Claim> {
    let status_text: String = row.get("status")?;
    let status =
        VerificationStatus::from_str(&status_text).map_err(SqlError::InvalidParameterName)?;

    let evidence_text: Option<String> = row.get("evidence")?;
    let evidence: Vec<Evidence> = evidence_text
        .as_deref()
        .and_then(|json| serde_json::from_str(json).ok())
        .unwrap_or_default();

    let commands_text: Option<String> = row.get("verification_commands")?;
    let verification_commands: Vec<VerificationCommand> = commands_text
        .as_deref()
        .and_then(|json| serde_json::from_str(json).ok())
        .unwrap_or_default();

    let created_at_text: String = row.get("created_at")?;
    let created_at = DateTime::parse_from_rfc3339(&created_at_text)
        .map(|dt| dt.with_timezone(&Utc))
        .unwrap_or(Utc::now());

    Ok(Claim {
        id: row.get("id")?,
        candidate_id: row.get("candidate_id")?,
        claim_text: row.get("claim_text")?,
        repo_url: row.get("repo_url")?,
        code_snippet: None,
        verification_commands,
        status,
        evidence,
        checksum: row.get("checksum")?,
        created_at,
    })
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

        // Migrations for databases created before verification commands were
        // persisted. Without this the column silently defaulted to NULL and
        // every reloaded claim verified zero commands and reported Pass.
        Self::add_column_if_absent(&conn, "claims", "verification_commands", "TEXT")?;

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

    fn add_column_if_absent(
        conn: &Connection,
        table: &str,
        column: &str,
        decl: &str,
    ) -> Result<()> {
        let exists: i64 = conn.query_row(
            "SELECT COUNT(*) FROM pragma_table_info(?1) WHERE name = ?2",
            params![table, column],
            |row| row.get(0),
        )?;
        if exists == 0 {
            // Table and column names are compile-time constants, never caller
            // input, so the format! interpolation is not an injection surface.
            conn.execute_batch(&format!("ALTER TABLE {table} ADD COLUMN {column} {decl}"))?;
        }
        Ok(())
    }

    pub fn insert_claim(&self, claim: &Claim) -> Result<()> {
        let evidence_json = serde_json::to_string(&claim.evidence).unwrap_or_default();
        let commands_json = serde_json::to_string(&claim.verification_commands).unwrap_or_default();
        self.conn.execute(
            "INSERT INTO claims (id, candidate_id, claim_text, repo_url, status, evidence, checksum, created_at, verification_commands)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                claim.id,
                claim.candidate_id,
                claim.claim_text,
                claim.repo_url,
                claim.status.to_string(),
                evidence_json,
                claim.checksum,
                claim.created_at.to_rfc3339(),
                commands_json,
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

    /// Loads a single claim by its own id, whatever its status.
    ///
    /// Distinct from `get_verified_claims`, which is scoped to a candidate and
    /// filtered on `Pass`. The verification and tamper paths need the
    /// claim *before* it has been verified, so they must not go through a
    /// `status = 'Pass'` filter.
    pub fn get_claim(&self, claim_id: &str) -> Result<Option<Claim>> {
        let mut stmt = self
            .conn
            .prepare(&format!("SELECT {CLAIM_COLUMNS} FROM claims WHERE id = ?1"))?;
        let mut rows = stmt.query_map([claim_id], claim_from_row)?;
        match rows.next() {
            Some(row) => Ok(Some(row?)),
            None => Ok(None),
        }
    }

    /// Claims belonging to a candidate whose verification passed.
    pub fn get_verified_claims(&self, candidate_id: &str) -> Result<Vec<Claim>> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {CLAIM_COLUMNS} FROM claims WHERE candidate_id = ?1 AND status = 'Pass'"
        ))?;
        let claims = stmt
            .query_map([candidate_id], claim_from_row)?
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
