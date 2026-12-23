-- Cài đặt > Lịch sử đăng nhập/đăng xuất: login_events, read by time, with the browser of each.

-- The browser's User-Agent (cut to 300 characters, as in staff_sessions). NULL for the events before this.
ALTER TABLE login_events ADD COLUMN user_agent TEXT;

-- The list, newest first, in a range of days. A small table (90 days of logins), so not built CONCURRENTLY.
CREATE INDEX ix_login_events_created ON login_events (created_at DESC, id DESC);

-- Phân quyền: "Xem lịch sử đăng nhập/đăng xuất", given to the director's group. Others get it when ticked.
INSERT INTO permission_group_rights (group_id, "right")
SELECT g.id, 'settings.login_history' FROM permission_groups g WHERE g.kind = 'director'
ON CONFLICT DO NOTHING;
