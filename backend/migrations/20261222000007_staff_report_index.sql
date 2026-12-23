-- no-transaction
-- The messages of the people, by time, across conversations (ix_messages_staff is by person first), for
-- Báo cáo nhân viên. CONCURRENTLY: messages is the biggest table, and a plain build would stop every write to it.
CREATE INDEX CONCURRENTLY IF NOT EXISTS ix_messages_staff_sent ON messages (sent_at) WHERE staff_id IS NOT NULL;
