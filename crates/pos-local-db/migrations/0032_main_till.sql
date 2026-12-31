-- 0032_main_till: several tills in one shop without a cloud (ADR-041). Whether this till is the shop's main
-- till or joined one, and how it knows it again. In the database, so that it is in every backup.
CREATE TABLE main_till (
  id           INTEGER PRIMARY KEY CHECK (id = 1),
  role         TEXT NOT NULL CHECK (role IN ('main', 'joined')),
  certificate  TEXT NOT NULL,    -- SHA-256 of the main till's certificate, hexadecimal
  address      TEXT NOT NULL,    -- joined: where the main till was heard last
  port         INTEGER NOT NULL,
  epoch        TEXT NOT NULL     -- another one each time the main till came back from a backup
) STRICT;
