-- Stickers sent by customers (ADR-014). The bytes are handled like those of images.
ALTER TABLE media
    DROP CONSTRAINT media_kind_check,
    ADD CONSTRAINT media_kind_check CHECK (kind IN ('image', 'file', 'sticker'));

-- Conversation list preview. Same rule as contracts::message_preview and the web UI.
CREATE OR REPLACE FUNCTION message_preview(content TEXT, attachments JSONB) RETURNS TEXT LANGUAGE sql IMMUTABLE AS $$
    SELECT CASE WHEN content = '' AND attachments <> '[]'
                THEN CASE attachments -> 0 ->> 'type'
                          WHEN 'file' THEN '[File] ' || COALESCE(attachments -> 0 ->> 'name', '')
                          WHEN 'sticker' THEN '[Sticker]'
                          ELSE '[Hình ảnh]' END
                ELSE content END
$$;
