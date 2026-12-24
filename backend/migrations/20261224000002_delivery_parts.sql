-- How many platform messages a reply takes (ADR-030): each platform splits a reply its own way (Zalo: one per image,
-- Messenger: up to 30 images in one), so the worker's adapter decides it and stores it here before the first part
-- goes out. NULL: none started since this column exists; `reply_part_count` (Zalo's rule) stands in for those.
ALTER TABLE messages ADD COLUMN delivery_parts INTEGER CHECK (delivery_parts >= 1);
