-- Conversation labels (ADR-023). A group of labels is used by the channels attached to it.
CREATE TABLE label_groups (
    id         BIGSERIAL PRIMARY KEY,
    name       TEXT        NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX uq_label_groups_name ON label_groups (lower(name));

-- A channel uses one group, so that a name or a shortcut means one label there.
CREATE TABLE label_group_channels (
    channel_id TEXT   CONSTRAINT uq_label_group_channels PRIMARY KEY,
    group_id   BIGINT NOT NULL REFERENCES label_groups (id) ON DELETE CASCADE
);
CREATE INDEX idx_label_group_channels_group ON label_group_channels (group_id);

CREATE TABLE labels (
    id         BIGSERIAL PRIMARY KEY,
    group_id   BIGINT      NOT NULL REFERENCES label_groups (id) ON DELETE CASCADE,
    name       TEXT        NOT NULL,
    -- Alt + this key.
    shortcut   TEXT        CHECK (shortcut ~ '^[1-9A-Z]$'),
    background TEXT        NOT NULL CHECK (background ~ '^#[0-9a-f]{6}$'),
    color      TEXT        NOT NULL CHECK (color ~ '^#[0-9a-f]{6}$'),
    position   INTEGER     NOT NULL,
    -- Off: cannot be added any more, but stays on the conversations that have it.
    enabled    BOOLEAN     NOT NULL DEFAULT TRUE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX uq_labels_name ON labels (group_id, lower(name));
CREATE UNIQUE INDEX uq_labels_shortcut ON labels (group_id, shortcut);

-- On the conversation itself: the worker sends the row it has just updated, so the labels in an event always belong to
-- its labels_version. The id of a deleted label stays here and means nothing: deleting one must not lock every
-- conversation that had it while messages come in.
ALTER TABLE conversations
    ADD COLUMN label_ids      BIGINT[] NOT NULL DEFAULT '{}',
    ADD COLUMN labels_version INTEGER  NOT NULL DEFAULT 0;

CREATE TABLE conversation_label_events (
    id              BIGSERIAL PRIMARY KEY,
    conversation_id BIGINT      NOT NULL REFERENCES conversations (id),
    label_id        BIGINT      NOT NULL,
    -- As it was then: the label may be renamed or deleted later.
    label_name      TEXT        NOT NULL,
    action          TEXT        NOT NULL CHECK (action IN ('added', 'removed')),
    actor           TEXT        NOT NULL,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX idx_label_events_conversation ON conversation_label_events (conversation_id, id DESC);
