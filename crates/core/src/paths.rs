//! Root resolution and path confinement. No untrusted relative path from a
//! scan, configuration, archive or database goes through a blind Path::join.
use crate::config::{Endpoint, Job};
use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, Local};
use harbor_platform as os;
use std::{
    env, fs, io,
    path::{Component, Path, PathBuf},
};

pub(crate) const PRIVATE: &str = ".harbor-data";

pub(crate) fn is_private(path: &Path) -> bool {
    path.components()
        .any(|component| component.as_os_str().eq_ignore_ascii_case(PRIVATE))
}

pub fn relative(value: &str) -> Result<PathBuf> {
    ensure!(
        !value.is_empty() && !value.contains('\0') && !value.starts_with(['\\', '/']),
        "Expected a relative file name: {value}"
    );
    let mut path = PathBuf::new();
    for part in value.split(['\\', '/']) {
        ensure!(
            !part.is_empty() && !matches!(part, "." | "..") && !part.contains(':'),
            "Unsafe relative name: {value}"
        );
        #[cfg(windows)]
        ensure!(
            !part.ends_with([' ', '.'])
                && !part.contains(['*', '?', '"', '<', '>', '|'])
                && !part.chars().any(char::is_control),
            "Ambiguous Windows path component: {part}"
        );
        path.push(part);
    }
    ensure!(
        path.components().all(|c| matches!(c, Component::Normal(_))),
        "Unsafe relative path: {value}"
    );
    Ok(path)
}

pub fn expand(pattern: &str, job: &Job, now: DateTime<Local>) -> Result<PathBuf> {
    let mut s = String::new();
    let mut rest = pattern;
    while let Some(start) = rest.find("${") {
        s.push_str(&rest[..start]);
        let (key, tail) = rest[start + 2..]
            .split_once('}')
            .context("Unclosed dynamic path variable")?;
        let val = match key {
            "date" => now.format("%Y-%m-%d").to_string(),
            "year" => now.format("%Y").to_string(),
            "month" => now.format("%m").to_string(),
            "day" => now.format("%d").to_string(),
            "weekday" => now.format("%u").to_string(),
            "hour" => now.format("%H").to_string(),
            "minute" => now.format("%M").to_string(),
            "job" => {
                relative(&job.name)?;
                ensure!(
                    !job.name.contains(['/', '\\']),
                    "Job name cannot be used as a directory"
                );
                job.name.clone()
            }
            "id" => job.id.to_string(),
            "computer" => env::var("COMPUTERNAME").or_else(|_| env::var("HOSTNAME"))?,
            _ if key.starts_with("env:") => {
                env::var(&key[4..]).with_context(|| format!("Undefined variable {key}"))?
            }
            _ => bail!("Unknown path variable {{{key}}}"),
        };
        ensure!(!val.is_empty(), "Empty path variable {{{key}}}");
        s.push_str(&val);
        rest = tail;
    }
    s.push_str(rest);
    let path = PathBuf::from(s);
    ensure!(
        path.is_absolute() && !path.components().any(|c| matches!(c, Component::ParentDir)),
        "Use an absolute folder with no '..' components: {}",
        path.display()
    );
    #[cfg(windows)]
    {
        use std::path::Prefix::*;
        ensure!(
            matches!(path.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(), Disk(_)|VerbatimDisk(_)|UNC(_,_)|VerbatimUNC(_,_))),
            "Use a drive letter or UNC share"
        );
        for component in path.components() {
            if let Component::Normal(name) = component {
                relative(name.to_str().context("Invalid path text")?)?;
            }
        }
    }
    Ok(path)
}

/// Resolve existing symlinks, short Windows names and mount aliases before
/// comparing roots. Never create missing destination components during a plan.
pub(crate) fn canonical(path: &Path) -> Result<PathBuf> {
    let mut cursor = path;
    while !cursor.try_exists()? {
        ensure!(
            fs::symlink_metadata(cursor).is_err(),
            "Broken link: {}",
            cursor.display()
        );
        cursor = cursor.parent().context("Volume or share is unavailable")?;
    }
    ensure!(cursor.is_dir(), "Not a directory: {}", cursor.display());
    Ok(cursor.canonicalize()?.join(path.strip_prefix(cursor)?))
}

