//! Shared, transactional run history and cross-process coordination. A running
//! job holds an OS lock for its entire lifetime. Unlike a heartbeat timeout,
//! this cannot evict a live run blocked on slow removable or network storage.
mod pool;
use crate::{
    Active, Control, Event, Home, Job, Level, Mode, Outcome, Phase, Report, Summary, paths::overlap,
};
use anyhow::{Context, Result, ensure};
use chrono::Utc;
use parking_lot::Mutex;
use pool::Ledger;
pub(crate) use pool::Pool;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Serialize, de::DeserializeOwned};
use std::{
    fmt,
    fs::{File, TryLockError},
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
    thread,
    time::Duration,
};
use uuid::Uuid;

pub(crate) fn connect(path: &Path) -> Result<Connection> {
    let db = Connection::open(path)?;
    db.busy_timeout(Duration::from_secs(15))?;
    let mode: String = db.pragma_query_value(None, "journal_mode", |r| r.get(0))?;
    if !mode.eq_ignore_ascii_case("wal") {
        let selected: String = db.query_row("PRAGMA journal_mode=WAL", [], |r| r.get(0))?;
        ensure!(
            selected.eq_ignore_ascii_case("wal"),
            "WAL unavailable for {}",
            path.display()
        );
    }
    db.execute_batch("PRAGMA foreign_keys=ON; PRAGMA synchronous=FULL; PRAGMA temp_store=FILE;")?;
    Ok(db)
}

fn rows<T: DeserializeOwned>(
    db: &Connection,
    sql: &str,
    params: impl rusqlite::Params,
) -> Result<Vec<T>> {
    let mut q = db.prepare(sql)?;
    let mut out = vec![];
    let mut result = q.query(params)?;
    while let Some(row) = result.next()? {
        out.push(serde_json::from_str(&row.get::<_, String>(0)?)?);
    }
    Ok(out)
}

#[derive(Debug)]
pub struct Busy(pub String);
impl fmt::Display for Busy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Busy {}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Request {
    Pause,
    Resume,
    Cancel,
}

impl Home {
    /// Fetch a single run, including its final counters if it just finished.
    pub fn report(&self, id: Uuid) -> Result<Option<Report>> {
        let value: Option<String> = self
            .ledger()?
            .query_row(
                "SELECT report FROM runs WHERE id=?1",
                [id.to_string()],
                |r| r.get(0),
            )
            .optional()?;
        Ok(value.map(|text| serde_json::from_str(&text)).transpose()?)
    }

    /// Return the newest completed backup and verification per job without
    /// assuming an arbitrary global history window includes every backup.
    pub fn latest_results(&self, jobs: &[Job]) -> Result<Vec<Report>> {
        let db = self.ledger()?;
        let mut q = db.prepare(
            "SELECT report FROM runs WHERE job=?1
            AND json_extract(report,'$.mode')=?2 AND json_extract(report,'$.ended') IS NOT NULL
            ORDER BY started DESC,rowid DESC LIMIT 1",
        )?;
        let mut reports = vec![];
        for job in jobs {
            let id = job.id.to_string();
            for mode in ["Backup", "Verify", "Audit"] {
                let row: Option<String> =
                    q.query_row(params![id, mode], |r| r.get(0)).optional()?;
                if let Some(row) = row {
                    reports.push(serde_json::from_str(&row)?);
                }
            }
        }
        Ok(reports)
    }

    pub fn events(
        &self,
        id: Uuid,
        level: Option<Level>,
        limit: u32,
        offset: u32,
    ) -> Result<Vec<Event>> {
        self.read_events(id, level, limit, offset as usize, None)
    }

    pub fn events_with_total(
        &self,
        id: Uuid,
        level: Option<Level>,
        limit: u32,
        offset: usize,
    ) -> Result<(Vec<Event>, usize)> {
        let mut total = 0;
        let items = self.read_events(id, level, limit, offset, Some(&mut total))?;
        Ok((items, total))
    }

