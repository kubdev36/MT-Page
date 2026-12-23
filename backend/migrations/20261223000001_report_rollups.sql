-- Báo cáo nhân viên and Chia hội thoại read numbers kept up to date as messages are written, instead of reading
-- every message of the range on each request (a year of messages took minutes). Triggers, so that every way a
-- message is written (ingest, batch ingest, replies, tests, imports) keeps them right.
--
-- Writes wait while this runs, so that nothing written meanwhile is missed by the backfill below.
LOCK TABLE conversations, messages IN SHARE MODE;

-------------------------------------------------------------------------------------------------------------------
-- Conversations: the direction of the last message (Đang xử lý) and the first customer message (Khách mới).

ALTER TABLE conversations
    ADD COLUMN last_message_direction TEXT,
    ADD COLUMN first_inbound_at TIMESTAMPTZ;

UPDATE conversations c SET last_message_direction = m.direction FROM messages m WHERE m.id = c.last_message_id;
UPDATE conversations c SET first_inbound_at = f.at
FROM (SELECT conversation_id, min(sent_at) AS at FROM messages WHERE direction = 'inbound' GROUP BY 1) f
WHERE c.id = f.conversation_id;

CREATE FUNCTION conversation_last_direction() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    NEW.last_message_direction := (SELECT m.direction FROM messages m WHERE m.id = NEW.last_message_id);
    RETURN NEW;
END $$;

CREATE TRIGGER tg_conversations_last_direction_insert BEFORE INSERT ON conversations
    FOR EACH ROW WHEN (NEW.last_message_id IS NOT NULL) EXECUTE FUNCTION conversation_last_direction();
CREATE TRIGGER tg_conversations_last_direction_update BEFORE UPDATE OF last_message_id ON conversations
    FOR EACH ROW WHEN (NEW.last_message_id IS DISTINCT FROM OLD.last_message_id)
    EXECUTE FUNCTION conversation_last_direction();

-- Updates (and locks) the conversation only for its first customer message, or an earlier one arriving late. The
-- writers lock the conversation before the message anyway.
CREATE FUNCTION message_first_inbound() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    UPDATE conversations SET first_inbound_at = NEW.sent_at
    WHERE id = NEW.conversation_id AND (first_inbound_at IS NULL OR first_inbound_at > NEW.sent_at);
    RETURN NULL;
END $$;

CREATE TRIGGER tg_messages_first_inbound AFTER INSERT ON messages
    FOR EACH ROW WHEN (NEW.direction = 'inbound') EXECUTE FUNCTION message_first_inbound();

-------------------------------------------------------------------------------------------------------------------
-- Báo cáo nhân viên: per Vietnam day, person and conversation, what they sent and how long the customer waited.
--
-- A message counts if a person sent it and it did not fail. It is an answer when the message before it, failed
-- ones left out, is the customer's; the customer waited from their first message since our last one. Messages go
-- in their order, (sent_at, id): a customer message of the same second, stored before our reply, was answered by
-- it. The wait of each counted answer is kept in message_reply_waits (not a column of messages: filling one for a
-- year of messages rewrote millions of rows and every index of them), so that a later change knows what to take
-- back.

CREATE TABLE message_reply_waits (
    message_id BIGINT PRIMARY KEY,
    secs       DOUBLE PRECISION NOT NULL
);

CREATE TABLE staff_report_daily (
    day             DATE NOT NULL,
    staff_id        BIGINT NOT NULL,
    conversation_id BIGINT NOT NULL,
    messages        INTEGER NOT NULL,
    -- Of them, answers to the customer, and the seconds the customer waited for those.
    replies         INTEGER NOT NULL,
    wait_secs       DOUBLE PRECISION NOT NULL,
    PRIMARY KEY (day, staff_id, conversation_id)
);

-- The wait a message of ours at (p_at, p_id) answered, or NULL if it answered nothing.
CREATE FUNCTION staff_reply_wait(p_conv BIGINT, p_at TIMESTAMPTZ, p_id BIGINT) RETURNS DOUBLE PRECISION
LANGUAGE plpgsql AS $$
DECLARE
    prev TEXT;
    o_at TIMESTAMPTZ;
    o_id BIGINT;
    first_in TIMESTAMPTZ;