pub(crate) fn folded(path: &Path) -> String {
    let s = path.to_string_lossy().replace('\\', "/");
    let name = if let Some(unc) = s.strip_prefix("//?/UNC/") {
        format!("//{unc}")
    } else {
        s.trim_start_matches("//?/").to_owned()
    };
    name.trim_end_matches('/').to_lowercase()
}
pub(crate) fn within(path: &Path, root: &Path) -> bool {
    let (p, r) = (folded(path), folded(root));
    p == r || p.strip_prefix(&r).is_some_and(|s| s.starts_with('/'))
}
pub(crate) fn overlap(a: &Path, b: &Path) -> bool {
    within(a, b) || within(b, a)
}

pub(crate) fn entry(path: &Path) -> Result<Option<fs::Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(m) => Ok(Some(m)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("Inspect {}", path.display())),
    }
}

/// Check each existing parent, including the root. A link may be the leaf of
/// an operation (to preserve it), never the directory that receives a write.
pub(crate) fn checked(root: &Path, rel: &str) -> Result<PathBuf> {
    let rel = relative(rel)?;
    let mut current = root.to_owned();
    for part in rel.components() {
        if let Some(m) = entry(&current)? {
            ensure!(
                m.is_dir() && !os::is_redirect(&m),
                "Refusing to traverse {}",
                current.display()
            );
        }
        current.push(part);
    }
    Ok(current)
}

pub(crate) fn make_dir(root: &Path, rel: &str) -> Result<PathBuf> {
    let path = checked(root, rel)?;
    fs::create_dir_all(&path).with_context(|| format!("Create {}", path.display()))?;
    let m = fs::symlink_metadata(&path)?;
    ensure!(
        m.is_dir() && !os::is_redirect(&m),
        "Unsafe directory: {}",
        path.display()
    );
    Ok(path)
}

pub fn endpoint(
    pattern: &str,
    device: &Endpoint,
    job: &Job,
    now: DateTime<Local>,
) -> Result<PathBuf> {
    let p = expand(pattern, job, now)?;
    os::authenticate(&p, &device.credential)?;
    os::resolve_volume(&p, &device.volume, device.track_letter)
}

/// Hash an existing regular file without following a link at the leaf.
pub fn file_hash(path: &Path) -> Result<blake3::Hash> {
    let m = fs::symlink_metadata(path)?;
    ensure!(
        m.is_file() && !os::is_redirect(&m),
        "Choose a regular file: {}",
        path.display()
    );
    Ok(blake3::Hasher::new()
        .update_reader(fs::File::open(path)?)?
        .finalize())
}

pub fn marker_digest(job: &Job, source: bool) -> Result<String> {
    let (pattern, device) = if source {
        (&job.source, &job.options.source_device)
    } else {
        (&job.destination, &job.options.destination_device)
    };
    let root = endpoint(pattern, device, job, Local::now())?.canonicalize()?;
    let path = checked(&root, &device.marker)?;
    Ok(file_hash(&path)?.to_hex().to_string())
}

pub fn check_marker(root: &Path, opts: &Endpoint) -> Result<()> {
    if opts.marker.is_empty() {
        return Ok(());
    }
    let p = checked(root, &opts.marker)?;
    let m = entry(&p)?.with_context(|| format!("Required marker missing: {}", p.display()))?;
    ensure!(
        m.is_file() && !os::is_redirect(&m),
        "Invalid marker {}",
        p.display()
    );
    if !opts.marker_hash.is_empty() {
        let actual = file_hash(&p)?;
        ensure!(
            actual == blake3::Hash::from_hex(&opts.marker_hash)?,
            "Canary changed: {}",
            p.display()
        );
    }
    Ok(())
}

/// A serial is captured even when the user did not explicitly pin a drive.
/// Keys on pinned devices are relative to the volume, so a new drive letter
/// does not invalidate the manifest of files managed by this job.
#[derive(Debug, Clone)]
struct Location {
    serial: Option<String>,
    directory_id: Option<String>,
    anchor: PathBuf,
    created_id: std::sync::OnceLock<Option<String>>,
    remote: bool,
    scope: String,
}

