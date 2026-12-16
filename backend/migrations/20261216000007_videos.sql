-- Videos sent by customers (ADR-017): one `media` row for the video, one of kind 'image' for its poster.
ALTER TABLE media
    DROP CONSTRAINT media_kind_check,
    ADD CONSTRAINT media_kind_check CHECK (kind IN ('image', 'file', 'sticker', 'link', 'video'));

-- Conversation list preview. Same rule as contracts::message_preview and the web UI.
CREATE OR REPLACE FUNCTION message_preview(content TEXT, attachments JSONB) RETURNS TEXT LANGUAGE sql IMMUTABLE AS $$
    SELECT CASE WHEN content = '' AND attachments <> '[]'
                THEN CASE attachments -> 0 ->> 'type'
                          WHEN 'file' THEN '[File] ' || COALESCE(attachments -> 0 ->> 'name', '')
                          WHEN 'sticker' THEN '[Sticker]'
                          WHEN 'location' THEN '[Vị trí]'
                          WHEN 'video' THEN '[Video]'
                          WHEN 'link' THEN '[Liên kết] ' || COALESCE(attachments -> 0 -> 'link' ->> 'description',
                                                                     attachments -> 0 -> 'link' ->> 'url', '')
                          ELSE '[Hình ảnh]' END
                ELSE content END
$$;
