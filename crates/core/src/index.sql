-- The scan and plan are spooled to disk. Their size does not determine RAM use.
CREATE TABLE IF NOT EXISTS entries (
    side INTEGER NOT NULL, k TEXT NOT NULL, path TEXT NOT NULL,
    kind INTEGER NOT NULL, bytes INTEGER NOT NULL, digest TEXT,
    data TEXT NOT NULL, PRIMARY KEY(side,k)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS moves ON entries(side,bytes,digest);
CREATE TABLE IF NOT EXISTS cache (
    namespace TEXT NOT NULL, side INTEGER NOT NULL, k TEXT NOT NULL,
    identity TEXT NOT NULL, bytes INTEGER NOT NULL, modified INTEGER NOT NULL,
    streams INTEGER NOT NULL, digest TEXT NOT NULL, seen INTEGER NOT NULL,
    PRIMARY KEY(namespace,side,k)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS managed (
    namespace TEXT NOT NULL, k TEXT NOT NULL, path TEXT NOT NULL, digest TEXT,
    kind INTEGER, target TEXT,
    PRIMARY KEY(namespace,k)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS plan (
    seq INTEGER PRIMARY KEY, k TEXT NOT NULL UNIQUE, action TEXT NOT NULL,
    old_key TEXT UNIQUE, data TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);

-- The current integrity baseline is distinct from the cache. A rescan or
-- failed verification must never legitimize corruption by changing this data.
CREATE TABLE IF NOT EXISTS baselines (
    scope TEXT PRIMARY KEY, run TEXT NOT NULL, saved INTEGER NOT NULL,
    streams INTEGER NOT NULL, skipped INTEGER NOT NULL, files INTEGER NOT NULL
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS expected_files (
    scope TEXT NOT NULL, k TEXT NOT NULL, path TEXT NOT NULL,
    kind INTEGER NOT NULL, bytes INTEGER NOT NULL, digest TEXT, target TEXT,
    PRIMARY KEY(scope,k)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS steps_by_action ON plan(action,k);

CREATE TABLE IF NOT EXISTS touched_dirs (k TEXT PRIMARY KEY) WITHOUT ROWID;
