-- Báo cáo nhân viên > Tương tác theo nhân viên. Its index is in the next migration (built CONCURRENTLY).

-- Phân quyền: "Xem báo cáo nhân viên", given to the director's group. Others get it when ticked.
INSERT INTO permission_group_rights (group_id, "right")
SELECT g.id, 'report.staff' FROM permission_groups g WHERE g.kind = 'director'
ON CONFLICT DO NOTHING;
