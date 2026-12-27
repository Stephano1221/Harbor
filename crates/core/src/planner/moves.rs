//! Reserve rename candidates once per plan. Removing a matched row from an
//! indexed temporary pool avoids repeatedly walking thousands of identical
//! candidates (or hashing the same candidate for every metadata-only match).
use super::{Item, Kind, Planner};
use crate::{
    Mode, Phase,
    config::Removal,
    fsops::{deletion_allowed, digest, source_path},
    paths::checked,
};
use anyhow::Result;
use rusqlite::{OptionalExtension, params};

impl Planner<'_> {
    fn moves_enabled(&self) -> bool {
        let p = &self.run.job.options.plan;
        self.run.mode != Mode::Verify && p.detect_moves && p.removal != Removal::Keep
    }

    pub(super) fn prepare_moves(&self) -> Result<()> {
        if !self.moves_enabled() {
            return Ok(());
        }
        let o = &self.run.job.options;
        let limit = o.plan.move_min_bytes;
        let db = &self.index.db;
        db.execute_batch("CREATE TEMP TABLE needed(bytes INTEGER,digest TEXT,PRIMARY KEY(bytes,digest)) WITHOUT ROWID;
            CREATE TEMP TABLE candidates(bytes INTEGER,digest TEXT,k TEXT,path TEXT,
                PRIMARY KEY(bytes,digest,k)) WITHOUT ROWID;")?;
        db.execute("INSERT OR IGNORE INTO needed(bytes,digest) SELECT bytes,coalesce(digest,'') FROM entries s
            WHERE s.side=0 AND s.kind=1 AND s.bytes>=?1
            AND NOT EXISTS(SELECT 1 FROM entries d WHERE d.side=1 AND d.k=s.k)",
            [i64::try_from(limit).unwrap_or(i64::MAX)])?;
        if !db.prepare("SELECT 1 FROM needed LIMIT 1")?.exists([])? {
            return Ok(());
        }
        let mut q = db.prepare(
            "SELECT d.k,d.data FROM entries d
            WHERE d.side=1 AND d.kind=1 AND
            EXISTS(SELECT 1 FROM needed n WHERE n.bytes=d.bytes AND n.digest=coalesce(d.digest,''))
            AND NOT EXISTS(SELECT 1 FROM entries s WHERE s.side=0 AND s.k=d.k)",
        )?;
        let mut rows = q.query([])?;
        let mut add =
            db.prepare("INSERT INTO candidates(bytes,digest,k,path) VALUES(?1,?2,?3,?4)")?;
        let mut buffer = vec![0; 256 * 1024];
        while let Some(row) = rows.next()? {
            self.run.ctl.checkpoint()?;
            let key: String = row.get(0)?;
            let item = Item::decode(row.get(1)?)?;
            if !self.removable(&key, &item)?
                || !deletion_allowed(self.run, self.manifest, &item, Phase::Plan)?
            {
                continue;
            }
            let hash = match item.digest {
                Some(hash) => hash,
                None => digest(
                    &checked(&self.run.roots.destination, &item.path)?,
                    o.transfer.streams,
                    self.run.ctl,
                    &mut buffer,
                )?,
            };
            add.execute(params![i64::try_from(item.bytes)?, hash, key, item.path])?;
        }
        Ok(())
    }

    pub(super) fn find_move(&self, s: &Item) -> Result<Option<(String, String)>> {
        let o = &self.run.job.options;
        if !self.moves_enabled() || s.kind != Kind::File || s.bytes < o.plan.move_min_bytes {
            return Ok(None);
        }
        let db = &self.index.db;
        let bytes = i64::try_from(s.bytes)?;
        let hash = match &s.digest {
            Some(hash) => hash.clone(),
            None => {
                if !db
                    .prepare_cached("SELECT 1 FROM candidates WHERE bytes=?1 LIMIT 1")?
                    .exists([bytes])?
                {
                    return Ok(None);
                }
                let src = source_path(self.run, &s.path)?;
                digest(
                    &src,
                    o.transfer.streams,
                    self.run.ctl,
                    &mut vec![0; 256 * 1024],
                )?
            }
        };
        let matched: Option<(String, String)> = db
            .prepare_cached(
                "SELECT k,path FROM candidates WHERE bytes=?1 AND digest=?2 ORDER BY k LIMIT 1",
            )?
            .query_row(params![bytes, hash], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?;
        if let Some((key, _)) = &matched {
            db.prepare_cached("DELETE FROM candidates WHERE bytes=?1 AND digest=?2 AND k=?3")?
                .execute(params![bytes, hash, key])?;
        }
        Ok(matched)
    }
}
