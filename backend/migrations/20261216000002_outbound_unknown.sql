-- Replies through a platform without idempotency keys, such as Zalo (ADR-012): a request whose answer was lost
-- is never repeated blindly. The sender looks it up in the platform's history, and only a person may resend it.
--
-- delivery_status 'unknown': not found in the history either. Left only by an explicit choice of an agent.
ALTER TABLE messages DROP CONSTRAINT messages_delivery_status_check;
ALTER TABLE messages ADD CONSTRAINT messages_delivery_status_check
    CHECK (delivery_status IN ('sending', 'sent', 'failed', 'unknown')) NOT VALID;
ALTER TABLE messages VALIDATE CONSTRAINT messages_delivery_status_check;

ALTER TABLE messages
    -- Committed right before a request that may reach the customer, cleared once its outcome is known.
    -- Set on a claimable reply = the outcome is unknown: check, do not send.
    ADD COLUMN send_started_at   TIMESTAMPTZ,
    -- History lookups that answered "not there" since send_started_at.
    ADD COLUMN delivery_checks   INTEGER NOT NULL DEFAULT 0,
    -- Such a platform takes one image per message, so a reply can be several messages ("parts"): the platform ids
    -- of those the customer has, in order. '' = confirmed by an agent, id not known.
    ADD COLUMN provider_part_ids TEXT[] NOT NULL DEFAULT '{}';

-- Id of an agent's image at the platform, so that a retry does not upload it again.
ALTER TABLE media ADD COLUMN provider_attachment_id TEXT;
