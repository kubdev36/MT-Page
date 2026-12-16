-- Locations sent by customers (ADR-015): coordinates in `messages.attachments`, nothing to download, so no `media` row.
-- Conversation list preview. Same rule as contracts::message_preview and the web UI.
CREATE OR REPLACE FUNCTION message_preview(content TEXT, attachments JSONB) RETURNS TEXT LANGUAGE sql IMMUTABLE AS $$
    SELECT CASE WHEN content = '' AND attachments <> '[]'
                THEN CASE attachments -> 0 ->> 'type'
                          WHEN 'file' THEN '[File] ' || COALESCE(attachments -> 0 ->> 'name', '')
                          WHEN 'sticker' THEN '[Sticker]'
                          WHEN 'location' THEN '[Vị trí]'
                          ELSE '[Hình ảnh]' END
                ELSE content END
$$;
