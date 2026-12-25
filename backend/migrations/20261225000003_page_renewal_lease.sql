-- A worker renewing a page's token takes it until then, instead of keeping the page's row locked while the
-- platform is asked. Another worker skips the page until it is renewed or this time has passed.
ALTER TABLE pages ADD COLUMN renewing_until timestamptz;
