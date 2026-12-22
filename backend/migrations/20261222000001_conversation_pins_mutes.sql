-- Ghim hội thoại and Tắt thông báo: each staff member's own. A pinned conversation goes to the top of that person's
-- list; a muted one rings no sound for them and is not counted in their unread counter.
CREATE TABLE conversation_pins (
    staff_id        BIGINT      NOT NULL REFERENCES staff (id) ON DELETE CASCADE,
    conversation_id BIGINT      NOT NULL REFERENCES conversations (id) ON DELETE CASCADE,
    pinned_at       TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (staff_id, conversation_id)
);

CREATE TABLE conversation_mutes (
    staff_id        BIGINT      NOT NULL REFERENCES staff (id) ON DELETE CASCADE,
    conversation_id BIGINT      NOT NULL REFERENCES conversations (id) ON DELETE CASCADE,
    muted_at        TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (staff_id, conversation_id)
);

-- ON DELETE CASCADE from conversations.
CREATE INDEX ix_conversation_pins_conversation ON conversation_pins (conversation_id);
CREATE INDEX ix_conversation_mutes_conversation ON conversation_mutes (conversation_id);
