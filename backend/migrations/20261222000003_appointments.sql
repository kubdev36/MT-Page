-- Lịch hẹn (nhắc khách): a staff member sets a time to come back to a customer; the staff chosen are told when it
-- is due, at the top of their conversation list. A repeating one makes its next occurrence when it is due.
CREATE TABLE appointments (
    id BIGSERIAL PRIMARY KEY,
    conversation_id BIGINT NOT NULL REFERENCES conversations (id) ON DELETE CASCADE,
    content TEXT NOT NULL CHECK (length(btrim(content)) BETWEEN 1 AND 1000),
    remind_at TIMESTAMPTZ NOT NULL,
    "repeat" TEXT NOT NULL DEFAULT 'none' CHECK ("repeat" IN ('none', 'daily', 'weekly', 'monthly')),
    -- Last day (Vietnam time) an occurrence may fall on; NULL = no end.
    repeat_until DATE,
    -- Occurrences are counted from here, so that the 31st stays the 31st after a shorter month.
    series_anchor TIMESTAMPTZ NOT NULL,
    status TEXT NOT NULL DEFAULT 'pending' CHECK (status IN ('pending', 'done', 'cancelled')),
    -- Set by the worker when it was due: its recipients were told, and its next occurrence made.
    notified_at TIMESTAMPTZ,
    -- Its next occurrence was made: told again after a new time, it does not make another.
    next_made BOOLEAN NOT NULL DEFAULT false,
    -- +1 on every change: names its event.
    version INT NOT NULL DEFAULT 1,
    created_by BIGINT REFERENCES staff (id) ON DELETE SET NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    finished_by BIGINT REFERENCES staff (id) ON DELETE SET NULL,
    finished_at TIMESTAMPTZ
);
CREATE INDEX ix_appointments_conversation ON appointments (conversation_id, remind_at DESC);
CREATE INDEX ix_appointments_due ON appointments (remind_at) WHERE notified_at IS NULL AND status <> 'cancelled';
CREATE INDEX ix_appointments_created_by ON appointments (created_by, remind_at DESC);

-- "Người nhận thông báo". Each one may close the notice for themself.
CREATE TABLE appointment_recipients (
    appointment_id BIGINT NOT NULL REFERENCES appointments (id) ON DELETE CASCADE,
    staff_id BIGINT NOT NULL REFERENCES staff (id) ON DELETE CASCADE,
    dismissed_at TIMESTAMPTZ,
    PRIMARY KEY (appointment_id, staff_id)
);
CREATE INDEX ix_appointment_recipients_staff ON appointment_recipients (staff_id, appointment_id);
