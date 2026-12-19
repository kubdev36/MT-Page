-- Cài đặt > Nhân viên > Nhóm quyền. Every account is in one group. The two built-in groups of Vpage cannot be
-- renamed, stopped or deleted: kind 'director' manages staff, kind 'agent' is "Nhân viên trực page". A group the
-- director makes (kind 'custom') has the rights of 'agent' until the Phân quyền tab gives it more.
CREATE TABLE permission_groups (
    id BIGSERIAL PRIMARY KEY,
    name TEXT NOT NULL CHECK (length(btrim(name)) BETWEEN 1 AND 50),
    kind TEXT NOT NULL DEFAULT 'custom' CHECK (kind IN ('director', 'agent', 'custom')),
    -- A stopped group ("Ngừng hoạt động") cannot be given to anyone; those already in it stay.
    active BOOLEAN NOT NULL DEFAULT true,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    CHECK (kind = 'custom' OR active)
);
CREATE UNIQUE INDEX uq_permission_groups_name ON permission_groups (lower(btrim(name)));
CREATE UNIQUE INDEX uq_permission_groups_builtin ON permission_groups (kind) WHERE kind <> 'custom';

INSERT INTO permission_groups (name, kind) VALUES ('Giám đốc', 'director'), ('Nhân viên trực page', 'agent');

ALTER TABLE staff ADD COLUMN group_id BIGINT REFERENCES permission_groups (id);
UPDATE staff SET group_id = (SELECT g.id FROM permission_groups g WHERE g.kind = staff.role);
ALTER TABLE staff ALTER COLUMN group_id SET NOT NULL;
ALTER TABLE staff DROP COLUMN role;
CREATE INDEX ix_staff_group ON staff (group_id);
