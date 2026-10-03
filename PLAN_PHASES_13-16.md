# HireBridge — Phases 13–16 Implementation Plan

> **For agentic workers:** Execute task-by-task in native mode (executing-plans). Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Turn HireBridge from a verified-but-stubbed scaffold into a trustworthy verifier: real evidence execution with timeouts and persistence, an authenticated dashboard, published container images, and a zero-warning build.

**Architecture:** Phase 13 fixes the verification core (Verifier/Harness/TamperDetector share one command runner with timeout + one clone helper that fails loudly; results persist to SQLite). Phase 14 adds an optional bearer API-key gate around all HTTP routes except `/health`. Phase 15 extends the existing release workflow to push to GHCR. Phase 16 removes the duplicate module tree in `main.rs` and the remaining dead code.

**Tech Stack:** Rust (std `Command` + polling for timeouts — no new deps), warp 0.4 filters, rusqlite bundled, GitHub Actions, podman for local verification.

**Skills applied:** lean-build (13), security-and-hardening (14), ci-cd-and-automation (15), code-simplification (16).

## Global Constraints

- No new crate dependencies in any phase (sha2 already present covers constant-time-ish key compare via digest comparison).
- Host port 8080 is occupied (Open WebUI); compose maps `8123:8080`. Container listens on `0.0.0.0:8080`.
- `cargo test`, `cargo clippy -- -D warnings`, `cargo fmt -- --check`, `cargo audit` must pass at the end of every phase.
- Each phase ends with a commit.

## Review Focus (uncovered failure modes → pinned tests)

1. Hanging verification command (e.g. `sleep 999`) must not hang the verifier → timeout test, exit code 124.
2. Uncloneable repo URL must FAIL verification, not run commands against an empty temp dir → clone-failure test.
3. Tamper mutations must be applied to the directory the verifier actually inspects → tamper suite re-verify test.
4. Missing/wrong API key on a locked-down server must return 401 on `/api/*` and `/metrics`, 200 on `/health` → auth filter tests.
5. A claim verified twice must keep its latest status/evidence in SQLite (no orphan Pending rows) → persistence round-trip test.

---

## Phase 13 — Real evidence engine

### Task 13.1: Shared command runner with timeout

**Files:**
- Create: `src/exec.rs`
- Modify: `src/lib.rs`, `src/verify.rs`, `src/harness.rs`

**Interfaces:**
- Produces: `pub fn run_timed(command: &str, cwd: &Path, timeout_secs: u64) -> std::io::Result<(String, i32)>` — `(combined_output, exit_code)`; on timeout returns exit code `124` with output noting the timeout. Kills the child on expiry.

- [ ] **Step 1:** Write failing tests in `tests/integration.rs`: `run_timed` returns exit 0 for `echo ok`; returns 124 within ~2s wall clock for `sleep 30` with timeout 1.
- [ ] **Step 2:** Implement with `Command::spawn` + `try_wait` poll loop (100 ms) + `kill`.
- [ ] **Step 3:** Replace the raw `Command::new("sh")...output()` calls in `verify.rs` and `harness.rs` with `run_timed`, wiring `Harness.timeout_seconds` (currently an unused field) and a fixed default (60 s) in `Verifier`.
- [ ] **Step 4:** Tests + clippy pass. Commit.

### Task 13.2: Clone helper that fails loudly

**Files:**
- Modify: `src/exec.rs`, `src/verify.rs`, `src/harness.rs`, `src/tamper.rs`

**Interfaces:**
- Produces: `pub fn clone_repo(url: &str, dest: &Path) -> anyhow::Result<()>` — errors when git exits nonzero; `--depth 1`.
- Produces: `Verifier::verify_against(&self, claim: &Claim, repo: &Path) -> Result<VerificationResult>` — runs commands in `repo` without cloning. `verify()` becomes clone + `verify_against`.

- [ ] **Step 1:** Failing test: claim with `repo_url = Some("/nonexistent/path")` and one verification command → `verify()` returns status `Fail` (not a pass against an empty dir), evidence records the clone error.
- [ ] **Step 2:** Implement; delete both private `clone_repo` copies; point `harness.rs` and `tamper.rs` at the shared helper.
- [ ] **Step 3:** Tests pass. Commit.

### Task 13.3: Fix tamper suite (mutations verified, real revert)

**Files:**
- Modify: `src/tamper.rs`

