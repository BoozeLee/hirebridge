# HireBridge Configuration

All configuration is via environment variables. A `.env` file can be used with `docker-compose`.

## Environment Variables

| Variable | Default | Description |
|---|---|---|
| `HIREBRIDGE_DB_PATH` | `hirebridge.db` | SQLite database path |
| `HIREBRIDGE_SANDBOX_DIR` | `./sandbox` | Sandbox directory for task execution |
| `HIREBRIDGE_CLAIMS_DIR` | `./claims` | Claims storage directory |
| `HIREBRIDGE_SERVER_ADDR` | `127.0.0.1:8080` | Dashboard server address |
| `HIREBRIDGE_LOG_LEVEL` | `info` | Log level (debug/info/warn/error) |
| `HIREBRIDGE_TEMP_DIR` | `/tmp/hirebridge` | Temporary files directory |
| `HIREBRIDGE_API_KEY` | — | When set, all dashboard routes except `/health` require an `Authorization: Bearer <key>` or `X-API-Key: <key>` header (empty value = auth off) |
| `GITHUB_TOKEN` | — | GitHub API token (optional) |

## Docker Compose

```yaml
environment:
  - HIREBRIDGE_DB_PATH=/app/data/hirebridge.db
  - HIREBRIDGE_SANDBOX_DIR=/app/data/sandbox
  - HIREBRIDGE_CLAIMS_DIR=/app/data/claims
  - HIREBRIDGE_TEMP_DIR=/tmp/hirebridge
  - HIREBRIDGE_LOG_LEVEL=info
  - GITHUB_TOKEN=${GITHUB_TOKEN:-}
```

## Logging

Structured JSON logs are output to stdout when running `serve`. Log level controlled by `HIREBRIDGE_LOG_LEVEL`.
