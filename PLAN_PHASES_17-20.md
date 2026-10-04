# HireBridge — Phases 17–20 + Operational Implementation Plan

> **For agentic workers:** Execute task-by-task in native mode. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Turn HireBridge from a solid core verifier into a production-grade SaaS: real-time GitHub sync via webhooks, async DB pool for throughput, full RED metrics with verification-duration histograms, a polished dashboard, and operational pipelines (GHCR push, staging/prod deploy, Dependabot).

**Architecture:**
- Phase 17 adds a webhook endpoint (`/api/github/webhook`) with HMAC signature verification; on `push`/`pull_request` events it re-runs verification for affected candidates asynchronously via GraphQL-backed commit lookup.
- Phase 18 replaces the `rusqlite` per-request connection with a `deadpool-rusqlite` pool; `db.rs` becomes async, all callers migrate to `.await`.
- Phase 19 instruments every HTTP handler with RED metrics (rate, errors, duration) plus a `verification_duration_seconds` histogram labelled by `outcome=pass|fail` and `layer=gate|harness|mission`.
- Phase 20 rebuilds the dashboard using the project's own design tokens, WCAG 2.1 AA compliance, mobile-first responsive layout, meaningful empty/loading/error states, and realistic content — no AI aesthetic.
- Operational: CI publishes to GHCR (already in Phase 15); add `staging` and `prod` deploy jobs with manual approval gates; add Dependabot for Rust + GitHub Actions.

**Tech Stack:** Rust + `deadpool-rusqlite`, `octocrab` for GitHub GraphQL/REST, `metrics` crate (already), `warp` filters. No new heavy deps.

**Skills applied:** security-and-hardening (webhook HMAC), ci-cd-and-automation (staging/prod, Dependabot), observability-and-instrumentation (RED + histograms), frontend-ui-engineering (dashboard polish).

## Global Constraints
- `cargo build --release` → 0 warnings; `cargo clippy -D warnings` clean; `cargo fmt --check` clean; `cargo audit` clean (≤2 allowed transitive).
- Host port 8080 occupied; container listens on 0.0.0.0:8080, compose maps 8123:8080.
- All new async DB code uses the pool; sync `rusqlite` paths removed.
- Dashboard HTML/CSS uses existing tokens (`#0d1117`, `#161b22`, `#58a6ff`, `#30363d`, `#c9d1d9`, `#8b949e`, `#3fb950`, `#f85149`, `#d29922`) — no new palette.
- Webhook secret comes from `GITHUB_WEBHOOK_SECRET` env var; HMAC-SHA256 verification mandatory.

## Review Focus (uncovered failure modes → pinned tests)
1. Webhook with invalid signature → 401, no verification triggered.
2. Webhook with valid signature but unknown candidate → idempotent no-op, 200.
3. DB pool exhausted under load → requests queue (not panic); timeout surfaces as 503.
4. Verification duration histogram emits `outcome=pass` and `outcome=fail` with correct values.
5. Dashboard keyboard-navigable, screen-reader labels present, responsive at 320/768/1024/1440.
6. Staging deploy requires manual approval; prod requires second approval; rollback job works.
7. Dependabot opens PRs for Rust + Actions; PRs pass CI before auto-merge eligibility.

---

## Phase 17 — Real GitHub Sync (Webhooks + GraphQL)

### Task 17.1: Webhook endpoint + HMAC verification

**Files:**
- Create: `src/github_webhook.rs`
- Modify: `src/lib.rs`, `src/serve.rs`, `src/config.rs` (add `github_webhook_secret`)

**Interfaces:**
- Produces: `POST /api/github/webhook` → verifies `X-Hub-Signature-256` against `GITHUB_WEBHOOK_SECRET`; on `push`/`pull_request` extracts repo, commit SHAs, actor; for each candidate with a matching `repo_url`, re-runs verification async; returns 200 within 100ms (work done in background).
- Consumes: `Config::github_webhook_secret`, `GitHubClient` (for GraphQL commit lookup).

