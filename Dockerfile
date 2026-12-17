# AI Portal: Rust gateway + API, React UI served by the same binary.
#
# Build on a machine WITH internet (base images from Docker Hub, crates and npm packages online):
#   docker build -t ai-portal:0.1.1 .
# Build from Nexus instead: --build-arg REGISTRY=registry.example.local:5000/
#
# Put the organization root CA in ./certs to trust Keycloak/LDAPS/AI servers that use it.
ARG REGISTRY=
ARG NODE_IMAGE=${REGISTRY}node:24-slim
ARG RUST_IMAGE=${REGISTRY}rust:1-slim-trixie
ARG RUNTIME_IMAGE=${REGISTRY}debian:trixie-slim

# ---- 1. UI ----------------------------------------------------------------------------------
FROM ${NODE_IMAGE} AS ui
WORKDIR /ui
COPY frontend/package.json frontend/package-lock.json ./
RUN npm ci --no-audit --no-fund
COPY frontend/ ./
RUN npm run build

# ---- 2. Server ------------------------------------------------------------------------------
FROM ${RUST_IMAGE} AS build
WORKDIR /src
COPY backend/Cargo.toml backend/Cargo.lock ./
# Dependencies in their own layer: rebuilt only when the manifests change.
RUN mkdir src && echo 'fn main() {}' > src/main.rs && cargo build --release --locked \
    && rm -rf src target/release/ai-portal target/release/deps/ai_portal-* target/release/.fingerprint/ai-portal-*
COPY backend/src src
COPY backend/migrations migrations
RUN touch src/main.rs && cargo build --release --locked
COPY certs/ /tmp/certs/
RUN set -e; for f in /tmp/certs/*.crt /tmp/certs/*.pem; do \
      [ -f "$f" ] && cp "$f" "/usr/local/share/ca-certificates/$(basename "${f%.*}").crt" || true; \
    done; update-ca-certificates

# ---- 3. Runtime -----------------------------------------------------------------------------
FROM ${RUNTIME_IMAGE}
COPY --from=build /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/ca-certificates.crt
COPY --from=build /src/target/release/ai-portal /usr/local/bin/ai-portal
COPY --from=ui /ui/dist /app/static
RUN useradd --system --uid 1002 aiportal
USER aiportal
ENV AIP_BIND=0.0.0.0:8080 AIP_STATIC_DIR=/app/static AIP_TIMEZONE=Asia/Jerusalem \
    SSL_CERT_FILE=/etc/ssl/certs/ca-certificates.crt
EXPOSE 8080
HEALTHCHECK --interval=30s --timeout=5s --start-period=20s --retries=3 CMD ["ai-portal", "healthcheck"]
ENTRYPOINT ["ai-portal"]
