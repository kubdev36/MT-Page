-- Images in messages (ADR-011).
-- messages.attachments: [{"id","type"}], written once with the message and never changed.
-- media: one row per image. Inbound rows are also the durable download queue: they commit with their message,
-- so a stored message always has its downloads scheduled. The bytes live in MEDIA_DIR, named by id.
ALTER TABLE messages ADD COLUMN attachments JSONB NOT NULL DEFAULT '[]';

CREATE TABLE media (
    id              TEXT PRIMARY KEY,
    channel_id      TEXT        NOT NULL,
    -- NULL = uploaded by an agent, not sent yet.
    message_id      BIGINT      REFERENCES messages (id),
    -- Platform URL of an inbound image; NULL for an agent upload.
    source_url      TEXT,
    status          TEXT        NOT NULL CHECK (status IN ('pending', 'stored', 'failed')),
    content_type    TEXT,
    size_bytes      BIGINT,
    attempts        INTEGER     NOT NULL DEFAULT 0,
    -- Also the lease: a claim moves it forward, so a dead worker's download becomes due again.
    next_attempt_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    last_error      TEXT,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
    stored_at       TIMESTAMPTZ,
    CONSTRAINT ck_media_stored CHECK (status <> 'stored' OR (content_type IS NOT NULL AND size_bytes IS NOT NULL)),
    CONSTRAINT ck_media_pending CHECK (status <> 'pending' OR source_url IS NOT NULL)
);

CREATE INDEX idx_media_pending ON media (next_attempt_at) WHERE status = 'pending';
-- The foreign key needs it when messages are deleted.
CREATE INDEX idx_media_message ON media (message_id);