BEGIN
    SELECT p.direction INTO prev FROM messages p
    WHERE p.conversation_id = p_conv AND (p.sent_at, p.id) < (p_at, p_id) AND p.delivery_status IS DISTINCT FROM 'failed'
    ORDER BY p.sent_at DESC, p.id DESC LIMIT 1;
    IF prev IS DISTINCT FROM 'inbound' THEN
        RETURN NULL;
    END IF;
    SELECT o.sent_at, o.id INTO o_at, o_id FROM messages o
    WHERE o.conversation_id = p_conv AND o.direction = 'outbound' AND o.delivery_status <> 'failed'
      AND (o.sent_at, o.id) < (p_at, p_id)
    ORDER BY o.sent_at DESC, o.id DESC LIMIT 1;
    IF o_at IS NULL THEN
        SELECT min(i.sent_at) INTO first_in FROM messages i
        WHERE i.conversation_id = p_conv AND i.direction = 'inbound' AND (i.sent_at, i.id) < (p_at, p_id);
    ELSE
        SELECT min(i.sent_at) INTO first_in FROM messages i
        WHERE i.conversation_id = p_conv AND i.direction = 'inbound' AND (i.sent_at, i.id) < (p_at, p_id)
          AND (i.sent_at, i.id) > (o_at, o_id);
    END IF;
    RETURN GREATEST(EXTRACT(EPOCH FROM p_at - first_in), 0)::float8;
END $$;

CREATE FUNCTION staff_report_add(p_staff BIGINT, p_conv BIGINT, p_at TIMESTAMPTZ,
                                 p_messages INTEGER, p_replies INTEGER, p_secs DOUBLE PRECISION)
RETURNS void LANGUAGE plpgsql AS $$
DECLARE
    d DATE := (p_at AT TIME ZONE 'Asia/Ho_Chi_Minh')::date;
BEGIN
    IF p_messages = 0 AND p_replies = 0 AND p_secs = 0 THEN
        RETURN;
    END IF;
    INSERT INTO staff_report_daily AS r (day, staff_id, conversation_id, messages, replies, wait_secs)
    VALUES (d, p_staff, p_conv, p_messages, p_replies, p_secs)
    ON CONFLICT (day, staff_id, conversation_id) DO UPDATE
        SET messages = r.messages + EXCLUDED.messages,
            replies = r.replies + EXCLUDED.replies,
            wait_secs = r.wait_secs + EXCLUDED.wait_secs;
    IF p_messages < 0 THEN
        DELETE FROM staff_report_daily
        WHERE day = d AND staff_id = p_staff AND conversation_id = p_conv AND messages <= 0 AND replies <= 0;
    END IF;
END $$;

-- Keeps `w` as the wait of message `p_id` (NULL: none) and moves the day's numbers by the difference. Every change
-- goes through here, so the numbers stay the sum of the kept waits whatever order the triggers of one statement run.
CREATE FUNCTION staff_report_set_wait(p_id BIGINT, p_staff BIGINT, p_conv BIGINT, p_at TIMESTAMPTZ,
                                      p_messages INTEGER, w DOUBLE PRECISION)
RETURNS void LANGUAGE plpgsql AS $$
DECLARE
    kept DOUBLE PRECISION;
BEGIN
    IF w IS NULL THEN
        DELETE FROM message_reply_waits WHERE message_id = p_id RETURNING secs INTO kept;
    ELSE
        SELECT secs INTO kept FROM message_reply_waits WHERE message_id = p_id;
        INSERT INTO message_reply_waits (message_id, secs) VALUES (p_id, w)
        ON CONFLICT (message_id) DO UPDATE SET secs = EXCLUDED.secs;
    END IF;
    PERFORM staff_report_add(p_staff, p_conv, p_at, p_messages,
                             (w IS NOT NULL)::int - (kept IS NOT NULL)::int, COALESCE(w, 0) - COALESCE(kept, 0));
END $$;

-- A message of the conversation at (p_at, p_id) came, went, failed or was sent again: the waits after it may change,
-- up to our next message that went out (the ones after that do not look further back).
CREATE FUNCTION staff_report_refresh(p_conv BIGINT, p_at TIMESTAMPTZ, p_id BIGINT) RETURNS void
LANGUAGE plpgsql AS $$
DECLARE
    r RECORD;
BEGIN
    FOR r IN SELECT m.id, m.staff_id, m.direction, m.delivery_status, m.sent_at
             FROM messages m
             WHERE m.conversation_id = p_conv AND (m.sent_at, m.id) > (p_at, p_id)
             ORDER BY m.sent_at, m.id
    LOOP
        IF r.staff_id IS NOT NULL AND r.direction = 'outbound' AND r.delivery_status <> 'failed' THEN
            PERFORM staff_report_set_wait(r.id, r.staff_id, p_conv, r.sent_at, 0,
                                          staff_reply_wait(p_conv, r.sent_at, r.id));
        END IF;
        EXIT WHEN r.direction = 'outbound' AND r.delivery_status <> 'failed';
    END LOOP;
