-- 0033_branding: how the shop presents itself. Its logo was a file beside the database, which no backup had; and
-- the shop's own pictures for its customer's screen, shown while nobody is served. Both stay on this till.
-- Append-only: once merged to main this file is never edited.
CREATE TABLE shop_logo (
  id      INTEGER PRIMARY KEY CHECK (id = 1),
  png     BLOB NOT NULL CHECK (length(png) BETWEEN 50 AND 3000000),
  set_at  INTEGER NOT NULL
) STRICT;

CREATE TABLE display_pictures (
  picture_id  TEXT PRIMARY KEY,
  jpeg        BLOB NOT NULL CHECK (length(jpeg) BETWEEN 100 AND 3000000),
  added_at    INTEGER NOT NULL
) STRICT;
