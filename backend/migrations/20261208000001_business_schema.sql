-- MTMPage POC business schema (Engineering Brief section 6.3).
-- Job queue tables live in schema "apalis" and are managed by apalis-postgres, not here.

CREATE TABLE customers (
    id                   BIGSERIAL PRIMARY KEY,
    channel_id           TEXT        NOT NULL,
    external_customer_id TEXT        NOT NULL,
    name                 TEXT,
    created_at           TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at           TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT uq_customers_channel_external UNIQUE (channel_id, external_customer_id)
);

CREATE TABLE conversations (
    id                       BIGSERIAL PRIMARY KEY,
    channel_id               TEXT        NOT NULL,
    external_conversation_id TEXT        NOT NULL,
    customer_id              BIGINT      NOT NULL REFERENCES customers (id),
    -- No FK on last_message_id to avoid a creation cycle with messages; updated after insert.
    last_message_id          BIGINT,
    -- Ordering key of the last message: (sent_at, external_message_id). Used so a late message never moves "last" backwards.
    last_message_at          TIMESTAMPTZ,
    last_message_external_id TEXT,
    unread_count             INTEGER     NOT NULL DEFAULT 0 CHECK (unread_count >= 0),
    created_at               TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at               TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT uq_conversations_channel_external UNIQUE (channel_id, external_conversation_id)
);

CREATE TABLE messages (
    id                  BIGSERIAL PRIMARY KEY,
    channel_id          TEXT        NOT NULL,
    external_message_id TEXT        NOT NULL,
    conversation_id     BIGINT      NOT NULL REFERENCES conversations (id),
    sender_id           TEXT        NOT NULL,
    direction           TEXT        NOT NULL CHECK (direction IN ('inbound', 'outbound')),
    content             TEXT        NOT NULL,
    sent_at             TIMESTAMPTZ NOT NULL,
    received_at         TIMESTAMPTZ NOT NULL,
    persisted_at        TIMESTAMPTZ NOT NULL DEFAULT now(),
    source              TEXT        NOT NULL,
    trace_id            TEXT        NOT NULL,
    raw_payload         JSONB       NOT NULL,
    -- Business-level idempotency: the same provider message is stored once, whatever happens upstream.
    CONSTRAINT uq_messages_channel_external UNIQUE (channel_id, external_message_id)
);

-- History page: newest first with a stable cursor (sent_at, id).
CREATE INDEX idx_messages_conversation_history ON messages (conversation_id, sent_at DESC, id DESC);

CREATE TABLE outbox_events (
    id           BIGSERIAL PRIMARY KEY,
    -- Unique per business fact (e.g. "message.persisted:<message id>") so a replay cannot create a second event.
    event_key    TEXT        NOT NULL UNIQUE,
    event_type   TEXT        NOT NULL,
    aggregate_id BIGINT      NOT NULL,
    message_id   BIGINT,
    payload      JSONB       NOT NULL,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
    published_at TIMESTAMPTZ,
    attempts     INTEGER     NOT NULL DEFAULT 0,
    claimed_by   TEXT,
    claimed_at   TIMESTAMPTZ,
    last_error   TEXT
);

-- Dispatcher scans only unpublished rows.
CREATE INDEX idx_outbox_unpublished ON outbox_events (id) WHERE published_at IS NULL;

CREATE TABLE read_receipts (
    conversation_id          BIGINT      NOT NULL REFERENCES conversations (id),
    reader_scope             TEXT        NOT NULL,
    -- Watermark: everything up to (last_read_at, last_read_external_id) is read.
    last_read_at             TIMESTAMPTZ NOT NULL,
    last_read_external_id    TEXT        NOT NULL,
    updated_at               TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (conversation_id, reader_scope)
);
