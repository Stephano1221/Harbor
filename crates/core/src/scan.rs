//! Directory workers feed a single SQLite writer. File payloads never enter
//! the channel. Incomplete enumeration fails the entire scan before mutation.
use crate::{
    Level, Mode, Phase, Summary,
    config::{Compare, Links},
    context::Run,
    filter::Filters,
    fsops::{digest, modified, time_value, unchanged, validate_follow},
    index::{self, Index, Item, Kind, Side},
    paths::{self, PRIVATE, within},
};
use anyhow::{Context, Result, bail, ensure};
use crossbeam_channel::{Sender, bounded};
use harbor_platform as os;
use parking_lot::{Condvar, Mutex};
use std::{
    collections::VecDeque,
    fs,
    path::{Path, PathBuf},
    thread,
};

#[derive(Debug)]
struct Directory {
    path: PathBuf,
    rel: String,
    depth: usize,
    /// Only populated in follow mode. Sibling links to the same folder are
    /// legal. A link back up its own ancestor chain is a cycle.
    ancestors: Vec<PathBuf>,
}

struct Pending {
    work: VecDeque<Directory>,
    busy: usize,
    closed: bool,
}
struct Queue {
    state: Mutex<Pending>,
    changed: Condvar,
}
impl Queue {
    fn new(root: &Path, follow: bool) -> Self {
        let task = Directory {
            path: root.into(),
            rel: String::new(),
            depth: 0,
            ancestors: if follow {
                vec![root.into()]
            } else {
                Vec::new()
            },
        };
        Self {
            state: Mutex::new(Pending {
                work: VecDeque::from([task]),
                busy: 0,
                closed: false,
            }),
            changed: Condvar::new(),
        }
    }
    fn pop(&self) -> Option<Directory> {
        let mut q = self.state.lock();
        loop {
            if q.closed {
                return None;
            }
            if let Some(task) = q.work.pop_back() {
                q.busy += 1;
                return Some(task);
            }
            if q.busy == 0 {
                return None;
            }
            self.changed.wait(&mut q);
        }
    }
    fn push(&self, d: Directory) {
        self.state.lock().work.push_back(d);
        self.changed.notify_one();
    }
    fn finish(&self, ok: bool) {
        let mut q = self.state.lock();
        q.busy -= 1;
        q.closed |= !ok;
        if q.closed || q.busy == 0 {
            self.changed.notify_all();
        }
    }
    fn stop(&self) {
        self.state.lock().closed = true;
        self.changed.notify_all();
    }
}

enum Found {
    Item(Side, Item),
    Skipped,
    Failed(anyhow::Error),
}

struct Tree<'a> {
    run: &'a Run<'a>,
    side: Side,
    filters: &'a Filters,
    queue: Queue,
    index_path: &'a Path,
    namespace: &'a str,
    now: i64,
}

