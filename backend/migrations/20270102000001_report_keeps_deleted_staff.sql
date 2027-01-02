-- Báo cáo nhân viên keeps the work of an account that was deleted. Deleting a staff member sets messages.staff_id to
-- NULL (ON DELETE SET NULL), which fired messages_staff_report and took that person's replies out of
-- staff_report_daily, for every day they ever worked: the totals of the page dropped too. Now that change alone is
-- skipped, and the report shows their rows as "Nhân viên đã xóa" (staff_report.rs joins staff with LEFT JOIN).
-- Only for the account being gone: any other change of the message is counted as before. Their numbers stay as they
-- were when the account went (the triggers count messages with a sender, and theirs no longer have one).
CREATE OR REPLACE FUNCTION messages_staff_report() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP = 'UPDATE' AND OLD.staff_id IS NOT NULL AND NEW.staff_id IS NULL
       AND (OLD.direction, OLD.delivery_status = 'failed', OLD.sent_at, OLD.conversation_id)
           IS NOT DISTINCT FROM (NEW.direction, NEW.delivery_status = 'failed', NEW.sent_at, NEW.conversation_id)
       AND NOT EXISTS (SELECT 1 FROM staff WHERE id = OLD.staff_id) THEN
        RETURN NULL;
    END IF;
    -- Take the message as it was out, put it as it is in, then the answers after either place.
    IF TG_OP <> 'INSERT' THEN
        IF OLD.staff_id IS NOT NULL AND OLD.direction = 'outbound' AND OLD.delivery_status <> 'failed' THEN
            PERFORM staff_report_set_wait(OLD.id, OLD.staff_id, OLD.conversation_id, OLD.sent_at, -1, NULL);
        END IF;
    END IF;
    IF TG_OP <> 'DELETE' THEN
        IF NEW.staff_id IS NOT NULL AND NEW.direction = 'outbound' AND NEW.delivery_status <> 'failed' THEN
            PERFORM staff_report_set_wait(NEW.id, NEW.staff_id, NEW.conversation_id, NEW.sent_at, 1,
                                          staff_reply_wait(NEW.conversation_id, NEW.sent_at, NEW.id));
        END IF;
    END IF;
    IF TG_OP <> 'INSERT' THEN
        PERFORM staff_report_refresh(OLD.conversation_id, OLD.sent_at, OLD.id);
    END IF;
    IF TG_OP = 'INSERT' THEN
        PERFORM staff_report_refresh(NEW.conversation_id, NEW.sent_at, NEW.id);
    ELSIF TG_OP = 'UPDATE' THEN
        IF (NEW.conversation_id, NEW.sent_at) IS DISTINCT FROM (OLD.conversation_id, OLD.sent_at) THEN
            PERFORM staff_report_refresh(NEW.conversation_id, NEW.sent_at, NEW.id);
        END IF;
    END IF;
    RETURN NULL;
END $$;