- [ ] **Step 1:** Failing test (`warp::test`): invalid signature → 401; missing header → 401; valid signature + `push` event → 200, spawns background verification.
- [ ] **Step 2:** Implement HMAC-SHA256 check using `sha2` (already in deps); extract repo full_name from payload; find candidates via new `db.get_candidates_by_repo(&repo_full_name)`; spawn tokio task per candidate calling `GitHubClient::sync_and_verify`.
- [ ] **Step 3:** Add route in `serve.rs` before auth filter (webhook must be public but HMAC-gated).
- [ ] **Step 4:** Tests pass; clippy clean. Commit.

### Task 17.2: GraphQL-backed commit + PR lookup in `GitHubClient`

**Files:**
- Modify: `src/github.rs` (add `octocrab` for GraphQL), `Cargo.toml`

**Interfaces:**
- Produces: `async fn fetch_commits_graphql(&self, repo: &str, since: DateTime<Utc>) -> Result<Vec<GitHubCommit>>` — uses GraphQL with cursor pagination; filters by author email/login locally.
- Produces: `async fn fetch_prs_graphql(&self, repo: &str, login: &str) -> Result<Vec<GitHubPR>>` — GraphQL search `is:pr author:${login} repo:${repo}`.

- [ ] **Step 1:** Failing test (mocked): GraphQL query shape correct; pagination loops until `hasNextPage=false`; dedupes by SHA.
- [ ] **Step 2:** Add `octocrab = { version = "0.25", features = ["graphql"] }` to Cargo.toml; implement both methods; keep REST fallback for environments without GraphQL token.
- [ ] **Step 3:** `sync_and_verify` uses GraphQL when token has `repo` scope, else REST.
- [ ] **Step 4:** Tests pass. Commit.

### Task 17.3: Background verification + idempotency

**Files:**
- Modify: `src/github_webhook.rs`, `src/db.rs` (add `upsert_verification_attempt` with unique constraint on `claim_id, commit_sha`)

**Interfaces:**
- Produces: `db.upsert_verification_attempt(claim_id, commit_sha, status, evidence_json)` — returns `false` if duplicate (already processed).

- [ ] **Step 1:** Failing test: two webhook deliveries with same `push` payload → only one verification recorded.
- [ ] **Step 2:** Add `verification_attempts` table; unique index `(claim_id, commit_sha)`; `ON CONFLICT DO NOTHING` returns rows-affected=0 on dup.
- [ ] **Step 3:** Webhook handler checks return value; skips re-verification on dup.
- [ ] **Step 4:** Tests pass. Commit "Phase 17".

---

## Phase 18 — Async DB Pool (`deadpool-rusqlite`)

### Task 18.1: Add pool + migrate `Database` to async

**Files:**
- Modify: `Cargo.toml`, `src/db.rs`, `src/lib.rs`
- Remove: sync `rusqlite` usage from all callers

**Interfaces:**
- Produces: `pub struct Database { pool: deadpool_rusqlite::Pool }`
- Produces: `pub async fn new_pool(db_path: &str, max_size: u32) -> Result<Database>`
- All public methods become `async fn` returning `Result<T, rusqlite::Error>` (wrapped in `anyhow::Result` where needed).
- Provides `pub async fn run<F, T>(&self, f: F) -> Result<T>` where `F: FnOnce(&Connection) -> Result<T> + Send` for complex transactions.

