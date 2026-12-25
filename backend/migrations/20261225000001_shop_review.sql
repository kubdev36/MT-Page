-- Ambiguous page echoes are evidence, not duplicates until the platform id confirms them.
CREATE TABLE shop_message_review (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    channel_id text NOT NULL,
    external_message_id text NOT NULL,
    envelope jsonb NOT NULL,
    reason text NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    next_check_at timestamptz NOT NULL DEFAULT now(),
    resolved_at timestamptz,
    resolution text,
    UNIQUE (channel_id, external_message_id)
);
CREATE INDEX idx_shop_review_pending ON shop_message_review(next_check_at, id)
    WHERE resolved_at IS NULL;