impl Tree<'_> {
    fn worker(&self, tx: &Sender<Found>) -> Result<()> {
        let x = &self.run.job.options.execution;
        let _worker = os::worker_scope(&x.affinity, x.low_priority, false)?;
        let cache = index::reader(self.index_path)?;
        let mut buf = vec![0u8; 256 * 1024];
        while let Some(dir) = self.queue.pop() {
            let result = self.directory(dir, tx, &cache, &mut buf);
            self.queue.finish(result.is_ok());
            result?;
        }
        Ok(())
    }

    fn skip(&self, rel: &str, reason: &str, tx: &Sender<Found>) -> Result<()> {
        if self.run.job.options.logging.log_skipped {
            self.run.log.add(Phase::Scan, Level::Info, rel, reason)?;
        }
        tx.send(Found::Skipped)
            .map_err(|_| anyhow::anyhow!("Index writer stopped"))?;
        Ok(())
    }

    fn directory(
        &self,
        dir: Directory,
        tx: &Sender<Found>,
        cache: &rusqlite::Connection,
        buf: &mut [u8],
    ) -> Result<()> {
        let run = self.run;
        let o = &run.job.options;
        let s = &o.scan;
        run.ctl.checkpoint()?;
        run.ctl.path(&dir.rel);
        let source = self.side == Side::Source;
        let mut items = run.retry(Phase::Scan, &dir.rel, || {
            fs::read_dir(&dir.path).with_context(|| format!("Enumerate {}", dir.path.display()))
        })?;
        for result in &mut items {
            run.ctl.checkpoint()?;
            if self.queue.state.lock().closed {
                break;
            }
            let d = result
                .with_context(|| format!("Read directory entry in {}", dir.path.display()))?;
            let name = d.file_name().into_string().map_err(|_| {
                anyhow::anyhow!(
                    "File name is not valid Unicode under {}",
                    dir.path.display()
                )
            })?;
            if name.eq_ignore_ascii_case(PRIVATE) {
                if source && dir.depth == 0 {
                    bail!(
                        "The source contains a reserved {PRIVATE} folder. Select a narrower source"
                    );
                }
                if dir.depth != 0 {
                    self.skip(&format!("{}/{}", dir.rel, name), "Reserved Harbor data", tx)?;
                }
                continue;
            }
            let rel = if dir.rel.is_empty() {
                name.clone()
            } else {
                format!("{}/{}", dir.rel, name)
            };
            paths::relative(&rel)?;
            if source && self.filters.blocked(&rel) {
                bail!("Blocked pattern matched source path '{rel}'");
            }
            if self.filters.excluded(&rel)
                || (s.skip_system_folders
                    && dir.depth == 0
                    && [
                        "$Recycle.Bin",
                        "System Volume Information",
                        "Recovery",
                        "$Windows.~BT",
                    ]
                    .iter()
                    .any(|n| name.eq_ignore_ascii_case(n)))
            {
                self.skip(&rel, "Excluded by rule", tx)?;
                continue;
            }
            let mut path = d.path();
            if source && within(&run.roots.source.join(&rel), &run.roots.home) {
                self.skip(&rel, "Harbor application state", tx)?;
                continue;
            }
            let mut m = run.retry(Phase::Scan, &rel, || {
                fs::symlink_metadata(&path).with_context(|| format!("Inspect {}", path.display()))
            })?;
            let bits = os::attributes(&m);
            if (s.skip_hidden && bits & 2 != 0)
                || (s.skip_system && bits & 4 != 0)
                || (s.skip_temporary && bits & 0x100 != 0)
                || (s.skip_offline && bits & (0x1000 | 0x40000 | 0x400000) != 0)
            {
                self.skip(&rel, "Skipped file attributes", tx)?;
                continue;
            }
            let mut target = None;
            if os::is_redirect(&m) {
                match (s.links, source) {
                    (Links::Skip, _) | (Links::Follow, false) => {
                        self.skip(&rel, "Skipped reparse point", tx)?;
                        continue;
                    }
                    (Links::Preserve, _) => {
                        let link = fs::read_link(&path)
                            .with_context(|| format!("Unsupported reparse point: {rel}"))?;
                        target = Some(
                            link.into_os_string()
                                .into_string()
                                .map_err(|_| anyhow::anyhow!("Invalid link target for {rel}"))?,
                        );
                    }
                    (Links::Follow, true) => {
                        path = path
                            .canonicalize()
                            .with_context(|| format!("Resolve link '{rel}'"))?;
                        validate_follow(run, &path, &rel)?;
                        m = fs::metadata(&path)?;
                    }
                }
            }
            let kind = if target.is_some() {
                if os::is_directory_link(&m) {
                    Kind::FolderLink
                } else {
                    Kind::FileLink
                }
            } else if m.is_dir() {
                Kind::Folder
            } else if m.is_file() {
                Kind::File
            } else {
                self.skip(&rel, "Unsupported entry", tx)?;
                continue;
            };
            let time = modified(&m)?;
            let age = self
                .now
                .saturating_sub(time.div_euclid(1_000_000_000))
                .max(0) as u64;
            let outside_limits = kind == Kind::File
                && (m.len() < s.min_bytes
                    || (s.max_bytes > 0 && m.len() > s.max_bytes)
                    || age < s.min_age_secs
                    || (s.max_age_days > 0 && age > u64::from(s.max_age_days) * 86400));
            if kind != Kind::Folder && (!self.filters.included(&rel) || (source && outside_limits))
            {
                self.skip(&rel, "Outside selection", tx)?;
                continue;
            }
            let t = &o.transfer;
            let metadata = run.mode != Mode::Verify
                && o.plan.refresh_metadata
                && !kind.link()
                && (kind != Kind::Folder || t.directory_metadata);
            let created = if metadata && t.created && cfg!(windows) && !o.destination_device.samba {
                Some(time_value(m.created()?))
            } else {
                None
            };
            let accessed = if metadata && t.accessed {
                Some(time_value(m.accessed()?))
            } else {
                None
            };
            let permissions = if metadata && t.permissions {
                let acl = run.retry(Phase::Scan, &rel, || {
                    os::permissions_bytes(&path)
                        .with_context(|| format!("Read permissions for {rel}"))
                })?;
                Some(blake3::hash(&acl).to_hex().to_string())
            } else {
                None
            };
            let mut item = Item {
                path: rel.clone(),
                kind,
                bytes: if kind == Kind::File { m.len() } else { 0 },
                modified: time,
                created,
                accessed,
                permissions,
                attrs: os::attributes(&m),
                identity: None,
                digest: None,
                target,
                cached_at: None,
                outside_limits,
            };
            if kind == Kind::Folder && (s.max_depth == 0 || dir.depth + 1 < s.max_depth) {
                let mut ancestors = dir.ancestors.clone();
                if !ancestors.is_empty() {
                    ensure!(
                        !ancestors
                            .iter()
                            .any(|a| paths::folded(a) == paths::folded(&path)),
                        "Link cycle at {rel}"
                    );
                    ancestors.push(path.clone());
                }
                self.queue.push(Directory {
                    path: path.clone(),
                    rel: rel.clone(),
                    depth: dir.depth + 1,
                    ancestors,
                });
            }
            if kind == Kind::File {
                item.identity = os::identity(&path);
                let hash = run.mode == Mode::Verify
                    || o.plan.comparison != Compare::Metadata
                    || o.transfer.streams;
                let cached = hash
                    && run.mode != Mode::Verify
                    && s.cache
                    && o.plan.comparison == Compare::Cached;
                if cached
                    && let Some((v, time)) =
                        index::read_cache(cache, self.namespace, self.side, &item, run.job)?
                {
                    item.digest = Some(v);
                    item.cached_at = Some(time);
                }
                if hash && item.digest.is_none() {
                    item.digest = Some(run.retry(Phase::Scan, &rel, || {
                        digest(&path, o.transfer.streams, run.ctl, buf)
                            .with_context(|| format!("Hash {}", path.display()))
                    })?);
                    unchanged(&path, Some(&item))?;
                }
            }
            tx.send(Found::Item(self.side, item))
                .map_err(|_| anyhow::anyhow!("Index writer stopped"))?;
        }
        Ok(())
    }
}

