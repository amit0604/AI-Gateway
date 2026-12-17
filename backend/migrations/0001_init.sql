-- AI Portal: gateway + management schema.
-- No prompt or completion content is ever stored: only metadata and token counts.

CREATE TABLE users (
    id             UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    username       TEXT NOT NULL UNIQUE,
    display_name   TEXT NOT NULL DEFAULT '',
    email          TEXT,
    role           TEXT NOT NULL DEFAULT 'user' CHECK (role IN ('admin', 'user')),
    source         TEXT NOT NULL DEFAULT 'local' CHECK (source IN ('local', 'ldap', 'oidc', 'webui')),
    password_hash  TEXT,
    must_change_password BOOLEAN NOT NULL DEFAULT FALSE,
    active         BOOLEAN NOT NULL DEFAULT TRUE,
    created_at     TIMESTAMPTZ NOT NULL DEFAULT now(),
    last_login_at  TIMESTAMPTZ,
    last_active_at TIMESTAMPTZ
);
CREATE INDEX users_email_idx ON users (lower(email));

CREATE TABLE groups (
    id          UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    name        TEXT NOT NULL UNIQUE,
    description TEXT NOT NULL DEFAULT '',
    source      TEXT NOT NULL DEFAULT 'local' CHECK (source IN ('local', 'ldap', 'oidc')),
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE user_groups (
    user_id  UUID NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    group_id UUID NOT NULL REFERENCES groups (id) ON DELETE CASCADE,
    PRIMARY KEY (user_id, group_id)
);

CREATE TABLE upstreams (
    id         UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    name       TEXT NOT NULL UNIQUE,
    -- 'openai': base_url ends at /v1 (OLLA, vLLM). 'ollama': base_url is the server root.
    kind       TEXT NOT NULL DEFAULT 'openai' CHECK (kind IN ('openai', 'ollama')),
    base_url   TEXT NOT NULL,
    api_key    TEXT,
    enabled    BOOLEAN NOT NULL DEFAULT TRUE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE models (
    id              UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    name            TEXT NOT NULL UNIQUE,          -- public name clients use, e.g. "fast"
    upstream_id     UUID NOT NULL REFERENCES upstreams (id) ON DELETE RESTRICT,
    upstream_model  TEXT NOT NULL,                 -- name the upstream knows, e.g. "qwen3.6:35b"
    description     TEXT NOT NULL DEFAULT '',
    enabled         BOOLEAN NOT NULL DEFAULT TRUE,
    visibility      TEXT NOT NULL DEFAULT 'all' CHECK (visibility IN ('all', 'groups')),
    max_concurrency INT CHECK (max_concurrency IS NULL OR max_concurrency > 0),
    sort_order      INT NOT NULL DEFAULT 0,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE model_groups (
    model_id UUID NOT NULL REFERENCES models (id) ON DELETE CASCADE,
    group_id UUID NOT NULL REFERENCES groups (id) ON DELETE CASCADE,
    PRIMARY KEY (model_id, group_id)
);

CREATE TABLE api_keys (
    id           UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id      UUID NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    name         TEXT NOT NULL,
    prefix       TEXT NOT NULL,
    key_hash     TEXT NOT NULL UNIQUE,
    kind         TEXT NOT NULL DEFAULT 'personal' CHECK (kind IN ('personal', 'service')),
    created_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
    last_used_at TIMESTAMPTZ,
    expires_at   TIMESTAMPTZ,
    revoked_at   TIMESTAMPTZ
);
CREATE INDEX api_keys_user_idx ON api_keys (user_id);

CREATE TABLE quota_policies (
    id                  UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    scope               TEXT NOT NULL CHECK (scope IN ('default', 'group', 'user')),
    group_id            UUID REFERENCES groups (id) ON DELETE CASCADE,
    user_id             UUID REFERENCES users (id) ON DELETE CASCADE,
    tokens_per_day      BIGINT,
    tokens_per_month    BIGINT,
    requests_per_minute INT,
    updated_at          TIMESTAMPTZ NOT NULL DEFAULT now(),
    CHECK ((scope = 'default' AND group_id IS NULL AND user_id IS NULL)
        OR (scope = 'group' AND group_id IS NOT NULL AND user_id IS NULL)
        OR (scope = 'user' AND user_id IS NOT NULL AND group_id IS NULL))
);
CREATE UNIQUE INDEX quota_default_uq ON quota_policies (scope) WHERE scope = 'default';
CREATE UNIQUE INDEX quota_group_uq ON quota_policies (group_id) WHERE group_id IS NOT NULL;
CREATE UNIQUE INDEX quota_user_uq ON quota_policies (user_id) WHERE user_id IS NOT NULL;
INSERT INTO quota_policies (scope) VALUES ('default');

CREATE TABLE request_log (
    id                BIGSERIAL PRIMARY KEY,
    ts                TIMESTAMPTZ NOT NULL DEFAULT now(),
    user_id           UUID REFERENCES users (id) ON DELETE SET NULL,
    key_id            UUID REFERENCES api_keys (id) ON DELETE SET NULL,
    model             TEXT NOT NULL,
    upstream_model    TEXT NOT NULL DEFAULT '',
    client            TEXT NOT NULL DEFAULT 'api',
    endpoint          TEXT NOT NULL,
    status            INT NOT NULL,
    prompt_tokens     INT NOT NULL DEFAULT 0,
    completion_tokens INT NOT NULL DEFAULT 0,
    latency_ms        INT NOT NULL DEFAULT 0,
    ttft_ms           INT,
    stream            BOOLEAN NOT NULL DEFAULT FALSE,
    error             TEXT,
    chat_id           TEXT
);
CREATE INDEX request_log_ts_idx ON request_log (ts);
CREATE INDEX request_log_user_ts_idx ON request_log (user_id, ts);
CREATE INDEX request_log_model_ts_idx ON request_log (model, ts);

CREATE TABLE sessions (
    token_hash TEXT PRIMARY KEY,
    user_id    UUID NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    expires_at TIMESTAMPTZ NOT NULL
);

CREATE TABLE audit_log (
    id         BIGSERIAL PRIMARY KEY,
    ts         TIMESTAMPTZ NOT NULL DEFAULT now(),
    actor_id   UUID REFERENCES users (id) ON DELETE SET NULL,
    actor_name TEXT NOT NULL DEFAULT '',
    action     TEXT NOT NULL,
    target     TEXT NOT NULL DEFAULT '',
    details    JSONB NOT NULL DEFAULT '{}'::jsonb
);
CREATE INDEX audit_log_ts_idx ON audit_log (ts);

CREATE TABLE settings (
    key        TEXT PRIMARY KEY,
    value      JSONB NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