    fn read_events(
        &self,
        id: Uuid,
        level: Option<Level>,
        limit: u32,
        offset: usize,
        total: Option<&mut usize>,
    ) -> Result<Vec<Event>> {
        let db = self.ledger()?;
        let tx = db.unchecked_transaction()?;
        let id = id.to_string();
        let level = level.map(|l| format!("{l:?}"));
        if let Some(count) = total {
            *count = tx
                .query_row(
                    "SELECT count(*) FROM events WHERE run=?1 AND (?2 IS NULL OR level=?2)",
                    params![id, level],
                    |row| row.get::<_, i64>(0),
                )?
                .try_into()?;
        }
        rows(
            &tx,
            "SELECT data FROM events WHERE run=?1 AND (?2 IS NULL OR level=?2) ORDER BY seq LIMIT ?3 OFFSET ?4",
            params![id, level, limit, i64::try_from(offset)?],
        )
    }

    pub fn active(&self) -> Result<Vec<Active>> {
        let mut db = self.ledger()?;
        const QUERY: &str = "SELECT state FROM active ORDER BY rowid";
        let current: Vec<Active> = rows(&db, QUERY, [])?;
        for entry in &current {
            let lock = self.lock_file(&entry.job.to_string())?;
            match lock.try_lock() {
                Err(TryLockError::WouldBlock) => continue,
                Err(TryLockError::Error(e)) => return Err(e.into()),
                Ok(()) => drop(lock),
            }
            // The owner finished or crashed after this snapshot. Only now
            // take a write lock. Recheck all leases under the transaction
            // so we cannot evict a new owner or rewrite a finished report.
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            self.reap(&tx)?;
            let fresh = rows(&tx, QUERY, [])?;
            tx.commit()?;
            return Ok(fresh);
        }
        Ok(current)
    }

    pub fn request(&self, id: Uuid, cmd: Request) -> Result<()> {
        let db = self.ledger()?;
        let n = db.execute(
            "UPDATE active SET request=?2 WHERE job=?1 AND request!='Cancel'",
            params![id.to_string(), format!("{cmd:?}")],
        )?;
        ensure!(
            n > 0,
            "Backup is no longer running or cancellation is pending"
        );
        Ok(())
    }

    fn reap(&self, db: &Connection) -> Result<()> {
        let jobs: Vec<Report> = rows(
            db,
            "SELECT r.report FROM runs r JOIN active a ON a.run=r.id",
            [],
        )?;
        for mut job in jobs {
            let lock = self.lock_file(&job.job.to_string())?;
            match lock.try_lock() {
                Err(TryLockError::WouldBlock) => continue,
                Err(TryLockError::Error(e)) => return Err(e.into()),
                Ok(()) => {}
            }
            job.ended = Some(Utc::now());
            job.outcome = Outcome::Interrupted;
            job.message = "Previous process stopped before the run finished".into();
            update_report(db, &job)?;
            db.execute("DELETE FROM active WHERE run=?1", [job.id.to_string()])?;
        }
        Ok(())
    }

