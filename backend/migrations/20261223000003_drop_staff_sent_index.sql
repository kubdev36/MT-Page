-- no-transaction
-- Báo cáo nhân viên reads staff_report_daily now; nothing else read this index, and every reply paid to keep it.
DROP INDEX CONCURRENTLY IF EXISTS ix_messages_staff_sent;
