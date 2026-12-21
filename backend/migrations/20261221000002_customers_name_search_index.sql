-- no-transaction
-- The search box finds a customer by the name a staff member gave them. One statement per file: two would run
-- as one implicit transaction, which CREATE INDEX CONCURRENTLY refuses.
CREATE INDEX CONCURRENTLY IF NOT EXISTS idx_customers_name_search ON customers USING gin (search_text(name) gin_trgm_ops) WHERE name IS NOT NULL;
