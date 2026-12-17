-- "Received" and "seen" (ADR-020), by the platform's message id. Not on the message itself: a receipt can arrive before
-- the worker has recorded that id, and a reply can be several messages at Zalo.
CREATE TABLE message_receipts (
    channel_id          TEXT        NOT NULL,
    provider_message_id TEXT        NOT NULL,
    received_at         TIMESTAMPTZ,
    seen_at             TIMESTAMPTZ,
    PRIMARY KEY (channel_id, provider_message_id)
);

-- contracts::Receipts of a reply: set once every part of it was received / seen. What was seen was also received.
-- Part id '' = confirmed by an agent, id not known: left out.
CREATE FUNCTION message_receipts_of(channel TEXT, provider_id TEXT, parts TEXT[]) RETURNS JSONB LANGUAGE sql STABLE AS $$
    SELECT jsonb_build_object(
        'receivedAt', CASE WHEN count(COALESCE(r.received_at, r.seen_at)) = count(*) THEN max(COALESCE(r.received_at, r.seen_at)) END,
        'seenAt',     CASE WHEN count(r.seen_at) = count(*) THEN max(r.seen_at) END)
    FROM unnest(CASE WHEN cardinality($3) > 0 THEN $3 ELSE ARRAY[$2] END) AS p(id)
    LEFT JOIN message_receipts r ON r.channel_id = $1 AND r.provider_message_id = p.id
    WHERE p.id <> ''
$$;
