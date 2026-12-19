-- Login (ADR-027). Staff accounts and their sessions; the ERP will later sign people in through external_id.
CREATE TABLE staff (
    id BIGSERIAL PRIMARY KEY,
    username TEXT NOT NULL CHECK (username ~ '^[a-z0-9._-]{3,50}$'),
    display_name TEXT NOT NULL CHECK (length(btrim(display_name)) BETWEEN 1 AND 100),
    -- NULL: cannot sign in with a password (an ERP account, later).
    password_hash TEXT,
    external_id TEXT UNIQUE,
    locked_at TIMESTAMPTZ,
    last_seen_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX uq_staff_username ON staff (username);

-- Only the SHA-256 of the cookie's token: the table alone does not let anyone sign in.
CREATE TABLE staff_sessions (
    token_hash BYTEA PRIMARY KEY,
    staff_id BIGINT NOT NULL REFERENCES staff (id) ON DELETE CASCADE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    last_seen_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    expires_at TIMESTAMPTZ NOT NULL,
    ip TEXT,
    user_agent TEXT
);
CREATE INDEX ix_staff_sessions_staff ON staff_sessions (staff_id);
CREATE INDEX ix_staff_sessions_expires ON staff_sessions (expires_at);

-- Every attempt: failures are counted from here to slow down password guessing.
CREATE TABLE login_events (
    id BIGSERIAL PRIMARY KEY,
    username TEXT NOT NULL,
    staff_id BIGINT REFERENCES staff (id) ON DELETE SET NULL,
    ip TEXT,
    result TEXT NOT NULL CHECK (result IN ('ok', 'wrong', 'locked', 'throttled', 'logout')),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX ix_login_events_username ON login_events (username, created_at);
CREATE INDEX ix_login_events_ip ON login_events (ip, created_at);
