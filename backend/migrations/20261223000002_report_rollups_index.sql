-- no-transaction
-- Chia hội thoại > Đã xử lý: did someone (or this person) write in the conversation after it was given. Read from
-- the index alone. One statement per file (CONCURRENTLY refuses an implicit transaction).
CREATE INDEX CONCURRENTLY IF NOT EXISTS ix_messages_staff_conversation
    ON messages (conversation_id, sent_at) INCLUDE (staff_id) WHERE staff_id IS NOT NULL;
