-- How much each business has in the object store, so that the free allowance is never passed.
CREATE TABLE stored (
  business_id  TEXT PRIMARY KEY,
  bytes        INTEGER NOT NULL
) WITHOUT ROWID;
