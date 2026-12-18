-- "Ưu tiên gửi" of a quick message (ADR-026): false = pictures first with the text (as a reply is sent),
-- true = the text alone first, then the pictures and files.
ALTER TABLE quick_messages ADD COLUMN text_first BOOLEAN NOT NULL DEFAULT FALSE;