- [ ] **Step 1:** Failing test: `Database::new_pool` with `max_size=5`; 20 concurrent `get_all_candidates` complete without "database is locked".
- [ ] **Step 2:** Add `deadpool-rusqlite = "0.16"`, `tokio-rusqlite = "0.27"` to Cargo.toml; implement pool creation with `Config::from_env().db_pool_size` (default 5).
- [ ] **Step 3:** Convert every method: `insert_claim`, `get_verified_claims`, `get_candidate_stats`, `get_all_candidates`, `record_verification`, `upsert_verification_attempt` → `async`, use `pool.get().await?.interact(...).await??`.
- [ ] **Step 4:** Update all call sites in `main.rs`, `serve.rs`, `verify.rs`, `harness.rs`, `tamper.rs`, `analytics.rs`, `github_webhook.rs` to `.await`.
- [ ] **Step 5:** Tests pass (20/20). Commit.

### Task 18.2: Connection pool config + health check

**Files:**
- Modify: `src/config.rs` (add `db_pool_size`, `db_timeout_secs`), `src/db.rs`

**Interfaces:**
- Produces: `Database::health_check(&self) -> Result<()>` — acquires a connection, runs `SELECT 1`, returns within timeout.

- [ ] **Step 1:** Failing test: `health_check` succeeds when pool healthy; fails fast when pool exhausted.
- [ ] **Step 2:** Implement; add to `/health` response when detailed mode (`?full=1`).
- [ ] **Step 3:** Commit "Phase 18".

---

## Phase 19 — Prometheus RED + Verification Duration Histogram

### Task 19.1: HTTP RED metrics filter

**Files:**
- Modify: `src/serve.rs`, `src/exec.rs` (for verification timing)

**Interfaces:**
- Produces: Warp filter `with_metrics` wrapping every route; records:
  - `http_requests_total{method,route,status_class}` counter
  - `http_request_duration_seconds{method,route,status_class}` histogram (buckets: 0.05, 0.1, 0.25, 0.5, 1, 2.5, 5)

- [ ] **Step 1:** Failing test: 10 requests to `/api/stats` → `http_requests_total{method="GET",route="/api/stats",status_class="2xx"}` = 10; p95 < 0.1s.
- [ ] **Step 2:** Implement as a reusable filter applied to the entire route tree (after auth, before handlers).
- [ ] **Step 3:** Route labelling: use the warp path pattern (e.g., `/api/stats`, `/api/candidate/:id` → `/api/candidate/:id`).
- [ ] **Step 4:** Tests pass. Commit.

### Task 19.2: Verification duration histogram + exec timing

**Files:**
- Modify: `src/exec.rs`, `src/verify.rs`, `src/harness.rs`, `src/mission.rs`, `src/tamper.rs`

**Interfaces:**
- Produces: `verification_duration_seconds{layer,outcome}` histogram with buckets [0.1, 0.5, 1, 2.5, 5, 10, 30, 60].
  - `layer = "gate" | "harness" | "mission" | "tamper"`
  - `outcome = "pass" | "fail" | "timeout" | "error"`
- `run_timed` returns `(output, exit_code, duration)` tuple; callers record duration + outcome.

- [ ] **Step 1:** Failing test: `Verifier::verify` on a passing claim → `verification_duration_seconds{layer="gate",outcome="pass"}` increments with plausible value (< 5s).
- [ ] **Step 2:** Change `run_timed` signature to return `Duration`; each verification entry point records metric with correct labels.
- [ ] **Step 3:** Ensure `/metrics` exposes the new series; verify bucket boundaries.
- [ ] **Step 4:** Tests pass. Commit "Phase 19".

---

## Phase 20 — Dashboard UI Polish (Frontend-Engineering Skill)

### Task 20.1: Design token extraction + component structure

**Files:**
- Create: `web/src/tokens.css`, `web/src/components/*.html` (or migrate to a tiny component approach)
- Modify: `web/index.html`, `web/src/`

**Interfaces:**
- Extract all colours, spacing, radii, type scale from current inline CSS into `tokens.css` as CSS custom properties.
- Split `index.html` into semantic components: `StatCard`, `CandidateTable`, `ActionPanel`, `OutputPane`, `Header`.

