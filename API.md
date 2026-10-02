# HireBridge API

The web dashboard exposes a JSON API and serves a static HTML frontend.

## Endpoints

| Method | Path | Description |
|---|---|---|
| GET | `/health` | Health check — returns `{"status":"ok"}` |
| GET | `/metrics` | Prometheus metrics |
| GET | `/api/stats` | Aggregate pass rate stats |
| GET | `/api/candidates` | List all candidates |
| GET | `/api/candidate/:id` | Candidate scorecard |
| POST | `/api/github/sync?candidate=&repo=` | Sync GitHub activity |
| GET | `/` | Web dashboard (SPA) |

## Response Formats

### `/api/stats`
```json
{
  "total_claims": 42,
  "pass_rate": 0.85,
  "passed": 36,
  "failed": 6
}
```

### `/api/candidates`
```json
[
  {"candidate_id": "alice", "claim_count": 5, "pass_rate": 1.0}
]
```

### `/api/candidate/:id`
```json
{
  "candidate_id": "alice",
  "total_claims": 5,
  "passed": 5,
  "failed": 0,
  "score": 95.0
}
```

### `/api/github/sync`
```json
{
  "candidate": "alice",
  "status": "synced",
  "commits": 12,
  "prs": 3
}
```

## Error Handling

All endpoints return JSON errors with appropriate HTTP status codes.
