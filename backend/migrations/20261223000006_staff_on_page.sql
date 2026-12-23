-- Phân quyền page and Chia hội thoại: may this person work on this page? The same rule as the session
-- (database::staff::session): a director, or all_pages, has every page; otherwise only those in staff_page_access.
-- The split gives a page's conversations only to those who may work on it, takes them back from someone whose page
-- was taken away, and a conversation cannot be given by hand to someone who may not open it.
CREATE FUNCTION staff_on_page(p_staff BIGINT, p_channel TEXT) RETURNS BOOLEAN
LANGUAGE sql STABLE AS $$
    SELECT EXISTS (
        SELECT 1 FROM staff s JOIN permission_groups g ON g.id = s.group_id
        WHERE s.id = p_staff AND (g.kind = 'director' OR s.all_pages)
    ) OR EXISTS (
        SELECT 1 FROM staff_page_access a WHERE a.staff_id = p_staff AND a.channel_id = p_channel
    )
$$;

-- 'page': the split took it back because its page was taken away from the one who held it.
ALTER TABLE assignment_events DROP CONSTRAINT assignment_events_reason_check;
ALTER TABLE assignment_events ADD CONSTRAINT assignment_events_reason_check
    CHECK (reason IN ('auto', 'returning', 'reclaim', 'return', 'manual', 'transfer', 'page'));
