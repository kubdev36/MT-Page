-- Phân quyền page (as in Vpage): which connected pages each person may work on. A director (group kind 'director')
-- always has every page. Everyone else has every page while all_pages is set (so the accounts there were keep what
-- they had), otherwise only the pages listed in staff_page_access. Every request checks it: the conversations, the
-- reports and the socket of a page the person may not work on are refused, not only hidden.
ALTER TABLE staff ADD COLUMN all_pages BOOLEAN NOT NULL DEFAULT true;

CREATE TABLE staff_page_access (
    staff_id   BIGINT NOT NULL REFERENCES staff(id) ON DELETE CASCADE,
    channel_id TEXT NOT NULL REFERENCES pages(channel_id) ON DELETE CASCADE,
    PRIMARY KEY (staff_id, channel_id)
);
