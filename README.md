# AI Portal

Gateway and management portal for the closed-network AI platform. One Rust binary serves:

* `/v1/*`: OpenAI-compatible gateway (chat/completions, completions, embeddings, models)
* `/ollama/api/*`: Ollama-compatible gateway (chat, generate, embed, tags, show), translated to the OpenAI API upstream
* `/api/*`: the portal API, and the React UI at `/`

Every gateway request carries a personal or service API key. The gateway resolves the user
(for Open WebUI service keys, from the `X-OpenWebUI-User-Email` header), checks model access
(public or per group), requests-per-minute, daily and monthly token quotas and per-model
concurrency, maps public model names (`fast`, `deep`) to upstream ones, streams the answer, and
logs metadata and token counts. Prompts and answers are never stored.

Upstream connections are OpenAI-type (OLLA, vLLM; base URL up to `/v1`) or Ollama-type
(server root). Models are discovered from the servers (`/models` or `/api/tags`) and published
from the portal.

Sign-in: local accounts (default `admin` / `admin`, password change forced at first login),
LDAP / Active Directory, and Keycloak (OIDC, authorization code + PKCE). AD and Keycloak groups
are synced at sign-in and can carry model access and quotas.

## Layout

```
backend/    Rust (axum, sqlx/Postgres, reqwest, ldap3). migrations/ run at start.
frontend/   React + Vite + TypeScript. Base UI, sonner, @number-flow/react. Plain CSS, EN/HE (RTL).
certs/      Organization root CA to bake into the image (optional).
Dockerfile  UI build, server build, slim runtime.
```

## Develop

```powershell
docker run -d --name aip-dev-db -e POSTGRES_USER=aip -e POSTGRES_PASSWORD=dev -e POSTGRES_DB=aip -p 55432:5432 postgres:16
```

```powershell
cd backend; $env:DATABASE_URL='postgres://aip:dev@127.0.0.1:55432/aip'; $env:AIP_SECRET_KEY='dev'; $env:AIP_BIND='127.0.0.1:18080'; $env:AIP_STATIC_DIR='../frontend/dist'; cargo run
```

```powershell
cd frontend; npm run dev
```

The Vite dev server proxies `/api`, `/v1` and `/ollama` to `127.0.0.1:18080`.

## Build the image for the closed network

```powershell
docker build -t ai-portal:0.1.1 .
```

```powershell
docker save ai-portal:0.1.1 postgres:16 -o ai-portal-0.1.1-images.tar
```

Deployment (Portainer stack, Traefik, env variables): see `deploy/README.md`.

## Environment variables

| Variable | Meaning |
|---|---|
| `DATABASE_URL` | Postgres connection string (required) |
| `AIP_SECRET_KEY` | Encrypts stored secrets (required; never change it) |
| `AIP_BIND` | Listen address, default `0.0.0.0:8080` |
| `AIP_PORTAL_URL` | Public address (first start; then Settings > General) |
| `AIP_SECURE_COOKIES` | `1` behind HTTPS |
| `AIP_TIMEZONE` | Day boundaries for quotas and charts, default `Asia/Jerusalem` |
| `INITIAL_ADMIN_USERNAME` / `INITIAL_ADMIN_PASSWORD` | First admin, default `admin` / `admin` |
| `AI_BASE_URL`, `AI_PROVIDER`, `AI_API_KEY`, `AI_CONNECTION_NAME` | First AI connection (first start only) |
| `LDAP_*`, `OIDC_*` | Pre-fill LDAP and SSO settings (first start only) |
