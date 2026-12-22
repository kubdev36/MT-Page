-- The ⏰ marks of the conversation list: the appointments not finished, soonest first in each conversation.
CREATE INDEX ix_appointments_open ON appointments (conversation_id, remind_at) WHERE status = 'pending';
