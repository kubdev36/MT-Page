-- no-transaction
-- Conversation list, most recent first, paged by keyset (last_message_at, id).
-- The expression must match the ORDER BY in database::read::list_conversations.
CREATE INDEX CONCURRENTLY IF NOT EXISTS idx_conversations_recent
    ON conversations ((COALESCE(last_message_at, '-infinity'::timestamptz)) DESC, id DESC);
