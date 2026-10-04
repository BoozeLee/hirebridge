FROM rust:1.96-alpine AS builder

RUN apk add --no-cache ca-certificates build-base

WORKDIR /app
COPY . .

RUN cargo build --release

FROM alpine:3.20

RUN apk add --no-cache ca-certificates

COPY --from=builder /app/target/release/hirebridge /usr/local/bin/hirebridge
COPY --from=builder /app/web /app/web

WORKDIR /app

# The image defaults to the same database path docker-compose.yml uses, and
# creates it. Before this, a bare `docker run` of the published image either
# wrote a stray hirebridge.db into /app or, when pointed at /data the way
# compose points it, hit a directory that did not exist and answered every
# /api request with a 500. Declaring VOLUME also means an orchestrator can
# mount real storage here without a read-write root filesystem.
ENV HIREBRIDGE_DB_PATH=/data/hirebridge.db
ENV HIREBRIDGE_TEMP_DIR=/tmp/hirebridge
ENV HIREBRIDGE_SERVER_ADDR=0.0.0.0:8080
RUN mkdir -p /data
VOLUME ["/data"]

EXPOSE 8080

# Checks the API, not just the liveness endpoint. /health answers ok from a
# process whose database is unopenable, so a healthcheck that only asks
# /health reports a healthy container while every real request 500s -- which
# is exactly what happened before the panic in serve.rs was fixed. The db
# touch is what makes this check mean anything.
HEALTHCHECK --interval=30s --timeout=10s --start-period=5s --retries=3 \
  CMD wget -qO- http://localhost:8080/health >/dev/null \
      && wget -qO- http://localhost:8080/api/stats >/dev/null || exit 1

CMD ["hirebridge", "serve"]
