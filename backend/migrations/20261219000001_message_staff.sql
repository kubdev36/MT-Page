-- Who sent a reply (the signed-in staff member). NULL for customer messages, for replies made before this
-- migration, and for replies sent outside MTMPage (e.g. from the Zalo OA app, seen through webhooks).
-- Used by the assignment statistics and reports (how many conversations a person handled).
ALTER TABLE messages
    ADD COLUMN staff_id BIGINT REFERENCES staff (id) ON DELETE SET NULL;

-- Counts per person over a time range.
CREATE INDEX ix_messages_staff ON messages (staff_id, sent_at) WHERE staff_id IS NOT NULL;