- [x] **Step 1:** Inventory current styles → `web/src/tokens.css`. Every colour, space step, radius, and type size the dashboard renders is now a custom property. Two tokens were added and both are commented with the criterion that forced them: `--color-on-accent` (white — the inherited `--color-text` on the green button fill measures 3.00:1 and fails 1.4.3) and the deliberate choice *not* to lighten the button fill on hover (white on `#2ea043` is 3.37:1, also a failure, so hover keeps the fill and changes the border instead).
- [x] **Step 2:** Rewrote `index.html` as a semantic shell: `<header>`/`<main>`/`<section>`/`<footer>`, `scope="col"` on every header, a `<caption>`, a skip link, and no inline `style` attributes anywhere.
- [x] **Step 3:** `web/src/components/` holds `stat-card.js`, `candidate-table.js`, `action-panel.js`, `output-pane.js` as ES modules, with `lib/dom.js` (an escaping `html` tagged template) and `lib/api.js` (a fetch wrapper that turns a non-2xx into a typed `ApiError`). Still zero-build.
- [x] **Step 4:** Rendered and inspected at 320/768/1024/1440. The stat grid collapses to one column at 320, the table scrolls inside its card, and no width produces horizontal page scroll.

### Task 20.2: Accessibility (WCAG 2.1 AA) + states

**Files:**
- Modify: component files, `web/index.html`

- [x] **Step 1:** `:focus-visible` ring, `2px solid #58a6ff` at `2px` offset. Drawn outside the control so it sits on the page rather than the control fill — the accent only reaches 2.36:1 on the green button, and 1.4.11 needs 3:1.
- [x] **Step 2:** `<th scope="col">`, a `<caption>`, a named live region (`role="status" aria-live="polite"`) that exists in the markup before its content changes, a visible `<label>` on the candidate field, and pass/fail counts that carry a screen-reader word beside the colour so hue is never the only cue (1.4.1).
- [x] **Step 3:** Empty state for stats and for the table, each naming itself, with the CLI command that fills it.
- [x] **Step 4:** Skeleton rows and skeleton cards while a fetch is in flight, `aria-hidden` so the live region is not double-spoken; error state that shows the server's message and offers a retry. Loading, empty, and error are now three distinguishable outcomes — previously a dead server and an empty database looked identical, and a failed lookup left the word "Loading..." on screen forever.
- [x] **Step 5:** `scripts/dashboard-gate.mjs` runs in real Chromium: 47 checks covering behaviour *and* `axe-core` WCAG 2.1 A/AA, across the four viewports and all four data states. Wired into CI as the `dashboard` job. **Zero violations.** It is a behavioural gate, not only an a11y scan, because axe reported zero violations on a build where four consecutive `if (!pane) return;` guards made the output pane a silent no-op and it never once appeared. The gate has a negative control: reintroducing that exact bug turns it red.
- [x] **Step 6:** Committed.

**Also changed, because the old dashboard contradicted the API:** "Sync GitHub" was a live button whose only possible result was a refusal — `POST /api/github/sync` answers 501 and makes no GitHub call. It is now rendered *disabled*, with a visible explanation and the CLI alternative. Hiding it would have been a smaller diff; showing it disabled says what is true. That is the defect-3 fix applied one layer up.

---

## Operational — GHCR Push, Staging/Prod Deploy, Dependabot

### Task Ops.1: GHCR push verification + staging/prod deploy

**This task was cut in half. The spec below describes infrastructure HireBridge
does not have, and the decision on 2026-10-04 was to build only the part that
can be verified.**

There is no Kubernetes, no cloud provider, no manifests, no deploy credentials.
The project ships a Dockerfile and a `docker-compose.yml` that maps 8123 to 8080
on one machine. So "deploys to staging namespace", "blue-green or rolling deploy",
"15-min monitor window", and "auto-rollback on error rate > 1%" have no target
to act on. Implemented as written, those jobs would have reported "deployed to
staging" while deploying nothing — the fifth instance in this project of a control
that claims more than it does, after the lying `/api/github/sync` endpoint, the
no-op gate, the tamper suite, the task harness, and a `build` job that had never
executed a single command.

