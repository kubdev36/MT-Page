-- Vpage "/STT": quick messages without a shortcut are found as "/" and their number in the list, unless the group turns it off.
ALTER TABLE quick_message_groups ADD COLUMN auto_numbers BOOLEAN NOT NULL DEFAULT TRUE;

-- A label shortcut: one key for Alt + key, or a code of 2 to 10 typed after Ctrl + Alt (Vpage: "ntva").
ALTER TABLE labels DROP CONSTRAINT labels_shortcut_check;
ALTER TABLE labels ADD CONSTRAINT labels_shortcut_check CHECK (shortcut ~ '^([1-9A-Z]|[0-9A-Z]{2,10})$');
