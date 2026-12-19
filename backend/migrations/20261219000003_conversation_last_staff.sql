-- The staff member who sent the latest reply, kept on the conversation for the list (avatar at the right).
ALTER TABLE conversations ADD COLUMN last_staff_id BIGINT REFERENCES staff (id) ON DELETE SET NULL;

UPDATE conversations c SET last_staff_id = x.staff_id
FROM (SELECT DISTINCT ON (conversation_id) conversation_id, staff_id
      FROM messages WHERE staff_id IS NOT NULL
      ORDER BY conversation_id, sent_at DESC, id DESC) x
WHERE c.id = x.conversation_id;
