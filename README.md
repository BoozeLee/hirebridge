# HireBridge

A CLI and HTTP service for checking hiring claims against evidence that can be
re-run: you submit a claim plus the shell commands that prove it, HireBridge
clones the repository, runs those commands, stores the exit codes and output, and
records a `Pass`/`Fail`. A tamper suite then breaks the same files on purpose and
tells you which breaks the gate caught.

Most of the rest of this repository is scaffolding. [What is a
scaffold](#what-is-a-scaffold-not-a-tool) says exactly which parts do not yet
observe anything. Read it before trusting a number this tool prints.

## Quick start

```bash
cargo build --release

# The --verify commands are the whole point: without them there is nothing to run.
./target/release/hirebridge claim "I wrote the tamper suite" \
    --candidate carol \
    --repo https://github.com/you/hirebridge.git \
    --verify "grep -c 'pub fn run_tamper_suite' src/tamper.rs" --expect "1" \
    --verify "test -f src/metrics.rs"

./target/release/hirebridge verify claim-1791035336567-0
```

```
Claim submitted: claim-1791035336567-0
  2 verification command(s) will run; verify it with: hirebridge verify claim-1791035336567-0
```

Submitting a claim with no `--verify` is allowed, but there is nothing to
verify, so `verify` refuses it instead of returning `Pass`:

```
Error: claim claim-1791035365679-0 has no verification commands, so there is
nothing to verify; re-submit it with at least one --verify command
```

`--expect` is paired with `--verify` by position; the first `--expect` belongs to
the first `--verify`. Omit `--expect` entirely to check exit codes only. Supplying
`--expect ""` is refused — every string contains the empty string, so such a
command could never fail.

The claim is `Pending` until you verify it. `verify` looks the claim up by id at
any status, so it works on a fresh claim with no database editing.

```
Verification result: Pass
  grep -c 'pub fn run_tamper_suite' src/tamper.rs: 1 (exit 0)
  test -f src/metrics.rs:  (exit 0)
Result recorded for claim claim-1791035336567-0
```

### Tamper suite

```bash
./target/release/hirebridge tamper claim-1791035336567-0
```

This clones the repo, requires the pristine clone to verify `Pass`, then deletes
and empties tracked files one at a time, restoring between each, and checks that
verification fails every time.

```
Tamper suite: caught 2 of 2 applied mutations (100% detection)
  attempted:         2
  inapplicable:     0 (target already in the mutated state)
  went undetected: 0
```

`caught N of M applied` is not decoration. The denominator is the mutations that
actually changed the working tree, not the mutations attempted. If your
verification commands read one file and the repo tracks two, tampering with the
other one goes unnoticed and the run says so:

```
Tamper suite: caught 2 of 4 applied mutations (50% detection)
  attempted:         4
  inapplicable:     0 (target already in the mutated state)
  went undetected: 2
  the claim's verification commands do not read every tracked file, so tampering with the rest of the repo would go unnoticed
```

Run it against a repo whose pristine clone does **not** verify and it refuses
rather than reporting a meaningless rate.

## Commands

| Command | What it actually does |
|---|---|
| `claim <text> --candidate <id> [--repo <url>] [--verify <cmd>]… [--expect <text>]… [--timeout <s>]` | Stores the claim and its verification commands. No verification runs. |
| `verify <claim-id>` | Clones `--repo`, runs each `--verify` command, records status and evidence. |
| `tamper <claim-id>` | Runs the mutation suite described above. |
| `task -t <title> -d <desc> --candidate <id> --setup <cmd>… --verify <cmd>…` | Clones `--repo`, runs setup commands, then verify commands. The same machinery as `verify`, so the same rules apply: the expectation has to be one that can fail. |
| `claims --candidate <id>` | Lists that candidate's **verified** claims. |
| `report <candidate-id>` | Claim counts and pass/fail totals for one candidate. |
| `compare <a> <b>` | Claim counts for two candidates. |
| `git-hub-sync --candidate <id> --repo <owner/name> --email <email>` | Fetches commit and pull-request history from the GitHub API and checks it against the candidate's first **verified** claim. Reports an honest zero-activity result when the candidate has no matching history. |
| `serve [--addr <addr>]` | Starts the HTTP server. |
| `team`, `mission`, `assess`, `assess-candidate`, `learning-plan`, `mentor-match` | [Scaffolds](#what-is-a-scaffold-not-a-tool). |

Flags accepted and ignored: `verify --clean-clone`, `claims --status`,
`report --format`. They parse but do not change behaviour.

## HTTP API

`serve` binds `HIREBRIDGE_SERVER_ADDR`, default `0.0.0.0:8080`. Set
`HIREBRIDGE_API_KEY` to require it; when unset, **every endpoint is open**.

| Route | Method | Response |
|---|---|---|
| `/health` | any | `{"status":"ok"}`. Never authenticated. |
| `/metrics` | any | Prometheus text exposition. |
| `/api/stats` | any | Aggregate pass rate. |
| `/api/candidates` | any | Every candidate id in the database. |
| `/api/candidate/<id>` | any | Scorecard. Returns `200` with zeros for an unknown id, not `404`. |
| `/api/github/sync?candidate=<id>` | POST | `501` `{"status":"not_implemented"}`. It makes no GitHub call and reads no history. |
| anything else | any | Static files from `web/`. |

Auth is `Authorization: Bearer <key>` or `X-API-Key: <key>`, compared as a
SHA-256 digest.

There is no TLS termination, no CORS configuration and no rate limiting in this
service. Put it behind a reverse proxy that does those things before exposing it
to a network you do not control.

### Metrics

`/metrics` carries two real families, both recorded in-process:

- `http_requests_total{method,route,status_class}` and
  `http_request_duration_seconds{method,route,status_class}` — every request,
  including 401s and 404s. `route` is the warp path pattern, not the concrete
  path, so `/api/candidate/<anything>` is one series and the label set cannot
  grow with traffic.
- `verification_duration_seconds{layer,outcome}` where `layer` is
  `gate|harness|mission|tamper` and `outcome` is `pass|fail|timeout|error`.

## Configuration

| Variable | Default |
|---|---|
| `HIREBRIDGE_DB_PATH` | `hirebridge.db` |
| `HIREBRIDGE_SERVER_ADDR` | `0.0.0.0:8080` |
| `HIREBRIDGE_LOG_LEVEL` | `info` |
| `HIREBRIDGE_TEMP_DIR` | `/tmp/hirebridge` |
| `HIREBRIDGE_API_KEY` | unset — auth disabled |
| `GITHUB_TOKEN` | unset — unauthenticated GitHub requests |

`hirebridge.db` is a SQLite file created on first write. It is checked into this
repository, which it should not be.

## Docker

```bash
docker compose up          # serves on http://127.0.0.1:8123
```

Auth is off unless you set `HIREBRIDGE_API_KEY` in the environment before
`compose up`.

## What is a scaffold, not a tool

These subcommands compute real arithmetic over numbers the caller supplies. They
do not measure, observe or fetch anything, so their output describes your input
rather than the candidate.

- **`team`** — every member is created with the same hardcoded skills
  (`Rust`, `TypeScript`), the same collaboration score (7) and leadership score
  (5), and the challenge's required skills are hardcoded to `Rust`. The
  compatibility score is therefore a function of constants. `--candidates` only
  supplies the ids.
- **`assess-candidate`**, **`learning-plan`**, **`mentor-match`** — the
  candidate's competency profile is a hardcoded literal (`Rust` advanced,
  `TypeScript` intermediate, 4 years, one certification). Your `--skills` list is
  matched against that fiction, so gaps are computed against a profile that has
  nothing to do with the candidate you named.
- **`mission`** — checks whether the `--output` string you passed contains
  criteria from the mission definition. It grades the text you supplied.
- **`analytics`, `/api/stats` and the dashboard** — these read the claims table,
  so they are only as trustworthy as what is in it, and two of their figures are
  easy to misread:
  - `overall_pass_rate` is `total_passes / total_claims`, where `total_claims` is
    every claim ever submitted. A `Pending` claim — never verified — sits in the
    denominator as though it had failed. A candidate with 2 verified and 3
    unverified claims reads as 40%, not 100%.
  - A candidate scorecard's "skills" are found by substring-matching the words
    `rust`, `typescript`, `python`, `go`, `java`, `react`, `node` inside the
    candidate's own claim sentences. It is a keyword count over their prose, not
    a competency finding.
- **The web dashboard** is two static HTML files with no build step and no
  client-side routing.

## Known limitations

- **`cargo build` fails for a standalone clone.** The checked-in `Cargo.lock`
  pins `metrics-exporter-prometheus 0.15.3`, which depends on `metrics 0.23`, while
  `Cargo.toml` requires `metrics 0.24`. That pair does not compile:
  `PrometheusRecorder` does not implement `metrics::Recorder`. The lockfile is a
  leftover from before this crate became a member of a parent Cargo workspace —
  where it is ignored and the parent's lockfile wins — so it only bites people
  cloning the repository on its own. Delete it, or regenerate it with
  `cargo update -p metrics-exporter-prometheus`.
- The three `/api/*` handlers call `Database::new(...).unwrap()`, so a broken
  database panics inside the request instead of returning 500.
- `insert_claim` issues two inserts without a transaction, so a failure between
  them leaves the counts inconsistent.
- No `LICENSE` file exists, so there is no license to grant you one. An earlier
  version of this README asserted MIT; the assertion was dropped rather than
  restated.
- Integration tests share one process-wide Prometheus recorder, and
  `PrometheusHandle::render` drains pending histogram samples. They serialise on a
  mutex to keep each render self-consistent, but a suite-wide failure has not been
  fully explained; one run in ~40 reported a single failure that could not be
  reproduced.

## Development

```bash
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

CI runs all three plus a `cargo audit` advisory check, and publishes a container
image to GHCR on release tags.