-- Webhooks of connected pages (ADR-030).
-- When the platform last sent an event for the page: a page that goes quiet shows in `mtm-api page list`.
ALTER TABLE pages ADD COLUMN last_event_at TIMESTAMPTZ;
-- When the worker last asked the platform for the customer's name (Zalo sends only ids). The name itself goes to
-- `customers.name` only while nobody gave one.
ALTER TABLE customers ADD COLUMN profile_checked_at TIMESTAMPTZ;
