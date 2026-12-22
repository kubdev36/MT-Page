-- Báo cáo > Nhãn hội thoại and Lịch sử gắn gỡ nhãn.

-- The history is read by time, across conversations.
CREATE INDEX ix_label_events_at ON conversation_label_events (created_at);

-- Phân quyền: "Xem báo cáo nhãn hội thoại", given to the director's group. Others get it when ticked.
INSERT INTO permission_group_rights (group_id, "right")
SELECT g.id, 'report.labels' FROM permission_groups g WHERE g.kind = 'director'
ON CONFLICT DO NOTHING;
