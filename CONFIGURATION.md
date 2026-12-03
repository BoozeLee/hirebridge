# Showdown Configuration

All configuration is via environment variables. A `.env` file can be used with `docker-compose`.

## Environment Variables

| Variable | Default | Description |
|---|---|---|
| `SHOWDOWN_DB_PATH` | `showdown.db` | SQLite database path |
| `SHOWDOWN_SERVER_ADDR` | `0.0.0.0:8080` | Dashboard server address |
| `SHOWDOWN_LOG_LEVEL` | `info` | Log level (debug/info/warn/error) |
| `SHOWDOWN_TEMP_DIR` | `/tmp/showdown` | Temporary files directory |
| `SHOWDOWN_API_KEY` | — | When set, all dashboard routes except `/health` require an `Authorization: Bearer <key>` or `X-API-Key: <key>` header (empty value = auth off) |
| `GITHUB_TOKEN` | — | GitHub API token (optional) |

## Docker Compose

```yaml
environment:
  - SHOWDOWN_DB_PATH=/app/data/showdown.db
  - SHOWDOWN_TEMP_DIR=/tmp/showdown
  - SHOWDOWN_LOG_LEVEL=info
  - SHOWDOWN_SERVER_ADDR=0.0.0.0:8080
  - SHOWDOWN_API_KEY=${SHOWDOWN_API_KEY:-}
  - GITHUB_TOKEN=${GITHUB_TOKEN:-}
```

## Logging

Structured JSON logs are output to stdout when running `serve`. Log level controlled by `SHOWDOWN_LOG_LEVEL`.
