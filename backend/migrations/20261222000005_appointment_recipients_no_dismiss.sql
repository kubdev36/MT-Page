-- The notice is now a count of the appointments not finished ("Bạn có N lịch nhắc hẹn"), as in Vpage: nobody closes it
-- for themself any more.
ALTER TABLE appointment_recipients DROP COLUMN dismissed_at;
