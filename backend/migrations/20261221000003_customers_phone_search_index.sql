-- no-transaction
-- The search box finds a customer by phone, or a part of it.
CREATE INDEX CONCURRENTLY IF NOT EXISTS idx_customers_phone_search ON customers USING gin (phone gin_trgm_ops) WHERE phone IS NOT NULL;
