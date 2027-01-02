use crate::{Action, Home, Job, Step, ledger::connect};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[repr(u8)]
pub(crate) enum Kind {
    Folder = 0,
    File = 1,
    FileLink = 2,
    FolderLink = 3,
}
impl Kind {
    pub fn link(self) -> bool {
        matches!(self, Self::FileLink | Self::FolderLink)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum Side {
    Source = 0,
    Destination = 1,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Item {
    pub path: String,
    pub kind: Kind,
    pub bytes: u64,
    pub modified: i64,
    pub created: Option<i64>,
    pub accessed: Option<i64>,
    pub permissions: Option<String>,
    pub attrs: u32,
    pub identity: Option<String>,
    pub digest: Option<String>,
    pub target: Option<String>,
    pub cached_at: Option<i64>,
    /// An old destination may lie outside the source selection by age or size.
    /// Keep it available for matching, but exclude it from cleanup.
    pub outside_limits: bool,
}

impl Item {
    pub fn decode(text: String) -> Result<Self> {
        Ok(serde_json::from_str(&text)?)
    }
    pub fn key(&self, job: &Job) -> String {
        key(&self.path, job)
    }
}

pub(crate) fn key(s: &str, job: &Job) -> String {
    if job.options.safety.case_guard {
        s.to_lowercase()
    } else {
        s.to_owned()
    }
}

pub(crate) struct Index {
    pub db: Connection,
    pub path: PathBuf,
    pub namespace: String,
    _temp: Option<tempfile::TempDir>,
}

/// Ownership survives when cleanup is deferred. A path alone cannot prove
/// that today's file or link is the one we backed up.
pub(crate) struct Managed {
    pub kind: Option<u8>,
    pub digest: Option<String>,
    pub target: Option<String>,
}

fn initialize(db: &Connection) -> Result<()> {
    let tx = db.unchecked_transaction()?;
    tx.execute_batch(include_str!("index.sql"))?;
    if !tx
        .prepare("SELECT 1 FROM pragma_table_info('managed') WHERE name='kind'")?
        .exists([])?
    {
        // Older indexes only recorded digests for ordinary files. Do not
        // infer a type for rows with no proof, including unverified links.
        tx.execute_batch(
            "ALTER TABLE managed ADD COLUMN kind INTEGER;
                          ALTER TABLE managed ADD COLUMN target TEXT;",
        )?;
        tx.execute(
            "UPDATE managed SET kind=?1 WHERE digest IS NOT NULL",
            [Kind::File as u8],
        )?;
    }
    tx.commit()?;
    Ok(())
}

impl Home {
    fn index_path(&self, id: Uuid) -> PathBuf {
        self.path().join("index").join(format!("{id}.sqlite3"))
    }

    pub(crate) fn remove_index(&self, id: Uuid) -> Result<()> {
        let path = self.index_path(id);
        let dir = path.parent().unwrap();
        match fs::symlink_metadata(dir) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            entry => ensure!(entry?.is_dir(), "Expected a local index directory"),
        }
        for suffix in ["", "-wal", "-shm", "-journal"] {
            let file = path.with_extension(format!("sqlite3{suffix}"));
            match fs::remove_file(&file) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e).with_context(|| format!("Remove {}", file.display())),
            }
        }
        Ok(())
    }

    /// The latest plan is retained until the next scan for this job. Page it
    /// directly from disk rather than materializing millions of rows in a UI.
    pub fn plan_page(&self, id: Uuid, limit: u32, offset: u64) -> Result<Vec<Step>> {
        Ok(self.latest_plan(id, limit, offset)?.1)
    }
    /// Tie the page and its owner to the same SQLite read snapshot.
    pub fn latest_plan(
        &self,
        id: Uuid,
        limit: u32,
        offset: u64,
    ) -> Result<(Option<Uuid>, Vec<Step>)> {
        let (run, steps, _) = self.latest_plan_with_total(id, limit, offset)?;
        Ok((run, steps))
    }

