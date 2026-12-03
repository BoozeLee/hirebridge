# Showdown

**Show what you built. Get hired for it.** Showdown connects people hiring in AI
with people who build with it: <https://boozelee.github.io/showdown/>

- **Builders** make a free proof card of their real work (`/card/`): one sentence
  per claim, a link to the work, and optionally a command anyone can re-run.
- **Hiring teams** paste a job post (`/hire/`) and get three proof requirements,
  a two-hour work sample and a walkthrough scorecard, then share a role link that
  candidates check their cards against.
- No accounts, no database, no tracking: cards and roles live inside their own
  links. Nothing ranks or rejects people; humans decide. It is designed to stay
  outside the EU AI Act's high-risk recruitment category, though that line is
  not yet tested by regulators. `design/` holds the theme and hero-art notes.

The site is a Jekyll app in [`site/`](site/); the AI-role library that drives
every template and requirement is [`site/_data/areas.yml`](site/_data/areas.yml).
Formerly HireBridge.

## The engine

A CLI and HTTP service for checking hiring claims against evidence that can be
re-run: you submit a claim plus the shell commands that prove it, Showdown
clones the repository, runs those commands, stores the exit codes and output, and
records a `Pass`/`Fail`. A tamper suite then breaks the same files on purpose and
tells you which breaks the gate caught.

An earlier version shipped six `AI` assessment layers — `team`, `mission`,
`assess`, `assess-candidate`, `learning-plan`, `mentor-match`. None of them
contained a model, a prompt or any network call; they computed real arithmetic
over hardcoded constants and printed a score. They are removed, because a command
that cannot fail should not be able to report a result.

Every figure this tool prints comes from evidence it actually ran. [Figures that
are easy to misread](#figures-that-are-easy-to-misread) names the two that are
easy to over-read.

## Quick start

```bash
cargo build --release

# The --verify commands are the whole point: without them there is nothing to run.
./target/release/showdown claim "I wrote the tamper suite" \
    --candidate carol \
    --repo https://github.com/you/showdown.git \
    --verify "grep -c 'pub fn run_tamper_suite' src/tamper.rs" --expect "1" \
    --verify "test -f src/metrics.rs"

./target/release/showdown verify claim-1791035336567-0
```

```
Claim submitted: claim-1791035336567-0
  2 verification command(s) will run; verify it with: showdown verify claim-1791035336567-0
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
./target/release/showdown tamper claim-1791035336567-0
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

That is the whole command surface. An earlier version also shipped `team`,
`mission`, `assess`, `assess-candidate`, `learning-plan` and `mentor-match`; they
computed real arithmetic over hardcoded constants and were removed rather than
documented, because no command that cannot fail should be able to report a score.
See [the history](https://github.com/BoozeLee/showdown/commits/main).

Flags accepted and ignored: `verify --clean-clone`, `claims --status`,
`report --format`. They parse but do not change behaviour.

## HTTP API

`serve` binds `SHOWDOWN_SERVER_ADDR`, default `0.0.0.0:8080`. Set
`SHOWDOWN_API_KEY` to require it; when unset, **every endpoint is open**.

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
  `gate|harness|tamper` and `outcome` is `pass|fail|timeout|error`.

## Configuration

| Variable | Default |
|---|---|
| `SHOWDOWN_DB_PATH` | `showdown.db` |
| `SHOWDOWN_SERVER_ADDR` | `0.0.0.0:8080` |
| `SHOWDOWN_LOG_LEVEL` | `info` |
| `SHOWDOWN_TEMP_DIR` | `/tmp/showdown` |
| `SHOWDOWN_API_KEY` | unset — auth disabled |
| `GITHUB_TOKEN` | unset — unauthenticated GitHub requests |

`showdown.db` is a SQLite file created on first write. It is checked into this
repository, which it should not be.

## Docker

```bash
docker compose up          # serves on http://127.0.0.1:8123
```

Auth is off unless you set `SHOWDOWN_API_KEY` in the environment before
`compose up`.

## Figures that are easy to misread

These read the claims table, so they are only as trustworthy as what is in it,
and two of their numbers are easy to over-read.

- **`analytics`, `/api/stats` and the dashboard**:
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