What survives is the part with a real claim to check: **the image that actually
ships**. The `staging` job pulls the exact tag the `docker` job pushed to GHCR
and runs it. Pulling rather than rebuilding is the point — a rebuild tests the
Dockerfile, pulling tests the artifact someone would deploy.

- [x] **Step 1 (re-scoped):** `staging` job in `ci.yml` — `needs: docker`, tag-gated, pulls the published image, waits on the container's own `HEALTHCHECK` rather than a guessed sleep, then asserts `/health` returns `"status":"ok"`, `/api/stats` returns `"total_candidates"`, `/` contains `HireBridge`, and `/src/tokens.css` contains `--color-accent`. That last one exists because every API check passes even if the image's `COPY --from=builder /app/web` is dropped, leaving a blank product behind working endpoints. The tag is derived as `${GITHUB_REF_NAME#v}` because `docker/metadata-action`'s `pattern={{version}}` strips the `v`, so `v1.2.3` publishes as `1.2.3`.
- [ ] **Step 1b (dropped, deliberately):** `prod` job with manual approval, 15-min monitor window, and auto-rollback. Nothing to monitor, nothing to roll back. Blocked on a deploy target, not on effort.
- [ ] **Step 1c (dropped, deliberately):** `rollback` job. Same reason.
- [ ] **Step 2 (deferred):** GitHub Environments `staging` and `production`. Skipped for now — an environment with no deploy job pointed at it gates nothing, and it is trivial to add when a target exists.
- [x] **Step 3:** Proven locally rather than asserted. The image was built and the same assertions run against it, because shipping a CI smoke test that had never been executed is precisely the habit this task exists to stop. Full-pipeline proof is a tag push, since `docker` and `staging` are tag-gated.
- [x] **Step 4:** Commit.

### A pre-existing break found on the way

`rustsec/audit-action` does not exist; it was renamed to `audit-check`. A workflow
naming a missing action fails during *action resolution*, before the runner
executes a single step. So `build`, `clippy`, `fmt` and `test` had **never once
run in CI** — all three recorded runs in the repo's history were red for the same
2-second reason, dating to `8bc2098` in Phase 8. The `release` job carried the
same shape of latent break (`run: cargo audit` on a runner where nothing installs
`cargo-audit`).

Both now use `rustsec/audit-check@v2`. Verified on a clean runner: `build` passes
in 7m6s with every step genuinely executing, against a `dashboard` gate that
passes in 2m12s.

### Task Ops.2: Dependabot for Rust + GitHub Actions

**Files:**
- Create: `.github/dependabot.yml`

**Interfaces:**
- Weekly checks for Cargo (`package-ecosystem: cargo`, `directory: /`) and GitHub Actions (`package-ecosystem: github-actions`).
- Group updates by directory; PR limit 5; auto-merge when CI passes.

- [x] **Step 1:** `.github/dependabot.yml` — `cargo` and `github-actions`, weekly on Mondays, `open-pull-requests-limit: 5`, updates grouped so a routine patch cannot open a four-file workflow diff nobody reads. Config validated by Dependabot itself (`.github/dependabot.yml pass`).
- [ ] **Step 2:** **Not added, because the requirement is already met.** The `build` job carries no `if` condition and already runs `cargo clippy -- -D warnings` and `cargo test` on every pull request, Dependabot's included. A second job running those same two commands would double the CI minutes and add a second thing to go red without testing one new thing. The `dashboard` job also has no condition, so a dependency bump that broke the dashboard is caught too. Coverage is complete as it stands.
- [x] **Step 3:** Commit.

---

## Execution Order
17 → 18 → 19 → 20 → Operational (all independent enough to parallelize 17/18/19, but 20 needs 19's metrics for dashboard "avg verification time" display; ops can run anytime after 15).