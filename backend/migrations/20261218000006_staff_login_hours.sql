-- Cài đặt nhân viên > Thời gian đăng nhập: "Chỉ cho phép đăng nhập theo thời gian bên dưới".
-- Minutes after midnight, Vietnam time. from > to wraps past midnight (19:00 to 07:30). Never applies to a director.
ALTER TABLE staff
    ADD COLUMN login_hours BOOLEAN NOT NULL DEFAULT false,
    ADD COLUMN login_from SMALLINT NOT NULL DEFAULT 480 CHECK (login_from BETWEEN 0 AND 1439),
    ADD COLUMN login_to SMALLINT NOT NULL DEFAULT 1050 CHECK (login_to BETWEEN 0 AND 1439),
    ADD CONSTRAINT staff_login_window CHECK (login_from <> login_to);

-- Used at login and on every session check: outside the window a session stops working too.
CREATE FUNCTION staff_in_hours(role TEXT, enabled BOOLEAN, from_min SMALLINT, to_min SMALLINT) RETURNS BOOLEAN
LANGUAGE sql STABLE AS $$
    WITH t AS (
        SELECT (extract(hour FROM now() AT TIME ZONE 'Asia/Ho_Chi_Minh') * 60
              + extract(minute FROM now() AT TIME ZONE 'Asia/Ho_Chi_Minh'))::int AS m
    )
    SELECT role = 'director' OR NOT enabled
        OR (from_min < to_min AND m >= from_min AND m < to_min)
        OR (from_min > to_min AND (m >= from_min OR m < to_min))
    FROM t
$$;

-- A refused login outside the hours is recorded as 'hours'.
ALTER TABLE login_events DROP CONSTRAINT login_events_result_check;
ALTER TABLE login_events ADD CONSTRAINT login_events_result_check
    CHECK (result IN ('ok', 'wrong', 'locked', 'hours', 'throttled', 'logout'));