- [ ] **Step 1:** Failing test: build local git repo fixture (`git init`, commit a file containing `exit 1` + a `Cargo.toml`); `run_tamper_suite` on a claim whose verification command is `cat <file>` must report `caught >= 1` and leave the repo clean afterwards (`git status --porcelain` empty).
- [ ] **Step 2:** Rewrite the loop: clone once → per mutation: apply → `Verifier::verify_against` on the mutated path → revert via `git checkout -- .` + `git clean -fd` (replaces the no-op `revert`). Delete the dead `mutations` field.
- [ ] **Step 3:** Tests pass. Commit.

### Task 13.4: Persist verification results + wire Config paths

**Files:**
- Modify: `src/db.rs`, `src/main.rs`, `src/config.rs`

**Interfaces:**
- Produces (db.rs): `pub fn record_verification(&self, claim_id: &str, status: &str, evidence_json: &str) -> rusqlite::Result<usize>`
- Produces (config.rs): `pub fn verifier_paths(&self) -> (String, String)` or direct field reads; `main.rs` Verify/Tamper commands use `Config::from_env()` paths instead of `"./claims"`, `"./sandbox"`.

- [ ] **Step 1:** Failing test: insert claim → `record_verification(..., "Pass", "[]")` → read back shows status `Pass`.
- [ ] **Step 2:** Implement; `main.rs` Verify persists the result and prints a stored-confirmation line.
- [ ] **Step 3:** Full suite + clippy + fmt + audit. Commit "Phase 13".

---

## Phase 14 — Dashboard API-key auth

**Threat model (security-and-hardening):** trust boundary = HTTP on :8080. Spoofing → require shared key; key compare must not short-circuit (timing) → compare SHA-256 digests via sha2. `/health` stays open (Docker HEALTHCHECK, orchestrator probes). Key optional: unset = auth off (local dev), set = locked.

### Task 14.1: Extract route tree + auth filter

**Files:**
- Modify: `src/serve.rs`, `src/config.rs` (add `api_key: Option<String>` from `HIREBRIDGE_API_KEY`)

**Interfaces:**
- Produces: `pub fn routes(db_path: String, api_key: Option<String>) -> impl Filter<Extract = impl Reply> + Clone` — used by `start_server` and by tests via `warp::test::request()`.
- Auth rule: when key set, every route except exact path `/health` requires header `Authorization: Bearer <k>` or `X-API-Key: <k>`; else 401 `{"error":"unauthorized"}`.

- [ ] **Step 1:** Failing tests (`tokio::test` + `warp::test`): locked server → `/health` 200 without key; `/api/stats` 401 without key, 401 with wrong key, 200 with right key. Unlocked server → `/api/stats` 200 without key.
- [ ] **Step 2:** Implement digest-compare check as a warp filter `and_then` in front of the route tree.
- [ ] **Step 3:** Tests + clippy. Commit "Phase 14".

---

## Phase 15 — GHCR publishing

### Task 15.1: docker job in release workflow

**Files:**
- Modify: `.github/workflows/ci.yml`

- [ ] **Step 1:** Add `docker` job to the existing `release` path (tag push): `permissions: packages: write`; `docker/setup-buildx-action`; `docker/login-action` to `ghcr.io` with `${{ secrets.GITHUB_TOKEN }}`; `docker/build-push-action` tagging `ghcr.io/${{ github.repository }}:{tag}` and `:latest`, `push: true`, output `format=docker` (preserves HEALTHCHECK, which OCI format drops).
- [ ] **Step 2:** Local pre-verification with podman (CI can't run here): rebuild image, run, hit `/health` — already proven; re-confirm after any Dockerfile touch.
- [ ] **Step 3:** Commit "Phase 15".

---

## Phase 16 — Zero-warning build

### Task 16.1: Remove duplicate module tree

**Files:**
- Modify: `src/main.rs` — delete the 13 `mod x;` declarations (bin compiles its own unused copy of every module; source of most warnings); keep `use hirebridge::...` imports only.
- Modify: `Cargo.toml` — move `assert_cmd`, `predicates` (and `tempfile` if only used in tests after 13) from `[dependencies]` to `[dev-dependencies]`.

### Task 16.2: Sweep remaining dead code

- [ ] `cargo clippy` → fix every remaining warning by wiring (prefer) or deleting (if truly dead per code-simplification / Chesterton's Fence check).
- [ ] **Gate:** `cargo build --release 2>&1 | grep -c warning` == 0; `cargo test` all green; `cargo fmt --check`; `cargo audit` clean.
- [ ] Commit "Phase 16". Final end-to-end podman verification of `/health` + one locked-auth request.

## Execution Order

13 → 14 → 15 → 16 (13 wires config paths that would otherwise be deleted in 16; auth before publishing so the published image is not wide open).