pub(crate) fn scan(run: &Run<'_>, index: &Index, stats: &mut Summary) -> Result<()> {
    let opts = &run.job.options;
    let filters = Filters::new(opts)?;
    let now = chrono::Utc::now().timestamp();
    let mut trees = vec![Tree {
        run,
        side: Side::Source,
        filters: &filters,
        queue: Queue::new(run.source, opts.scan.links == Links::Follow),
        index_path: &index.path,
        namespace: &index.namespace,
        now,
    }];
    if run.roots.destination.try_exists()? {
        let root = &run.roots.destination;
        trees.push(Tree {
            run,
            side: Side::Destination,
            filters: &filters,
            queue: Queue::new(root, false),
            index_path: &index.path,
            namespace: &index.namespace,
            now,
        });
    }
    let write = index.db.unchecked_transaction()?;
    for group in trees.chunks(if opts.scan.parallel_roots { 2 } else { 1 }) {
        thread::scope(|scope| -> Result<()> {
            let (tx, rx) = bounded(opts.scan.buffer_entries);
            for tree in group {
                for _ in 0..opts.scan.threads {
                    let tx = tx.clone();
                    scope.spawn(move || {
                        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            tree.worker(&tx)
                        }))
                        .unwrap_or_else(|_| Err(anyhow::anyhow!("Scanner worker panicked")));
                        if let Err(e) = result {
                            tree.queue.stop();
                            let _ = tx.send(Found::Failed(e));
                        }
                    });
                }
            }
            drop(tx);
            for msg in rx {
                match msg {
                    Found::Skipped => stats.skipped += 1,
                    Found::Failed(e) => return Err(e),
                    Found::Item(side, item) => {
                        Index::put(&write, side, &item, run.job)?;
                        if item.kind != Kind::Folder {
                            if side == Side::Source {
                                stats.source_files += 1;
                                stats.source_bytes += item.bytes;
                            } else if !item.outside_limits {
                                stats.destination_files += 1;
                            }
                        }
                        if item.cached_at.is_some() {
                            stats.cache_hits += 1;
                        }
                        run.ctl.advance(1, item.bytes);
                    }
                }
            }
            Ok(())
        })?;
    }
    write.commit()?;
    index.publish_cache(run.job)?;
    run.log.add(
        Phase::Scan,
        Level::Info,
        "",
        format!(
            "{} source files, {} destination files, {} cached hashes, {} skipped entries",
            stats.source_files, stats.destination_files, stats.cache_hits, stats.skipped
        ),
    )?;
    Ok(())
}