    pub fn latest_plan_with_total(
        &self,
        id: Uuid,
        limit: u32,
        offset: u64,
    ) -> Result<(Option<Uuid>, Vec<Step>, usize)> {
        let p = self.index_path(id);
        if !p.try_exists()? {
            return Ok((None, Vec::new(), 0));
        }
        let db = Connection::open_with_flags(p, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        db.busy_timeout(std::time::Duration::from_secs(5))?;
        let tx = db.unchecked_transaction()?;
        let run: Option<String> = tx
            .query_row("SELECT value FROM meta WHERE key='run'", [], |r| r.get(0))
            .optional()?;
        let id = run.map(|s| Uuid::parse_str(&s)).transpose()?;
        let mut q = tx.prepare("SELECT data FROM plan ORDER BY seq LIMIT ?1 OFFSET ?2")?;
        let steps = q
            .query_map(params![limit, i64::try_from(offset)?], |r| {
                r.get::<_, String>(0)
            })?
            .map(|s| Ok(serde_json::from_str(&s?)?))
            .collect::<Result<Vec<Step>>>()?;
        let total = tx
            .query_row("SELECT count(*) FROM plan", [], |row| row.get::<_, i64>(0))?
            .try_into()?;
        Ok((id, steps, total))
    }
    pub fn plan_run(&self, id: Uuid) -> Result<Option<Uuid>> {
        Ok(self.latest_plan(id, 0, 0)?.0)
    }
}

impl Index {
    pub fn open(home: &Home, id: Uuid, namespace: &str) -> Result<Self> {
        let path = home.index_path(id);
        fs::create_dir_all(path.parent().unwrap())?;
        let db = connect(&path)?;
        initialize(&db)?;
        Ok(Self {
            db,
            path,
            namespace: namespace.into(),
            _temp: None,
        })
    }

    pub fn temporary(home: &Home, namespace: &str) -> Result<Self> {
        let temp = tempfile::tempdir_in(home.path())?;
        let path = temp.path().join("verify.sqlite3");
        let db = connect(&path)?;
        initialize(&db)?;
        Ok(Self {
            db,
            path,
            namespace: namespace.into(),
            _temp: Some(temp),
        })
    }

