-- no-transaction
-- Unread counter of the inbox header. Partial: unread conversations are a small part of the table.
CREATE INDEX CONCURRENTLY IF NOT EXISTS idx_conversations_unread
    ON conversations (channel_id) WHERE unread_count > 0;
