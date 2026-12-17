-- no-transaction
CREATE INDEX CONCURRENTLY IF NOT EXISTS idx_customers_search ON customers USING gin (search_text(external_customer_id) gin_trgm_ops);
