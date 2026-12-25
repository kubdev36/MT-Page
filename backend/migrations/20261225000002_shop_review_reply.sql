-- Which reply of ours ("Chưa rõ đã gửi") an ambiguous shop event looks like. An agent confirming that reply as sent
-- (`confirm_sent`) then takes the event as its echo, with the event's platform id, instead of the event being stored
-- later as a second copy of the reply. No foreign key: a message row is never deleted while its review is open.
ALTER TABLE shop_message_review ADD COLUMN suspected_reply_id bigint;
CREATE INDEX idx_shop_review_suspected ON shop_message_review(suspected_reply_id)
    WHERE resolved_at IS NULL AND suspected_reply_id IS NOT NULL;
