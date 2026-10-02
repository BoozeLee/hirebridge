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

EXPOSE 8080

HEALTHCHECK --interval=30s --timeout=10s --start-period=5s --retries=3 \
  CMD wget -qO- http://localhost:8080/health || exit 1

CMD ["hirebridge", "serve"]