    pub(crate) fn begin(
        &self,
        job: &Job,
        mode: Mode,
        automatic: bool,
        roots: Option<(&Path, &Path)>,
        limit: usize,
        control: Control,
    ) -> Result<(Report, Lease)> {
        let mut db = self.ledger()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        self.reap(&tx)?;
        let lock = self.lock_file(&job.id.to_string())?;
        lock.try_lock()
            .map_err(|_| Busy("This backup is already running".into()))?;
        let queue = &job.options.schedule.queue;
        let (src, dst) = roots
            .map(|(src, dst)| {
                (
                    src.to_string_lossy().into_owned(),
                    dst.to_string_lossy().into_owned(),
                )
            })
            .unwrap_or_default();
        {
            let mut stmt = tx.prepare("SELECT source,destination,queue FROM active")?;
            let mut active = stmt.query([])?;
            let mut count = 0;
            while let Some(row) = active.next()? {
                count += 1;
                if count >= limit {
                    return Err(Busy("All worker slots are occupied".into()).into());
                }
                let (a, b, q): (String, String, String) = (row.get(0)?, row.get(1)?, row.get(2)?);
                if !queue.is_empty() && *queue == q {
                    return Err(Busy(format!("Queue '{q}' is busy")).into());
                }
                if !dst.is_empty()
                    && !b.is_empty()
                    && (overlap(Path::new(&dst), Path::new(&b))
                        || overlap(Path::new(&dst), Path::new(&a))
                        || overlap(Path::new(&src), Path::new(&b)))
                {
                    return Err(Busy("A running backup uses an overlapping folder".into()).into());
                }
            }
        }
        let report = Report {
            id: Uuid::new_v4(),
            job: job.id,
            name: job.name.clone(),
            mode,
            automatic,
            started: Utc::now(),
            ended: None,
            outcome: Outcome::Running,
            message: "Starting".into(),
            stats: Summary::default(),
        };
        let state = Active {
            job: job.id,
            run: report.id,
            name: job.name.clone(),
            mode,
            progress: control.progress(),
        };
        let run = report.id.to_string();
        tx.execute(
            "INSERT INTO runs(id,job,started,report) VALUES(?1,?2,?3,?4)",
            params![
                run,
                job.id.to_string(),
                report.started.timestamp_millis(),
                serde_json::to_string(&report)?
            ],
        )?;
        tx.execute(
            "INSERT INTO active(job,run,source,destination,queue,state) VALUES(?1,?2,?3,?4,?5,?6)",
            params![
                job.id.to_string(),
                run,
                src,
                dst,
                queue,
                serde_json::to_string(&state)?
            ],
        )?;
        tx.commit()?;
        let (stop, rx) = crossbeam_channel::bounded::<()>(1);
        let pump = thread::Builder::new()
            .name("run-progress".into())
            .spawn(move || {
                let mut state = state;
                loop {
                    if !matches!(
                        rx.recv_timeout(Duration::from_millis(250)),
                        Err(crossbeam_channel::RecvTimeoutError::Timeout)
                    ) {
                        break;
                    }
                    state.progress = control.progress();
                    let Ok(body) = serde_json::to_string(&state) else {
                        continue;
                    };
                    let result = db.query_row(
                        "UPDATE active SET state=?1 WHERE run=?2 RETURNING request",
                        params![body, run],
                        |r| r.get::<_, String>(0),
                    );
                    if let Ok(command) = result {
                        match command.as_str() {
                            "Cancel" => control.cancel(),
                            "Pause" => control.pause(true),
                            "Resume" => control.pause(false),
                            _ => continue,
                        }
                        if command != "Cancel" {
                            let _ = db.execute(
                                "UPDATE active SET request='' WHERE run=?1 AND request=?2",
                                params![run, command],
                            );
                        }
                    }
                }
            })?;
        Ok((
            report,
            Lease {
                _lock: lock,
                stop,
                pump: Some(pump),
            },
        ))
    }

