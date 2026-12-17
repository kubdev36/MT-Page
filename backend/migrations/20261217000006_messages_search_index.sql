-- no-transaction
CREATE INDEX CONCURRENTLY IF NOT EXISTS idx_messages_search ON messages USING gin (search_text(content) gin_trgm_ops);
