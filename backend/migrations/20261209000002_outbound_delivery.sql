-- Outbound replies (ADR-009). An agent reply is a `messages` row with direction = 'outbound'; the row
-- itself is the durable send queue (transactional outbox pattern), so "message stored" and "send
-- scheduled" are one commit and can never disagree.
--
-- delivery_status: NULL for inbound; for outbound only moves sending -> sent | failed
--                  (failed -> sending again only by an explicit manual retry).
-- delivery_version: +1 on every delivery change; the UI keeps the highest version it has seen,
--                  so events arriving out of order never move the status backwards.
ALTER TABLE messages
    ADD COLUMN delivery_status     TEXT CHECK (delivery_status IN ('sending', 'sent', 'failed')),
    ADD COLUMN delivery_attempts   INTEGER NOT NULL DEFAULT 0,
    ADD COLUMN delivery_version    INTEGER NOT NULL DEFAULT 0,
    ADD COLUMN next_attempt_at     TIMESTAMPTZ,
    ADD COLUMN claimed_by          TEXT,
    ADD COLUMN claimed_at          TIMESTAMPTZ,
    ADD COLUMN delivered_at        TIMESTAMPTZ,
    ADD COLUMN provider_message_id TEXT,
    ADD COLUMN delivery_error      TEXT;

-- Every outbound row has a delivery status, no inbound row has one.
-- NOT VALID + VALIDATE: the check of existing rows does not block writes on a large live table.
ALTER TABLE messages ADD CONSTRAINT ck_messages_delivery_outbound
    CHECK ((direction = 'outbound') = (delivery_status IS NOT NULL)) NOT VALID;
ALTER TABLE messages VALIDATE CONSTRAINT ck_messages_delivery_outbound;

-- The sender only ever looks at messages still being sent: the oldest one of each conversation.
CREATE INDEX idx_messages_outbound_sending ON messages (conversation_id, sent_at, id)
    WHERE delivery_status = 'sending';
