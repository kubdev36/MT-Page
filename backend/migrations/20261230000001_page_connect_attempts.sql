-- Connecting a page from the app (ADR-030): a director opens the platform's consent page, the platform sends the
-- browser back with a code. One row per opening, until the code comes back or 10 minutes have passed (a Zalo code
-- lives 10 minutes). `state` goes to the platform and comes back with the code: it says which opening the code is
-- of, so a code is used only by the director who asked for it.
CREATE TABLE page_connect_attempts (
    state      TEXT PRIMARY KEY,
    platform   TEXT NOT NULL CHECK (platform IN ('zalo_oa', 'facebook')),
    staff_id   BIGINT NOT NULL REFERENCES staff(id) ON DELETE CASCADE,
    -- PKCE (Zalo): the platform gives the token only with the verifier of the challenge it was shown.
    verifier   TEXT NOT NULL,
    -- Connecting this page again; NULL: a new page, or whichever the person chooses on the platform.
    channel_id TEXT REFERENCES pages(channel_id) ON DELETE CASCADE,
    expires_at TIMESTAMPTZ NOT NULL
);
CREATE INDEX idx_page_connect_attempts_expires ON page_connect_attempts (expires_at);
