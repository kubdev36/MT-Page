-- Phân quyền: the two built-in groups can now be given or refused rights too. Until now theirs were fixed in
-- code: 'director' all, 'agent' the five below. Managing staff stays with 'director' alone (not a stored right).
INSERT INTO permission_group_rights (group_id, "right")
SELECT g.id, r.r
FROM permission_groups g
CROSS JOIN (VALUES ('conversation.reply'), ('conversation.labels'), ('conversation.notes'),
                   ('settings.labels'), ('settings.quick')) AS r (r)
WHERE g.kind IN ('director', 'agent')
ON CONFLICT DO NOTHING;
