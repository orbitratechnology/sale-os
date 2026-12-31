-- 0029_goods: where goods stand in the shop, and the words of the catalogue for a forgiving search.
-- Append-only: once merged to main this file is never edited.

-- Such as "A3" or "Freezer 2" (CAT-013).
ALTER TABLE product_variants ADD COLUMN shelf TEXT
  CHECK (shelf IS NULL OR (length(trim(shelf)) > 0 AND length(shelf) <= 40));

-- The words the search index holds. It stores nothing: search looks here for the nearest word when
-- nothing holds what was typed (CAT-012).
CREATE VIRTUAL TABLE product_search_words USING fts5vocab('product_search', 'row');
