# HireBridge Architecture

## System Overview

HireBridge is a Rust CLI + web server that verifies hiring claims through evidence-based analysis.

```
┌─────────────┐     ┌──────────────┐     ┌─────────────────┐
│   CLI       │────▶│  Gate Layer  │────▶│  Evidence Store │
│  (commands) │     │  (verify.rs) │     │  (claims/ db)   │
└─────────────┘     └──────────────┘     └─────────────────┘
                           │
┌─────────────┐     ┌──────────────┐     ┌─────────────────┐
│  Dashboard  │────▶│   Harness    │────▶│  Sandbox Tasks  │
│  (warp)     │     │ (harness.rs) │     │  (isolated)     │
└─────────────┘     └──────────────┘     └─────────────────┘
                           │
                    ┌──────────────┐     ┌─────────────────┐
                    │   Team       │────▶│  Compatibility  │
                    │ Formation    │     │  Scoring        │
                    └──────────────┘     └─────────────────┘
                           │
                    ┌──────────────┐     ┌─────────────────┐
                    │   Mission    │────▶│  Evaluator      │
                    │ Evaluation   │     │  (mission.rs)   │
                    └──────────────┘     └─────────────────┘
                           │
                    ┌──────────────┐     ┌─────────────────┐
                    │  Prof Dev    │────▶│  Gaps / Mentor  │
                    │ (profdev.rs) │     │  Matching       │
                    └──────────────┘     └─────────────────┘
                           │
                    ┌──────────────┐     ┌─────────────────┐
                    │  GitHub      │────▶│  API Client     │
                    │ Integration  │     │  (github.rs)    │
                    └──────────────┘     └─────────────────┘
                           │
                    ┌──────────────┐     ┌─────────────────┐
                    │  Analytics   │────▶│  Reports /      │
                    │ (analytics)  │     │  Scorecards     │
                    └──────────────┘     └─────────────────┘
```

## Data Flow

1. Candidate submits a claim via CLI or API
2. Claim is stored in SQLite with `Pending` status
3. Verification runs evidence collection (GitHub, code analysis)
4. Tamper detection checks for inconsistencies
5. Results stored with `Verified` / `Failed` status
6. Analytics engine aggregates pass rates and scorecards
7. Dashboard serves results via web UI and JSON API

## Key Modules

| Module | File | Responsibility |
|---|---|---|
| `claim` | `src/claim.rs` | Claim data model, checksum |
| `verify` | `src/verify.rs` | Claim verification logic |
| `tamper` | `src/tamper.rs` | Tamper/mutation detection |
| `db` | `src/db.rs` | SQLite persistence |
| `harness` | `src/harness.rs` | Sandbox task execution |
| `team` | `src/team.rs` | Team formation & compatibility |
| `mission` | `src/mission.rs` | Mission evaluation |
| `profdev` | `src/profdev.rs` | Competency gaps, learning, mentors |
| `github` | `src/github.rs` | GitHub API client |
| `analytics` | `src/analytics.rs` | Aggregation & scorecards |
| `serve` | `src/serve.rs` | HTTP server (warp) |
| `config` | `src/config.rs` | Environment configuration |

## Database Schema

SQLite database (`hirebridge.db`) with tables:
- `claims` — claim text, candidate, status, checksum
- `verification_results` — evidence, pass/fail, details
- `missions` — mission definitions and results
- `teams` — team compositions and scores
