-- Chọn các pages cần quản lý (as in Vpage): the pages (channels) MTMPage is connected to, and the ones each person
-- chose to work on. Which pages are connected still comes from the configuration (MOCK_CHANNELS): a configured
-- page gets its row the first time the list is read. Connecting a page from the app (Thêm kết nối) comes later.
CREATE TABLE pages (
    channel_id TEXT PRIMARY KEY,
    -- zalo_oa: Zalo Official Account; zalo_personal: a person's Zalo; facebook: a Facebook page.
    platform   TEXT NOT NULL CHECK (platform IN ('zalo_oa', 'zalo_personal', 'facebook')),
    name       TEXT NOT NULL,
    avatar_url TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- No row for a person: they have not chosen yet, and are asked to first.
CREATE TABLE staff_pages (
    staff_id   BIGINT NOT NULL REFERENCES staff(id) ON DELETE CASCADE,
    channel_id TEXT NOT NULL REFERENCES pages(channel_id) ON DELETE CASCADE,
    PRIMARY KEY (staff_id, channel_id)
);
