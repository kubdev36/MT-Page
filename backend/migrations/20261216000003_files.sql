-- Files in messages, next to images (ADR-013). The bytes are handled like those of images.
ALTER TABLE media
    ADD COLUMN kind TEXT NOT NULL DEFAULT 'image' CHECK (kind IN ('image', 'file')),
    -- Name to show and to download a file under, already cleaned. NULL for images.
    ADD COLUMN name TEXT,
    ADD CONSTRAINT ck_media_file CHECK (kind <> 'file' OR name IS NOT NULL);

-- Conversation list preview. Same rule as contracts::message_preview and the web UI.
CREATE FUNCTION message_preview(content TEXT, attachments JSONB) RETURNS TEXT LANGUAGE sql IMMUTABLE AS $$
    SELECT CASE WHEN content = '' AND attachments <> '[]'
                THEN CASE WHEN attachments -> 0 ->> 'type' = 'file'
                          THEN '[File] ' || COALESCE(attachments -> 0 ->> 'name', '')
                          ELSE '[Hình ảnh]' END
                ELSE content END
$$;

-- Messages Zalo needs for one reply: one per attachment. The text goes with the first one, except that a file
-- cannot carry a text: then the text is a message of its own. Same rule as `next_part` in the worker.
CREATE FUNCTION reply_part_count(content TEXT, attachments JSONB) RETURNS INTEGER LANGUAGE sql IMMUTABLE AS $$
    SELECT GREATEST(1, jsonb_array_length(attachments)
                       + CASE WHEN content <> '' AND attachments -> 0 ->> 'type' = 'file' THEN 1 ELSE 0 END)
$$;