    pub fn reset(&self, run: Uuid) -> Result<()> {
        let tx = self.db.unchecked_transaction()?;
        tx.execute("DELETE FROM plan", [])?;
        tx.execute("DELETE FROM entries", [])?;
        tx.execute("DELETE FROM touched_dirs", [])?;
        tx.execute(
            "INSERT OR REPLACE INTO meta(key,value) VALUES('run',?1)",
            [run.to_string()],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn put(db: &Connection, side: Side, item: &Item, job: &Job) -> Result<()> {
        let mut stmt = db.prepare_cached(
            "INSERT INTO entries(side,k,path,kind,bytes,digest,data) VALUES(?1,?2,?3,?4,?5,?6,?7)",
        )?;
        stmt.execute(params![
            side as u8,
            item.key(job),
            item.path,
            item.kind as u8,
            i64::try_from(item.bytes)?,
            item.digest,
            serde_json::to_string(item)?
        ])
        .with_context(|| {
            format!(
                "Indexing '{}'. Check for a case collision or a full state drive",
                item.path
            )
        })?;
        Ok(())
    }

    pub fn add(&self, k: &str, step: &Step, old: Option<&str>) -> Result<()> {
        // Mutations of a directory's children disturb its mtime, even when
        // the directory itself was unchanged at scan time.
        if matches!(
            step.action,
            Action::CreateDir
                | Action::Copy
                | Action::Update
                | Action::Move
                | Action::Delete
                | Action::Archive
                | Action::RemoveDir
        ) {
            for key in std::iter::once(k).chain(old) {
                if let Some((parent, _)) = key.rsplit_once('/') {
                    self.db
                        .prepare_cached("INSERT OR IGNORE INTO touched_dirs(k) VALUES(?1)")?
                        .execute([parent])?;
                }
            }
        }
        self.db
            .prepare_cached("INSERT INTO plan(k,action,old_key,data) VALUES(?1,?2,?3,?4)")?
            .execute(params![
                k,
                step.action.label(),
                old,
                serde_json::to_string(step)?
            ])?;
        Ok(())
    }

    pub fn managed(&self, k: &str) -> Result<Option<Managed>> {
        Ok(self
            .db
            .prepare_cached("SELECT kind,digest,target FROM managed WHERE namespace=?1 AND k=?2")?
            .query_row(params![self.namespace, k], |row| {
                Ok(Managed {
                    kind: row.get(0)?,
                    digest: row.get(1)?,
                    target: row.get(2)?,
                })
            })
            .optional()?)
    }

    pub fn publish_cache(&self, job: &Job) -> Result<()> {
        let tx = self.db.unchecked_transaction()?;
        if job.options.scan.prune_cache {
            tx.execute(
                "DELETE FROM cache WHERE namespace=?1 AND NOT EXISTS
                (SELECT 1 FROM entries e WHERE e.side=cache.side AND e.k=cache.k)",
                [&self.namespace],
            )?;
        }
        if job.options.scan.cache {
            tx.execute("INSERT OR REPLACE INTO cache(namespace,side,k,identity,bytes,modified,streams,digest,seen)
                SELECT ?1,side,k,json_extract(data,'$.identity'),bytes,json_extract(data,'$.modified'),?2,digest,
                    coalesce(json_extract(data,'$.cached_at'),?3)
                FROM entries WHERE digest IS NOT NULL AND json_extract(data,'$.identity') IS NOT NULL",
                params![self.namespace,job.options.transfer.streams,chrono::Utc::now().timestamp()])?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Only a completed backup claims ownership of paths. A preview or failed
    /// job must never turn previously unrelated files into removal candidates.
    pub fn commit_manifest(&self, run: &crate::context::Run<'_>) -> Result<()> {
        let tx = self.db.unchecked_transaction()?;
        tx.execute("DELETE FROM managed WHERE namespace=?1 AND k IN (
            SELECT old_key FROM plan WHERE old_key IS NOT NULL UNION SELECT k FROM plan WHERE action IN (?2,?3,?4))",
            params![self.namespace,Action::Archive.label(),Action::Delete.label(),Action::RemoveDir.label()])?;
        // A retained item keeps its previous known digest. Otherwise the next
        // run could mistake an external change for an untracked deletion.
        tx.execute(
            "INSERT OR REPLACE INTO managed(namespace,k,path,digest,kind,target)
            SELECT ?1,s.k,s.path,s.digest,s.kind,json_extract(s.data,'$.target')
            FROM entries s LEFT JOIN plan p ON p.k=s.k
            WHERE s.side=0 AND (p.k IS NULL OR p.action NOT IN (?2,?3))",
            params![
                self.namespace,
                Action::Preserve.label(),
                Action::Conflict.label()
            ],
        )?;

        // Publish a single baseline for this destination together with the
        // ownership changes. Keep only the selected files in the new copy.
        let scope = run.roots.destination_key();
        tx.execute("DELETE FROM expected_files WHERE scope=?1", [&scope])?;
        let files = tx.execute(
            "INSERT INTO expected_files(scope,k,path,kind,bytes,digest,target)
            SELECT ?1,s.k,s.path,s.kind,s.bytes,s.digest,json_extract(s.data,'$.target')
            FROM entries s LEFT JOIN plan p ON p.k=s.k
            WHERE s.side=0 AND s.kind!=0 AND (p.k IS NULL OR p.action NOT IN (?2,?3))",
            params![scope, Action::Preserve.label(), Action::Conflict.label()],
        )?;
        let skipped: i64 = tx.query_row(
            "SELECT count(*) FROM entries s JOIN plan p ON p.k=s.k
            WHERE s.side=0 AND s.kind!=0 AND p.action IN (?1,?2)",
            [Action::Preserve.label(), Action::Conflict.label()],
            |r| r.get(0),
        )?;
        tx.execute(
            "INSERT OR REPLACE INTO baselines(scope,run,saved,streams,skipped,files)
            VALUES(?1,?2,?3,?4,?5,?6)",
            params![
                scope,
                run.id.to_string(),
                chrono::Utc::now().timestamp(),
                run.job.options.transfer.streams,
                skipped,
                files as i64
            ],
        )?;
        run.ctl.checkpoint()?;
        tx.commit()?;
        Ok(())
    }

    pub fn steps(
        &self,
        action: Action,
        reverse: bool,
        mut f: impl FnMut(Work) -> Result<()>,
    ) -> Result<()> {
        let order = if reverse { "DESC" } else { "ASC" };
        let mut q = self.db.prepare(&format!(
            "SELECT p.data,s.data,d.data FROM plan p
            LEFT JOIN entries s ON s.side=0 AND s.k=p.k
            LEFT JOIN entries d ON d.side=1 AND d.k=coalesce(p.old_key,p.k)
            WHERE p.action=?1 ORDER BY p.k {order}"
        ))?;
        let mut result = q.query([action.label()])?;
        while let Some(r) = result.next()? {
            let step: Step = serde_json::from_str(&r.get::<_, String>(0)?)?;
            ensure!(step.action == action, "Plan is inconsistent");
            let source = r
                .get::<_, Option<String>>(1)?
                .map(Item::decode)
                .transpose()?;
            let destination = r
                .get::<_, Option<String>>(2)?
                .map(Item::decode)
                .transpose()?;
            f(Work {
                step,
                source,
                destination,
            })?;
        }
        Ok(())
    }
}

pub(crate) struct Work {
    pub step: Step,
    pub source: Option<Item>,
    pub destination: Option<Item>,
}

pub(crate) fn read_cache(
    db: &Connection,
    namespace: &str,
    side: Side,
    item: &Item,
    job: &Job,
) -> Result<Option<(String, i64)>> {
    let Some(id) = &item.identity else {
        return Ok(None);
    };
    let age = job.options.scan.cache_days;
    let cutoff = if age == 0 {
        0
    } else {
        chrono::Utc::now().timestamp() - i64::from(age) * 86400
    };
    let mut q = db.prepare_cached(
        "SELECT digest,seen FROM cache WHERE namespace=?1 AND side=?2 AND k=?3
        AND identity=?4 AND bytes=?5 AND modified=?6 AND streams=?7 AND seen>=?8",
    )?;
    Ok(q.query_row(
        params![
            namespace,
            side as u8,
            item.key(job),
            id,
            i64::try_from(item.bytes)?,
            item.modified,
            job.options.transfer.streams,
            cutoff
        ],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .optional()?)
}

pub(crate) fn reader(path: &Path) -> Result<Connection> {
    let db = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    db.busy_timeout(std::time::Duration::from_secs(15))?;
    Ok(db)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn earlier_ownership_indexes_upgrade_without_guessing_unknown_types() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE managed (
            namespace TEXT NOT NULL, k TEXT NOT NULL, path TEXT NOT NULL,
            digest TEXT, PRIMARY KEY(namespace,k)) WITHOUT ROWID;
            INSERT INTO managed VALUES('scope','a','a','known'), ('scope','b','b',NULL);",
        )
        .unwrap();
        initialize(&db).unwrap();
        initialize(&db).unwrap();
        let index = Index {
            db,
            namespace: "scope".into(),
            path: PathBuf::new(),
            _temp: None,
        };
        let known = index.managed("a").unwrap().unwrap();
        assert_eq!(known.kind, Some(Kind::File as u8));
        assert_eq!(known.digest.as_deref(), Some("known"));
        let unknown = index.managed("b").unwrap().unwrap();
        assert!(unknown.kind.is_none() && unknown.target.is_none() && unknown.digest.is_none());
        assert!(index.managed("c").unwrap().is_none());
    }
}
