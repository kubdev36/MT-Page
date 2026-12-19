-- Chia hội thoại (conversation assignment), like Vpage's Cài đặt > Chia hội thoại.
-- Three modes: by staff ratio ('staff'), by team ratio ('team'), by hand ('manual'). Each mode has its own
-- configurations ("Cấu hình"); a configuration covers some pages (channels), and a page is in at most one
-- configuration of a mode (checked when saving).

-- One row: the switches of the page (see contracts::AssignmentSettings).
CREATE TABLE assignment_settings (
    id         BOOLEAN PRIMARY KEY DEFAULT true CHECK (id),
    settings   JSONB       NOT NULL DEFAULT '{}',
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
INSERT INTO assignment_settings DEFAULT VALUES;

CREATE TABLE assignment_configs (
    id               BIGSERIAL PRIMARY KEY,
    mode             TEXT        NOT NULL CHECK (mode IN ('staff', 'team', 'manual')),
    name             TEXT        NOT NULL CHECK (btrim(name) <> ''),
    position         INT         NOT NULL DEFAULT 0,
    channels         TEXT[]      NOT NULL DEFAULT '{}',
    -- "Cho phép nhân viên chuyển hội thoại cho nhân viên khác" and who may ("Chọn nhân viên chuyển/nhận hội thoại").
    transfer_enabled BOOLEAN     NOT NULL DEFAULT false,
    transfer_staff   BIGINT[]    NOT NULL DEFAULT '{}',
    created_at       TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- Staff of a configuration ('staff' and 'manual' modes). A row exists for those ticked in the list (member)
-- and for leaders, who need not be in the list.
CREATE TABLE assignment_members (
    config_id BIGINT      NOT NULL REFERENCES assignment_configs (id) ON DELETE CASCADE,
    staff_id  BIGINT      NOT NULL REFERENCES staff (id) ON DELETE CASCADE,
    position  INT         NOT NULL,
    member    BOOLEAN     NOT NULL DEFAULT true,
    -- 'staff': Trưởng nhóm (sees and assigns every conversation of the configuration).
    -- 'manual': "Được phép chia hội thoại" (same powers).
    leader    BOOLEAN     NOT NULL DEFAULT false,
    -- Tỷ lệ tin nhắn. NULL or 0 = receives nothing.
    ratio     INT CHECK (ratio IS NULL OR ratio BETWEEN 0 AND 1000),
    -- The lock icon: no new conversations, keeps the ones it has.
    paused    BOOLEAN     NOT NULL DEFAULT false,
    -- Ngày cài đặt: shares are counted from here (or from the start of the day, whichever is later).
    since     TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (config_id, staff_id)
);
CREATE INDEX ix_assignment_members_staff ON assignment_members (staff_id);

-- 'team' mode: conversations go to a team by ratio; every member of the team sees them.
CREATE TABLE assignment_teams (
    id        BIGSERIAL PRIMARY KEY,
    config_id BIGINT NOT NULL REFERENCES assignment_configs (id) ON DELETE CASCADE,
    name      TEXT   NOT NULL CHECK (btrim(name) <> ''),
    ratio     INT CHECK (ratio IS NULL OR ratio BETWEEN 0 AND 1000),
    position  INT    NOT NULL DEFAULT 0
);

CREATE TABLE assignment_team_members (
    team_id  BIGINT  NOT NULL REFERENCES assignment_teams (id) ON DELETE CASCADE,
    staff_id BIGINT  NOT NULL REFERENCES staff (id) ON DELETE CASCADE,
    leader   BOOLEAN NOT NULL DEFAULT false,
    PRIMARY KEY (team_id, staff_id)
);
CREATE INDEX ix_assignment_team_members_staff ON assignment_team_members (staff_id);

-- Who has the conversation. +1 on assignment_version at every change: a change based on an older
-- version is refused (two managers, or a manager and the automatic split, at the same moment).
ALTER TABLE conversations
    ADD COLUMN assignee_id        BIGINT REFERENCES staff (id) ON DELETE SET NULL,
    ADD COLUMN team_id            BIGINT REFERENCES assignment_teams (id) ON DELETE SET NULL,
    ADD COLUMN assigned_at        TIMESTAMPTZ,
    ADD COLUMN assignment_version INT NOT NULL DEFAULT 0;
CREATE INDEX ix_conversations_assignee ON conversations (assignee_id) WHERE assignee_id IS NOT NULL;
CREATE INDEX ix_conversations_team ON conversations (team_id) WHERE team_id IS NOT NULL;
-- The waiting list of the automatic split.
CREATE INDEX ix_conversations_unassigned ON conversations (channel_id, last_message_at)
    WHERE assignee_id IS NULL AND team_id IS NULL;

-- History, and the counts the ratios are kept by.
CREATE TABLE assignment_events (
    id              BIGSERIAL PRIMARY KEY,
    conversation_id BIGINT      NOT NULL REFERENCES conversations (id) ON DELETE CASCADE,
    from_staff      BIGINT REFERENCES staff (id) ON DELETE SET NULL,
    to_staff        BIGINT REFERENCES staff (id) ON DELETE SET NULL,
    from_team       BIGINT REFERENCES assignment_teams (id) ON DELETE SET NULL,
    to_team         BIGINT REFERENCES assignment_teams (id) ON DELETE SET NULL,
    -- NULL = the automatic split.
    by_staff        BIGINT REFERENCES staff (id) ON DELETE SET NULL,
    -- auto: by ratio; returning: back to the one who had the customer; reclaim: not answered in time, given to
    -- someone else; return: not answered in time, back to the waiting list; manual: by a manager;
    -- transfer: by the one who had it.
    reason          TEXT        NOT NULL CHECK (reason IN ('auto', 'returning', 'reclaim', 'return', 'manual', 'transfer')),
    config_id       BIGINT REFERENCES assignment_configs (id) ON DELETE SET NULL,
    at              TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX ix_assignment_events_conversation ON assignment_events (conversation_id, id DESC);
CREATE INDEX ix_assignment_events_share ON assignment_events (config_id, at) WHERE config_id IS NOT NULL;

-- Presence. online_until: pushed forward by the open inbox every few seconds; active_at: last time the person
-- used it. receiving: "Bắt đầu nhận hội thoại" / "Ngừng nhận hội thoại".
ALTER TABLE staff
    ADD COLUMN receiving    BOOLEAN NOT NULL DEFAULT false,
    ADD COLUMN online_until TIMESTAMPTZ,
    ADD COLUMN active_at    TIMESTAMPTZ;

-- New rights (Phân quyền), given to the director group.
INSERT INTO permission_group_rights (group_id, "right")
SELECT g.id, r.r
FROM permission_groups g
CROSS JOIN (VALUES ('conversation.all'), ('conversation.assign'), ('settings.assignment')) AS r (r)
WHERE g.kind = 'director'
ON CONFLICT DO NOTHING;
