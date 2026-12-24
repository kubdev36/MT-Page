-- Pages connected for real (ADR-030), beside the ones of the configuration (MOCK_CHANNELS).
-- source 'config': listed while MOCK_CHANNELS names it, as before; every existing row is one.
-- source 'connected': connected from the app, with the platform's id of the page and its credentials.
ALTER TABLE pages
    ADD COLUMN source TEXT NOT NULL DEFAULT 'config' CHECK (source IN ('config', 'connected')),
    -- The platform's id of the page (a Zalo OA id, a Facebook page id).
    ADD COLUMN external_id TEXT,
    -- active; token_invalid: the platform refuses our token; webhook_lost: it stopped sending us events;
    -- disconnected: taken off by a person, kept for the conversations it had.
    ADD COLUMN status TEXT NOT NULL DEFAULT 'active'
        CHECK (status IN ('active', 'token_invalid', 'webhook_lost', 'disconnected')),
    -- What the platform said when the status last changed, for the person who fixes it.
    ADD COLUMN status_detail TEXT,
    ADD COLUMN status_checked_at TIMESTAMPTZ,
    -- Tokens, sealed with CHANNEL_SECRET_KEY (common::secrets): never readable from the database alone.
    ADD COLUMN credentials BYTEA,
    ADD COLUMN credentials_expires_at TIMESTAMPTZ,
    ADD CONSTRAINT ck_pages_connected CHECK (source = 'config' OR external_id IS NOT NULL);

-- One row per page of a platform, however many times it is connected again.
CREATE UNIQUE INDEX uq_pages_external ON pages (platform, external_id) WHERE external_id IS NOT NULL;
