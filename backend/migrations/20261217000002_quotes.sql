-- Quotes (ADR-019): the platform's id of the message this one answers, as the customer's webhook or our send names it.
ALTER TABLE messages ADD COLUMN quoted_id TEXT;

-- contracts::Quote. Looked up when read, not stored: a quoted message may be committed after the one that quotes it.
-- A reply of several parts has one id per part at Zalo.
CREATE FUNCTION message_quote(conversation BIGINT, quoted TEXT) RETURNS JSONB LANGUAGE sql STABLE AS $$
    SELECT CASE WHEN $2 IS NOT NULL THEN jsonb_build_object('id', $2, 'message', (
        SELECT jsonb_build_object('id', q.id, 'messageKey', q.channel_id || ':' || q.external_message_id,
                                  'direction', q.direction, 'content', left(q.content, 300),
                                  'attachments', q.attachments)
        FROM messages q
        WHERE q.conversation_id = $1
          AND ((q.direction = 'inbound' AND q.external_message_id = $2)
               OR q.provider_message_id = $2 OR $2 = ANY (q.provider_part_ids))
        LIMIT 1
    )) END
$$;