pub(crate) fn directory_id(path: &Path) -> Option<String> {
    #[cfg(windows)]
    {
        // Directory change time varies with the children, but its file ID
        // remains stable if the same directory is still mounted.
        let key = os::identity(path)?;
        Some(key.rsplit_once(':')?.0.to_owned())
    }
    #[cfg(not(windows))]
    {
        use std::os::unix::fs::MetadataExt;
        let m = path.metadata().ok()?;
        Some(format!("{}:{}", m.dev(), m.ino()))
    }
}

impl Location {
    fn sample(path: &Path, device: &Endpoint) -> Self {
        let anchor = path
            .ancestors()
            .find(|p| p.is_dir())
            .unwrap_or(path)
            .to_owned();
        let volume = os::volume(&anchor).ok();
        let remote = volume.as_ref().is_some_and(|v| v.remote);
        let scope = if !device.volume.is_empty() && device.track_letter && !remote {
            let relative: PathBuf = path.components().skip(2).collect();
            format!(
                "volume/{}/{}",
                device.volume.to_uppercase(),
                folded(&relative)
            )
        } else {
            folded(path)
        };
        let serial = volume.map(|v| v.serial);
        // Redirectors do not always provide stable directory file IDs.
        let directory_id = if remote { None } else { directory_id(&anchor) };
        Self {
            serial,
            directory_id,
            scope,
            anchor,
            created_id: std::sync::OnceLock::new(),
            remote,
        }
    }

    fn key(&self) -> String {
        blake3::hash(format!("{}\0{}", self.scope, self.serial.as_deref().unwrap_or("")).as_bytes())
            .to_hex()
            .to_string()
    }

    fn validate(&self, path: &Path, device: &Endpoint, allow_missing: bool) -> Result<()> {
        // A new destination may have several missing ancestors. Keep checking
        // the existing ancestor that was sampled before the scan until the
        // destination has been created and its own file ID captured.
        let new_root = self.anchor != path && self.created_id.get().is_none();
        if new_root {
            ensure!(
                allow_missing && entry(path)?.is_none(),
                "Destination appeared or changed during the scan: {}",
                path.display()
            );
        }
        let existing = if new_root {
            self.anchor.as_path()
        } else {
            path
        };
        ensure!(
            existing.is_dir(),
            "A backup folder disconnected: {}",
            existing.display()
        );
        ensure!(
            canonical(path)? == path,
            "A backup folder was redirected: {}",
            path.display()
        );
        if let Some(serial) = &self.serial {
            ensure!(
                os::volume(existing)?.serial == *serial,
                "Volume changed during backup: {}",
                path.display()
            );
        }
        if let Some(id) = self.created_id.get().unwrap_or(&self.directory_id) {
            ensure!(
                directory_id(existing).as_ref() == Some(id),
                "Folder was replaced during backup: {}",
                existing.display()
            );
        }
        os::resolve_volume(existing, &device.volume, false)?;
        check_marker(path, device)
    }
}

#[derive(Debug, Clone)]
pub struct Roots {
    pub source: PathBuf,
    pub destination: PathBuf,
    pub(crate) home: PathBuf,
    pub(crate) namespace: String,
    src_location: Location,
    dst_location: Location,
}

impl Roots {
    pub fn resolve(job: &Job, home: &Path, now: DateTime<Local>) -> Result<Self> {
        let o = &job.options;
        let src = endpoint(&job.source, &o.source_device, job, now)?;
        let dst = endpoint(&job.destination, &o.destination_device, job, now)?;
        ensure!(src.is_dir(), "Source unavailable: {}", src.display());
        ensure!(
            !o.safety.require_destination || dst.is_dir(),
            "Destination unavailable: {}",
            dst.display()
        );
        let source = canonical(&src)?;
        let destination = canonical(&dst)?;
        let home = home.canonicalize()?;
        ensure!(
            !overlap(&source, &destination),
            "Source and destination must not overlap"
        );
        ensure!(
            !overlap(&home, &destination) && !within(&source, &home),
            "Choose folders outside Harbor's private state directory"
        );
        ensure!(
            !is_private(&source) && !is_private(&destination),
            "The {PRIVATE} directory is reserved"
        );
        check_marker(&source, &o.source_device)?;
        check_marker(&destination, &o.destination_device)?;
        let src_location = Location::sample(&source, &o.source_device);
        let dst_location = Location::sample(&destination, &o.destination_device);
        let namespace = blake3::hash(
            format!(
                "{}\0{}\0{}\0{}",
                src_location.scope,
                dst_location.scope,
                src_location.serial.as_deref().unwrap_or(""),
                dst_location.serial.as_deref().unwrap_or("")
            )
            .as_bytes(),
        )
        .to_hex()
        .to_string();
        Ok(Self {
            source,
            destination,
            home,
            namespace,
            src_location,
            dst_location,
        })
    }

