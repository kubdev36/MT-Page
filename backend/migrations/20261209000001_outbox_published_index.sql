-- no-transaction
-- Outbox cleanup (ADR-008) deletes published events oldest first. Without this index every cleanup
-- batch would scan the whole table (920 MB after one day of tests).
-- Partial: unpublished rows are never deleted and already have idx_outbox_unpublished.
-- CONCURRENTLY: no write lock on outbox_events while the index builds on a live system.
CREATE INDEX CONCURRENTLY IF NOT EXISTS idx_outbox_published_at
    ON outbox_events (published_at) WHERE published_at IS NOT NULL;
