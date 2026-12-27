CREATE TABLE IF NOT EXISTS runs (
    id TEXT PRIMARY KEY,
    job TEXT NOT NULL,
    started INTEGER NOT NULL,
    report TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS by_job ON runs(job, started DESC);
CREATE INDEX IF NOT EXISTS latest ON runs(started DESC);
CREATE TABLE IF NOT EXISTS events (
    seq INTEGER PRIMARY KEY,
    run TEXT NOT NULL REFERENCES runs(id) ON DELETE CASCADE,
    level TEXT NOT NULL,
    data TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS by_run ON events(run,seq);
CREATE TABLE IF NOT EXISTS active (
    job TEXT PRIMARY KEY,
    run TEXT NOT NULL REFERENCES runs(id) ON DELETE CASCADE,
    source TEXT NOT NULL, destination TEXT NOT NULL,
    queue TEXT NOT NULL,
    state TEXT NOT NULL,
    request TEXT NOT NULL DEFAULT ''
);
CREATE TABLE IF NOT EXISTS triggers (
    job TEXT PRIMARY KEY, state TEXT NOT NULL
);

-- A rotated log must not discard integrity evidence for a retained version.
CREATE TABLE IF NOT EXISTS version_digests (
    job TEXT NOT NULL,
    version TEXT NOT NULL,
    evidence TEXT NOT NULL,
    PRIMARY KEY(job,version)
) WITHOUT ROWID;
