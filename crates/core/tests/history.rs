mod common;
use common::Sandbox;
use harbor_core::{HistoryFilter, Mode, Outcome};

#[test]
fn history_filters_job_and_mode_before_paging_and_preserves_unicode() {
    let mut f = Sandbox::new();
    f.job.name = "Épreuves".into();
    f.put("file", "one");
    let backup = f.backup();
    let preview = f.ok(Mode::Preview);
    let clean = f.ok(Mode::Audit);
    f.seed("file", "two");
    let issue = f.run(Mode::Verify);
    assert_eq!(issue.outcome, Outcome::Failed);

    let mut other = f.job.clone();
    other.id = harbor_core::Uuid::new_v4();
    other.name = "Unrelated".into();
    f.home
        .run(&other, Mode::Preview, Default::default())
        .unwrap();
    let (last, total) = f
        .home
        .filtered_history_with_total(Some(f.job.id), HistoryFilter::All, "", 3, 3)
        .unwrap();
    assert_eq!(total, 4);
    assert_eq!(last, [backup.clone()]);
    let (first, total) = f
        .home
        .filtered_history_with_total(None, HistoryFilter::Verifications, "éP", 1, 0)
        .unwrap();
    assert_eq!(total, 2);
    assert_eq!(first, [issue.clone()]);
    let errors = Some(harbor_core::Level::Error);
    let expected = f.home.events(issue.id, errors, 100, 0).unwrap();
    let (events, total) = f
        .home
        .events_with_total(issue.id, errors, 1, expected.len())
        .unwrap();
    assert_eq!(total, expected.len());
    assert!(events.is_empty());
    let page = |filter, name, skip| {
        f.home
            .filtered_history(None, filter, name, 1, skip)
            .unwrap()
    };
    assert_eq!(page(HistoryFilter::All, "", 0)[0].job, other.id);
    assert_eq!(page(HistoryFilter::Backups, "éP", 0), [backup]);
    assert_eq!(page(HistoryFilter::Previews, "ÉPR", 0), [preview]);
    assert_eq!(page(HistoryFilter::Verifications, "épreuves", 1), [clean]);
    assert_eq!(page(HistoryFilter::Issues, "", 0), [issue]);
    assert!(page(HistoryFilter::Issues, "", 1).is_empty());
    assert!(page(HistoryFilter::All, "unknown", 0).is_empty());
    let previous = f.home.history(Some(f.job.id), 50, 0).unwrap();
    assert_eq!(previous.len(), 4);
    assert!(previous.iter().all(|r| r.job == f.job.id));
    assert!(f.home.history(None, 0, 0).unwrap().is_empty());
}

#[test]
fn cold_profile_with_parallel_backups_and_independent_status_readers() {
    use harbor_core::{Home, Uuid};
    use std::{sync::Barrier, thread};
    let s = Sandbox::new();
    s.put("reports/document", "independent sample");
    let start = Barrier::new(5);
    thread::scope(|scope| {
        let gate = &start;
        for i in 0..2 {
            let writer = Home::open(s.home.path()).unwrap();
            let mut job = s.job.clone();
            job.id = Uuid::new_v4();
            job.name = format!("Job {i}");
            job.options.schedule.queue = format!("Queue {i}");
            job.destination = s
                .root
                .path()
                .join(format!("separate-{i}"))
                .to_str()
                .unwrap()
                .into();
            scope.spawn(move || {
                gate.wait();
                for run in 0..6 {
                    let r = writer.run(&job, Mode::Backup, Default::default()).unwrap();
                    assert!(r.successful(), "{r:?}");
                    assert_eq!(r.stats.completed, u64::from(run == 0));
                }
            });
        }
        for _ in 0..3 {
            let reader = Home::open(s.home.path()).unwrap();
            scope.spawn(move || {
                gate.wait();
                for _ in 0..80 {
                    let active = reader.active().unwrap();
                    assert!(active.len() <= 2);
                    for a in active {
                        let report = reader.report(a.run).unwrap().unwrap();
                        assert_eq!(report.job, a.job);
                        assert_ne!(report.outcome, Outcome::Interrupted);
                    }
                    for report in reader.history(None, 5, 0).unwrap() {
                        assert!(report.successful() || report.outcome == Outcome::Running);
                    }
                    thread::yield_now();
                }
            });
        }
    });
    assert!(s.home.active().unwrap().is_empty());
    let reports = s.home.history(None, 20, 0).unwrap();
    assert_eq!(reports.len(), 12);
    assert!(reports.iter().all(|r| r.successful() && r.ended.is_some()));
    let db = rusqlite::Connection::open(s.home.path().join("history.sqlite3")).unwrap();
    let result: String = db
        .query_row("PRAGMA integrity_check", [], |r| r.get(0))
        .unwrap();
    assert_eq!(result, "ok");
    assert!(
        !db.prepare("PRAGMA foreign_key_check")
            .unwrap()
            .exists([])
            .unwrap()
    );
}
