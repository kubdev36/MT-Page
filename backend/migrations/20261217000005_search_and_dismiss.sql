-- Search in customers and messages without accents or case: "sua man hinh" finds "Sửa màn hình" (ADR-022).
CREATE EXTENSION IF NOT EXISTS unaccent WITH SCHEMA public;
CREATE EXTENSION IF NOT EXISTS pg_trgm WITH SCHEMA public;

-- IMMUTABLE so that it can be indexed. unaccent() is only STABLE because its dictionary could be changed: if that ever
-- happens, the indexes below must be rebuilt. NFC first: some keyboards send "ầ" as several characters.
CREATE FUNCTION search_text(t TEXT) RETURNS TEXT LANGUAGE sql IMMUTABLE PARALLEL SAFE STRICT AS $$
    SELECT lower(public.unaccent('public.unaccent'::regdictionary, normalize(t, NFC)))
$$;

-- An agent has dealt with a reply that was not delivered: it no longer asks for attention. Resending clears it.
ALTER TABLE messages ADD COLUMN delivery_dismissed BOOLEAN NOT NULL DEFAULT FALSE;
