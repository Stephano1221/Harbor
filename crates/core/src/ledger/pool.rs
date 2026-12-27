//! Reuse per-profile history connections. Continually opening and closing the
//! last WAL handle during status polling can race a worker starting a write.
//! A checked-out connection belongs to one operation. The pool mutex is
//! never held over a transaction or while waiting for a database lock.
use crate::Home;
use anyhow::{Context, Result};
use parking_lot::Mutex;
use rusqlite::Connection;
use std::{
    ops::{Deref, DerefMut},
    sync::Arc,
};

const MAX_IDLE: usize = 8;

#[derive(Clone, Debug, Default)]
pub(crate) struct Pool(Arc<Mutex<Vec<Connection>>>);

pub(crate) struct Ledger {
    db: Option<Connection>,
    pool: Pool,
}

impl Home {
    pub(crate) fn ledger(&self) -> Result<Ledger> {
        let pool = self.history_pool.clone();
        let idle = pool.0.lock().pop();
        let db = match idle {
            Some(db) => db,
            None => {
                // Two processes racing to change a brand-new file from the
                // default journal to WAL can both get a read lock and fail
                // to upgrade it. Serialize the initial connection setup, not
                // normal reads, writes or use of already-open connections.
                let setup = self.lock_file("history-init")?;
                setup.lock().context("Lock history initialization")?;
                let db = super::connect(&self.path().join("history.sqlite3"))
                    .context("Open the history database")?;
                db.execute_batch(include_str!("../ledger.sql"))
                    .context("Initialize the history schema")?;
                db
            }
        };
        Ok(Ledger { db: Some(db), pool })
    }
}

impl Deref for Ledger {
    type Target = Connection;
    fn deref(&self) -> &Self::Target {
        self.db.as_ref().expect("checked-out connection")
    }
}

impl DerefMut for Ledger {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.db.as_mut().expect("checked-out connection")
    }
}

impl Drop for Ledger {
    fn drop(&mut self) {
        if let Some(db) = self.db.take()
            && db.is_autocommit()
        {
            let mut idle = self.pool.0.lock();
            if idle.len() < MAX_IDLE {
                idle.push(db);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Control, Job, Mode, Outcome};

    #[test]
    fn live_status_reads_while_another_connection_holds_the_write_lock() {
        let temp = tempfile::tempdir().unwrap();
        let home = Home::open(temp.path()).unwrap();
        let job = Job::default();
        let (mut report, lease) = home
            .begin(&job, Mode::Backup, false, None, 2, Control::default())
            .unwrap();
        let reader = Home::open(temp.path()).unwrap();
        assert_eq!(reader.active().unwrap()[0].run, report.id);
        let db = home.ledger().unwrap();
        db.execute_batch("BEGIN IMMEDIATE").unwrap();
        // A read must succeed before the writer commits.
        assert_eq!(reader.active().unwrap()[0].run, report.id);
        assert_eq!(
            reader.history(None, 1, 0).unwrap()[0].outcome,
            Outcome::Running
        );
        db.execute_batch("ROLLBACK").unwrap();
        report.outcome = Outcome::Success;
        home.finish(&report, &job).unwrap();
        drop(lease);
        assert!(reader.active().unwrap().is_empty());
    }

    #[test]
    fn connections_with_open_transactions_are_discarded() {
        let temp = tempfile::tempdir().unwrap();
        let home = Home::open(temp.path()).unwrap();
        let writer = home.ledger().unwrap();
        writer
            .execute_batch("BEGIN IMMEDIATE; INSERT INTO triggers VALUES('test','pending')")
            .unwrap();
        drop(writer);
        let reader = home.ledger().unwrap();
        assert!(reader.is_autocommit());
        assert!(
            !reader
                .prepare("SELECT 1 FROM triggers")
                .unwrap()
                .exists([])
                .unwrap()
        );
    }
}
