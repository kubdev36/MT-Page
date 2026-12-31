-- When the platform refused the page's refresh token. The access token it has may still work for hours, so a
-- reply that goes out must not mark the page `active` again: it stays "Cần kết nối lại" until it is connected
-- again. Cleared by a new connection.
ALTER TABLE pages ADD COLUMN refresh_refused_at timestamptz;
