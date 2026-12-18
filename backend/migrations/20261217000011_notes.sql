-- Internal notes on a conversation (ADR-025). Never sent to the customer.
CREATE TABLE conversation_notes (
    id              BIGSERIAL PRIMARY KEY,
    conversation_id BIGINT      NOT NULL REFERENCES conversations (id),
    -- Made by the client, so that a repeated request does not store the note twice.
    client_note_id  TEXT        NOT NULL,
    content         TEXT        NOT NULL,
    -- Background. NULL = none.
    color           TEXT        CHECK (color ~ '^#[0-9a-f]{6}$'),
    -- Like messages.attachments.
    attachments     JSONB       NOT NULL DEFAULT '[]',
    actor           TEXT        NOT NULL,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
    deleted_at      TIMESTAMPTZ,
    deleted_by      TEXT,
    CONSTRAINT uq_notes_client_id UNIQUE (conversation_id, client_note_id)
);
CREATE INDEX idx_notes_conversation ON conversation_notes (conversation_id, id DESC) WHERE deleted_at IS NULL;

-- An upload belongs to a message or to a note: what is in a note can never go out in a reply.
ALTER TABLE media
    ADD COLUMN note_id BIGINT REFERENCES conversation_notes (id),
    ADD CONSTRAINT ck_media_one_owner CHECK (message_id IS NULL OR note_id IS NULL);
