-- Chia theo ca (like Vpage's 4th mode, Cài đặt > Chia hội thoại > Chia theo ca): a configuration has its list of
-- staff, as in Chia theo nhân viên, and its shifts ("Ca làm việc"): a name, the days of the week, the hours and the
-- staff in the shift. Conversations go only to staff in a shift now (and online). When a shift ends, the
-- conversations someone holds stay with them, unless "Chuyển hội thoại cho nhân viên khác nếu..." moves them.

ALTER TABLE assignment_configs DROP CONSTRAINT assignment_configs_mode_check;
ALTER TABLE assignment_configs ADD CONSTRAINT assignment_configs_mode_check
    CHECK (mode IN ('staff', 'team', 'shift', 'manual'));

-- Days someone of the list does not work ('shift' mode): their shifts that start on those days are skipped.
ALTER TABLE assignment_members ADD COLUMN days_off DATE[] NOT NULL DEFAULT '{}';

CREATE TABLE assignment_shifts (
    id        BIGSERIAL PRIMARY KEY,
    config_id BIGINT     NOT NULL REFERENCES assignment_configs (id) ON DELETE CASCADE,
    name      TEXT       NOT NULL CHECK (btrim(name) <> ''),
    -- 1 = Thứ 2 ... 7 = Chủ nhật (ISO).
    weekdays  SMALLINT[] NOT NULL CHECK (cardinality(weekdays) > 0 AND weekdays <@ '{1,2,3,4,5,6,7}'),
    -- Minutes after midnight, Vietnam time. to_min < from_min: it ends the next day (22:00 - 06:00), and belongs
    -- to the day it starts.
    from_min  SMALLINT   NOT NULL CHECK (from_min BETWEEN 0 AND 1439),
    to_min    SMALLINT   NOT NULL CHECK (to_min BETWEEN 0 AND 1439),
    position  INT        NOT NULL DEFAULT 0,
    CHECK (from_min <> to_min)
);
CREATE INDEX ix_assignment_shifts_config ON assignment_shifts (config_id);

CREATE TABLE assignment_shift_members (
    shift_id BIGINT NOT NULL REFERENCES assignment_shifts (id) ON DELETE CASCADE,
    staff_id BIGINT NOT NULL REFERENCES staff (id) ON DELETE CASCADE,
    PRIMARY KEY (shift_id, staff_id)
);
