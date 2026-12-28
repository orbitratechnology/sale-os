-- Sign-in attempts of one address or one email (E16-T03), in a Durable Object of its own.
CREATE TABLE attempts (
  key            TEXT PRIMARY KEY,
  window_start   INTEGER NOT NULL,                 -- epoch milliseconds
  count          INTEGER NOT NULL,
  blocked_until  INTEGER,
  strikes        INTEGER NOT NULL
) WITHOUT ROWID;
