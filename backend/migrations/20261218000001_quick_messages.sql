-- Quick messages (ADR-026). Like labels: a group of quick messages is used by the channels attached to it.
CREATE TABLE quick_message_groups (
    id         BIGSERIAL PRIMARY KEY,
    name       TEXT        NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX uq_quick_groups_name ON quick_message_groups (lower(name));

CREATE TABLE quick_message_group_channels (
    channel_id TEXT   CONSTRAINT uq_quick_group_channels PRIMARY KEY,
    group_id   BIGINT NOT NULL REFERENCES quick_message_groups (id) ON DELETE CASCADE
);
CREATE INDEX idx_quick_group_channels_group ON quick_message_group_channels (group_id);

CREATE TABLE quick_messages (
    id          BIGSERIAL PRIMARY KEY,
    group_id    BIGINT      NOT NULL REFERENCES quick_message_groups (id) ON DELETE CASCADE,
    -- Typed after "/" in the chat input.
    shortcut    TEXT        CHECK (shortcut ~ '^[0-9a-z_-]{1,20}$'),
    title       TEXT        NOT NULL,
    background  TEXT        NOT NULL CHECK (background ~ '^#[0-9a-f]{6}$'),
    color       TEXT        NOT NULL CHECK (color ~ '^#[0-9a-f]{6}$'),
    category    TEXT,
    position    INTEGER     NOT NULL,
    content     TEXT        NOT NULL,
    -- Like messages.attachments.
    attachments JSONB       NOT NULL DEFAULT '[]',
    -- Sent after it, in order: [{"content", "attachments"}].
    children    JSONB       NOT NULL DEFAULT '[]',
    enabled     BOOLEAN     NOT NULL DEFAULT TRUE,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX uq_quick_shortcut ON quick_messages (group_id, shortcut);
CREATE INDEX idx_quick_messages_group ON quick_messages (group_id, position, id);

-- Pictures and files of quick messages. Never sent themselves: each reply gets a copy, so they stay usable.
ALTER TABLE media
    ADD COLUMN quick BOOLEAN NOT NULL DEFAULT FALSE,
    DROP CONSTRAINT ck_media_one_owner,
    ADD CONSTRAINT ck_media_one_owner CHECK (num_nonnulls(message_id, note_id) + quick::int <= 1);
