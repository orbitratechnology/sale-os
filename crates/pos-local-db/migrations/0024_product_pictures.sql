-- 0024_product_pictures: how products look (CAT-010). A chosen icon and colour on products and
-- categories (NULL: picked from the name), and this till's own product photos.
-- Append-only: once merged to main this file is never edited.

ALTER TABLE products   ADD COLUMN icon   TEXT CHECK (icon IS NULL OR length(icon) BETWEEN 1 AND 40);
ALTER TABLE products   ADD COLUMN colour TEXT CHECK (colour IS NULL OR length(colour) BETWEEN 1 AND 20);
ALTER TABLE categories ADD COLUMN icon   TEXT CHECK (icon IS NULL OR length(icon) BETWEEN 1 AND 40);
ALTER TABLE categories ADD COLUMN colour TEXT CHECK (colour IS NULL OR length(colour) BETWEEN 1 AND 20);

-- Photos stay on this till (they do not sync yet), so they live outside `products` and never
-- touch its version. In the database rather than in files because a backup is this one file.
-- `jpeg` is square and small (about 20 KB); `taken_at` also names this photo for screens that
-- keep the one they loaded.
CREATE TABLE product_photos (
  product_id  TEXT PRIMARY KEY REFERENCES products(product_id),
  jpeg        BLOB NOT NULL CHECK (length(jpeg) BETWEEN 100 AND 400000),
  taken_at    INTEGER NOT NULL
) STRICT;