    pub(crate) fn finish(&self, report: &Report, job: &Job) -> Result<()> {
        let mut db = self.ledger()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        update_report(&tx, report)?;
        tx.execute("DELETE FROM active WHERE run=?1", [report.id.to_string()])?;
        let log = &job.options.logging;
        let id = job.id.to_string();
        if log.keep_runs > 0 {
            tx.execute("DELETE FROM runs WHERE id IN (SELECT id FROM runs WHERE job=?1 ORDER BY started DESC,rowid DESC LIMIT -1 OFFSET ?2) AND id!=?3",
                params![id,log.keep_runs,report.id.to_string()])?;
        }
        if log.keep_days > 0 {
            let cutoff = Utc::now()
                .timestamp_millis()
                .saturating_sub(log.keep_days as i64 * 86_400_000);
            tx.execute(
                "DELETE FROM runs WHERE job=?1 AND started<?2 AND id!=?3",
                params![id, cutoff, report.id.to_string()],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn version_evidence<T: DeserializeOwned>(
        &self,
        job: Uuid,
        key: &str,
    ) -> Result<Option<T>> {
        let data: Option<String> = self
            .ledger()?
            .query_row(
                "SELECT evidence FROM version_digests WHERE job=?1 AND version=?2",
                params![job.to_string(), key],
                |r| r.get(0),
            )
            .optional()?;
        Ok(data.map(|s| serde_json::from_str(&s)).transpose()?)
    }

    pub(crate) fn trigger<T: DeserializeOwned + Default>(&self, id: Uuid) -> Result<T> {
        let s: Option<String> = self
            .ledger()?
            .query_row(
                "SELECT state FROM triggers WHERE job=?1",
                [id.to_string()],
                |r| r.get(0),
            )
            .optional()?;
        Ok(s.map(|s| serde_json::from_str(&s))
            .transpose()?
            .unwrap_or_default())
    }

    pub(crate) fn save_trigger(&self, id: Uuid, state: &impl Serialize) -> Result<()> {
        self.ledger()?.execute(
            "INSERT OR REPLACE INTO triggers(job,state) VALUES(?1,?2)",
            params![id.to_string(), serde_json::to_string(state)?],
        )?;
        Ok(())
    }
}

fn update_report(db: &Connection, r: &Report) -> Result<()> {
    db.execute(
        "UPDATE runs SET report=?1 WHERE id=?2",
        params![serde_json::to_string(r)?, r.id.to_string()],
    )?;
    Ok(())
}

pub(crate) struct Lease {
    _lock: File,
    stop: crossbeam_channel::Sender<()>,
    pump: Option<thread::JoinHandle<()>>,
}
impl Drop for Lease {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        if let Some(thread) = self.pump.take() {
            let _ = thread.join();
        }
    }
}

/// Bounded batching keeps SQLite off the hot path for most log entries.
pub(crate) struct Journal {
    run: String,
    writer: Mutex<(Ledger, Vec<Event>)>,
    limit: u64,
    count: AtomicU64,
    errors: AtomicU64,
    warnings: AtomicU64,
}
impl Journal {
    pub fn new(home: &Home, report: &Report, limit: u64) -> Result<Self> {
        Ok(Self {
            run: report.id.to_string(),
            writer: Mutex::new((home.ledger()?, Vec::new())),
            limit,
            count: AtomicU64::new(0),
            errors: AtomicU64::new(0),
            warnings: AtomicU64::new(0),
        })
    }
    pub fn add(
        &self,
        phase: Phase,
        level: Level,
        path: &str,
        message: impl Into<String>,
    ) -> Result<()> {
        if level == Level::Error {
            self.errors.fetch_add(1, Ordering::Relaxed);
        }
        if level == Level::Warning {
            self.warnings.fetch_add(1, Ordering::Relaxed);
        }
        if level == Level::Info
            && self.limit != 0
            && self.count.fetch_add(1, Ordering::Relaxed) >= self.limit
        {
            return Ok(());
        }
        let mut w = self.writer.lock();
        w.1.push(Event {
            at: Utc::now(),
            phase,
            level,
            path: path.into(),
            message: message.into(),
        });
        if w.1.len() >= 128 || level == Level::Error {
            Self::write(&self.run, &mut w)?;
        }
        Ok(())
    }
    pub fn record_version(&self, job: Uuid, key: &str, evidence: &impl Serialize) -> Result<()> {
        let w = self.writer.lock();
        let data = serde_json::to_string(evidence)?;
        let id = job.to_string();
        let changed = w.0.execute(
            "INSERT INTO version_digests(job,version,evidence) VALUES(?1,?2,?3)
            ON CONFLICT(job,version) DO NOTHING",
            params![id, key, data],
        )?;
        if changed == 0 {
            let prev: String = w.0.query_row(
                "SELECT evidence FROM version_digests WHERE job=?1 AND version=?2",
                params![id, key],
                |r| r.get(0),
            )?;
            ensure!(
                prev == data,
                "The previously recorded version changed during a retry"
            );
        }
        Ok(())
    }
    pub fn forget_version(&self, job: Uuid, key: &str) -> Result<()> {
        self.writer.lock().0.execute(
            "DELETE FROM version_digests WHERE job=?1 AND version=?2",
            params![job.to_string(), key],
        )?;
        Ok(())
    }
    pub fn flush(&self) -> Result<()> {
        Self::write(&self.run, &mut self.writer.lock())
    }
    pub fn errors(&self) -> u64 {
        self.errors.load(Ordering::Relaxed)
    }
    pub fn warnings(&self) -> u64 {
        self.warnings.load(Ordering::Relaxed)
    }
    fn write(run: &str, (db, events): &mut (Ledger, Vec<Event>)) -> Result<()> {
        if events.is_empty() {
            return Ok(());
        }
        let tx = db.transaction()?;
        {
            let mut stmt =
                tx.prepare_cached("INSERT INTO events(run,level,data) VALUES(?1,?2,?3)")?;
            for e in events.iter() {
                stmt.execute(params![
                    run,
                    format!("{:?}", e.level),
                    serde_json::to_string(e)?
                ])
                .context("Write backup log")?;
            }
        }
        tx.commit()?;
        events.clear();
        Ok(())
    }
}
