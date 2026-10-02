# Contributing to HireBridge

## Setup

```bash
git clone <repo>
cd hirebridge
cargo build --release
```

## Running Tests

```bash
cargo test
```

10 integration tests cover claim verification, tamper detection, mission evaluation, team formation, and professional development.

## Code Quality

```bash
cargo clippy
cargo fmt --check
cargo audit
```

## Architecture

- Rust edition 2021, workspace-managed
- `warp` for HTTP server
- `rusqlite` for persistence
- `anyhow` for error handling
- See `ARCHITECTURE.md` for system design

## Adding Features

1. Add module to `src/lib.rs` and `src/main.rs`
2. Add integration tests in `tests/integration.rs`
3. Update this README and API.md if adding endpoints
4. Run `cargo audit` before submitting PR
