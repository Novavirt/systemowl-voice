# syntax=docker/dockerfile:1.7
# ---- Backend build -----------------------------------------------------------
FROM rust:1.99-bookworm AS backend
WORKDIR /src
COPY Cargo.toml Cargo.lock rustfmt.toml ./
COPY crates crates
COPY providers providers
COPY migrations migrations
COPY examples examples
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --release -p systemowl-server && cp target/release/systemowl-voice /systemowl-voice

# ---- Frontend build ----------------------------------------------------------
FROM node:24-bookworm-slim AS web
WORKDIR /web
COPY apps/web/package.json apps/web/package-lock.json ./
RUN npm ci
COPY apps/web ./
RUN npm run build

# ---- Backend runtime ---------------------------------------------------------
FROM debian:bookworm-slim AS app
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates curl && rm -rf /var/lib/apt/lists/* \
    && useradd --system --uid 10001 --home /app systemowl
WORKDIR /app
COPY --from=backend /systemowl-voice /usr/local/bin/systemowl-voice
COPY --from=web /web/dist /app/web
ENV BIND_ADDR=0.0.0.0:8080 WEB_DIST_DIR=/app/web SYSTEMOWL_ENV=production LOG_JSON=true
USER systemowl
EXPOSE 8080
HEALTHCHECK --interval=15s --timeout=3s --retries=5 CMD curl -fsS http://127.0.0.1:8080/readyz || exit 1
ENTRYPOINT ["systemowl-voice"]
CMD ["serve"]

# ---- Frontend runtime (static files + reverse proxy to the backend) ----------
FROM nginxinc/nginx-unprivileged:1.27-alpine AS frontend
COPY deploy/nginx/default.conf /etc/nginx/conf.d/default.conf
COPY --from=web /web/dist /usr/share/nginx/html
EXPOSE 8081
