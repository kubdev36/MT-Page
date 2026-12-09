-- Stage timing for latency breakdown (measurement only, no business meaning).
-- picked_at: when the worker started handling the job (before batching / transaction).
-- persisted_at (existing) = start of the writing transaction; the exact COMMIT time comes from
-- pg_xact_commit_timestamp(xmin) (docker-compose enables track_commit_timestamp).
ALTER TABLE messages ADD COLUMN picked_at TIMESTAMPTZ;
