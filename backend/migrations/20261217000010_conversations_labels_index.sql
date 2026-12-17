-- no-transaction
-- Filter by label. Partial: most updates of a conversation are for one without labels.
CREATE INDEX CONCURRENTLY IF NOT EXISTS idx_conversations_labels
    ON conversations USING gin (label_ids) WHERE label_ids <> '{}';
