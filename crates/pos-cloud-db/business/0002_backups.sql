-- The tills' own backups (ADR-028). The files are in the object store; here is which there are
-- and how far each upload has come.
CREATE TABLE backups (
  backup_id     TEXT PRIMARY KEY,                  -- the whole file's SHA-256
  register_id   TEXT NOT NULL REFERENCES registers(register_id),
  made_at       INTEGER NOT NULL,                  -- on the till's clock
  size_bytes    INTEGER NOT NULL CHECK (size_bytes > 0),
  about         TEXT NOT NULL,                     -- as the till described it, with its pieces
  have          INTEGER NOT NULL DEFAULT 0,        -- pieces stored, always from the first one on
  started_at    INTEGER NOT NULL,
  completed_at  INTEGER,
  removing      INTEGER NOT NULL DEFAULT 0         -- no longer kept; its files are to be deleted
) WITHOUT ROWID;
