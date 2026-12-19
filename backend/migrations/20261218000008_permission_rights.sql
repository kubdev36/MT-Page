-- Cài đặt > Nhân viên > Phân quyền: the rights of the groups the director makes. The two built-in groups have
-- fixed rights in code (database::staff::rights_of): 'director' has all, 'agent' has AGENT_RIGHTS.
CREATE TABLE permission_group_rights (
    group_id BIGINT NOT NULL REFERENCES permission_groups (id) ON DELETE CASCADE,
    "right" TEXT NOT NULL,
    PRIMARY KEY (group_id, "right")
);

-- Groups made before this: what "Nhân viên trực page" has, as a new group gets.
INSERT INTO permission_group_rights (group_id, "right")
SELECT g.id, r.r
FROM permission_groups g
CROSS JOIN (VALUES ('conversation.reply'), ('conversation.labels'), ('conversation.notes'),
                   ('settings.labels'), ('settings.quick')) AS r (r)
WHERE g.kind = 'custom';