    pub(crate) fn destination_key(&self) -> String {
        self.dst_location.key()
    }

    pub(crate) fn check_source(&self, job: &Job) -> Result<()> {
        self.src_location
            .validate(&self.source, &job.options.source_device, false)
    }
    pub(crate) fn check_before_write(&self, job: &Job) -> Result<()> {
        self.check_source(job)?;
        self.dst_location
            .validate(&self.destination, &job.options.destination_device, true)
    }

    pub(crate) fn prepare_destination(&self, job: &Job) -> Result<()> {
        self.check_before_write(job)?;
        let location = &self.dst_location;
        if location.anchor != self.destination {
            let parent = self
                .destination
                .parent()
                .context("Missing destination parent")?;
            fs::create_dir_all(parent)?;
            self.check_before_write(job)?;
            fs::create_dir(&self.destination)?;
            let id = if location.remote {
                None
            } else {
                directory_id(&self.destination)
            };
            location
                .created_id
                .set(id)
                .map_err(|_| anyhow::anyhow!("Destination created twice"))?;
        }
        self.check_live(job)
    }

    pub(crate) fn check_live(&self, job: &Job) -> Result<()> {
        self.check_source(job)?;
        self.dst_location
            .validate(&self.destination, &job.options.destination_device, false)
    }
}

/// The destination can be checked without contacting the source. The same
/// serial and canonical scope are used when writing and reading a baseline.
pub(crate) struct CopyRoot {
    pub path: PathBuf,
    location: Location,
}

impl CopyRoot {
    pub fn resolve(job: &Job, home: &Path, now: DateTime<Local>) -> Result<Self> {
        let device = &job.options.destination_device;
        let raw = endpoint(&job.destination, device, job, now)?;
        ensure!(raw.is_dir(), "Destination unavailable: {}", raw.display());
        let path = canonical(&raw)?;
        ensure!(
            !overlap(home, &path),
            "Select a destination outside Harbor's state directory"
        );
        ensure!(!is_private(&path), "The {PRIVATE} directory is reserved");
        let root = Self {
            location: Location::sample(&path, device),
            path,
        };
        root.validate(job)?;
        Ok(root)
    }
    pub fn validate(&self, job: &Job) -> Result<()> {
        self.location
            .validate(&self.path, &job.options.destination_device, false)
    }
    pub fn key(&self) -> String {
        self.location.key()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replaced_ancestor_and_newly_created_root_are_detected() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let src = base.join("src");
        let parent = base.join("parent");
        let dst = parent.join("backup");
        let home = base.join("state");
        for p in [&src, &parent, &home] {
            fs::create_dir(p).unwrap();
        }
        let job = Job {
            source: src.to_str().unwrap().to_owned(),
            destination: dst.to_str().unwrap().to_owned(),
            name: "Guard".into(),
            ..Default::default()
        };
        let roots = Roots::resolve(&job, &home, Local::now()).unwrap();
        if roots.dst_location.directory_id.is_none() {
            return;
        }
        fs::rename(&parent, base.join("old")).unwrap();
        fs::create_dir(&parent).unwrap();
        assert!(roots.prepare_destination(&job).is_err());
        assert!(!dst.exists());
        let roots = Roots::resolve(&job, &home, Local::now()).unwrap();
        roots.prepare_destination(&job).unwrap();
        fs::rename(&dst, base.join("first")).unwrap();
        fs::create_dir(&dst).unwrap();
        assert!(roots.check_live(&job).is_err());
    }
}