END $$;

-- Backfill, before the triggers exist: staff_reply_wait for every counted message, in one pass over each
-- conversation. With failed messages left out, `run` is the number of our messages before a message, so a reply and
-- the customer messages it answers share one.
SET LOCAL work_mem = '256MB';
INSERT INTO message_reply_waits (message_id, secs)
SELECT id, GREATEST(EXTRACT(EPOCH FROM sent_at - first_in), 0)::float8
FROM (
    SELECT id, sent_at, staff_id, direction, prev,
           min(sent_at) FILTER (WHERE direction = 'inbound') OVER (PARTITION BY conversation_id, run) AS first_in
    FROM (
        SELECT id, conversation_id, sent_at, direction, staff_id,
               lag(direction) OVER w AS prev,
               count(*) FILTER (WHERE direction = 'outbound')
                   OVER (w ROWS BETWEEN UNBOUNDED PRECEDING AND 1 PRECEDING) AS run
        FROM messages
        WHERE delivery_status IS DISTINCT FROM 'failed'
        WINDOW w AS (PARTITION BY conversation_id ORDER BY sent_at, id)
    ) s
) r
WHERE staff_id IS NOT NULL AND direction = 'outbound' AND prev = 'inbound';

INSERT INTO staff_report_daily (day, staff_id, conversation_id, messages, replies, wait_secs)
SELECT (m.sent_at AT TIME ZONE 'Asia/Ho_Chi_Minh')::date, m.staff_id, m.conversation_id,
       count(*), count(w.secs), COALESCE(sum(w.secs), 0)
FROM messages m LEFT JOIN message_reply_waits w ON w.message_id = m.id
WHERE m.staff_id IS NOT NULL AND m.direction = 'outbound' AND m.delivery_status <> 'failed'
GROUP BY 1, 2, 3;

CREATE FUNCTION messages_staff_report() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    -- Take the message as it was out, put it as it is in, then the answers after either place.
    IF TG_OP <> 'INSERT' THEN
        IF OLD.staff_id IS NOT NULL AND OLD.direction = 'outbound' AND OLD.delivery_status <> 'failed' THEN
            PERFORM staff_report_set_wait(OLD.id, OLD.staff_id, OLD.conversation_id, OLD.sent_at, -1, NULL);
        END IF;
    END IF;
    IF TG_OP <> 'DELETE' THEN
        IF NEW.staff_id IS NOT NULL AND NEW.direction = 'outbound' AND NEW.delivery_status <> 'failed' THEN
            PERFORM staff_report_set_wait(NEW.id, NEW.staff_id, NEW.conversation_id, NEW.sent_at, 1,
                                          staff_reply_wait(NEW.conversation_id, NEW.sent_at, NEW.id));
        END IF;
    END IF;
    IF TG_OP <> 'INSERT' THEN
        PERFORM staff_report_refresh(OLD.conversation_id, OLD.sent_at, OLD.id);
    END IF;
    IF TG_OP = 'INSERT' THEN
        PERFORM staff_report_refresh(NEW.conversation_id, NEW.sent_at, NEW.id);
    ELSIF TG_OP = 'UPDATE' THEN
        IF (NEW.conversation_id, NEW.sent_at) IS DISTINCT FROM (OLD.conversation_id, OLD.sent_at) THEN
            PERFORM staff_report_refresh(NEW.conversation_id, NEW.sent_at, NEW.id);
        END IF;
    END IF;
    RETURN NULL;
END $$;

-- What a change must touch to matter: who sent it, failed or not, when, where. Delivery going from sending to
-- sent does not fire it.
CREATE TRIGGER tg_messages_staff_report_insert AFTER INSERT ON messages
    FOR EACH ROW EXECUTE FUNCTION messages_staff_report();
CREATE TRIGGER tg_messages_staff_report_update
    AFTER UPDATE OF staff_id, direction, delivery_status, sent_at, conversation_id ON messages
    FOR EACH ROW WHEN ((OLD.staff_id, OLD.direction, OLD.delivery_status = 'failed', OLD.sent_at, OLD.conversation_id)
                       IS DISTINCT FROM
                       (NEW.staff_id, NEW.direction, NEW.delivery_status = 'failed', NEW.sent_at, NEW.conversation_id))
    EXECUTE FUNCTION messages_staff_report();
CREATE TRIGGER tg_messages_staff_report_delete AFTER DELETE ON messages
    FOR EACH ROW EXECUTE FUNCTION messages_staff_report();
