-- When the part left "Chưa rõ đã gửi" was sent: a shop event is taken as possibly its echo only near that time,
-- so a reply settled long ago does not hold every later message with the same words.
ALTER TABLE messages ADD COLUMN unsure_sent_at timestamptz;
