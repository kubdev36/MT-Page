-- Renewing the access tokens of connected pages (ADR-030): a Zalo access token lasts about 25 hours, its refresh token
-- about 3 months and once. `refresh_at`: when the worker renews the page's token next; NULL = it cannot (no refresh
-- token, or the platform refused it).
ALTER TABLE pages ADD COLUMN refresh_at TIMESTAMPTZ;
CREATE INDEX idx_pages_refresh_at ON pages (refresh_at) WHERE refresh_at IS NOT NULL;
