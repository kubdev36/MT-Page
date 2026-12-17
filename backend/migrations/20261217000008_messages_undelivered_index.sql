-- no-transaction
-- Conversations with a reply that did not reach the customer. Partial: there are few of them.
CREATE INDEX CONCURRENTLY IF NOT EXISTS idx_messages_undelivered
    ON messages (conversation_id) WHERE delivery_status IN ('failed', 'unknown') AND NOT delivery_dismissed;
