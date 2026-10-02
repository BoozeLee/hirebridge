# HireBridge

AI-powered hiring verification tool. Verifies candidate claims against real-world evidence (GitHub activity, code samples, mission evaluations) and produces scored reports.

## Quick Start

```bash
cargo build --release
./target/release/hirebridge serve          # dashboard at http://127.0.0.1:8080
```

Or with Docker:

```bash
docker compose up
```

## Commands

| Command | Description |
|---|---|
| `hirebridge claim "<text>" --candidate <id>` | Submit a claim for verification |
| `hirebridge verify <claim-id>` | Run verification against evidence |
| `hirebridge tamper <claim-id>` | Run tamper detection suite |
| `hirebridge mission --title <t> --candidate <id>` | Evaluate a mission |
| `hirebridge team --challenge <id> --candidates <ids>` | Form a team |
| `hirebridge assess-candidate --candidate <id> --role <role>` | Competency gap analysis |
| `hirebridge learning-plan --candidate <id> --gaps <skills>` | Generate micro-learning plan |
| `hirebridge mentor-match --candidate <id> --skills <skills>` | Find mentorship matches |
| `hirebridge github-sync --candidate <id> --repo <url>` | Sync GitHub activity |
| `hirebridge serve` | Start web dashboard |

## Layers

1. **Gate** — claim verification with evidence collection
2. **Harness** — task sandbox execution
3. **Team Formation** — compatibility scoring, role assignment
4. **Mission Evaluation** — mission-based assessment
5. **Professional Development** — competency gaps, learning plans, mentorship
6. **GitHub Integration** — repo activity sync and verification
7. **Analytics** — pass rates, candidate scorecards
8. **Web Dashboard** — warp-based HTTP server with HTML UI

## License

MIT
