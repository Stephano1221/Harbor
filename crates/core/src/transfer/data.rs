//! Safe staged block copying. The published file is never patched in place.
//! Every reused byte is compared to the source, including after a restart.
use super::{Engine, Totals};
use crate::{
    fsops::{digest, stream_path, with_streams},
    index::Item,
    paths::entry,
    storage::remove_leaf,
};
use anyhow::{Context, Result, ensure};
use harbor_platform as os;
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::Path,
};

/// Kept by one worker across file boundaries. Only the slices filled by the
/// current read can be written or hashed. Allocate the second buffer lazily
/// for comparisons with partial files or an existing destination.
#[derive(Default)]
pub(super) struct Buffers {
    input: Vec<u8>,
    compare: Vec<u8>,
}

impl Buffers {
    pub(super) fn move_buffer(&mut self) -> &mut [u8] {
        self.prepare(256 * 1024, false).0
    }

    fn prepare(&mut self, size: usize, compare: bool) -> (&mut [u8], &mut [u8]) {
        if self.input.len() < size {
            self.input.resize(size, 0);
        }
        if compare && self.compare.len() < size {
            self.compare.resize(size, 0);
        }
        (&mut self.input[..size], &mut self.compare)
    }
}

fn open_part(path: &Path, keep: bool) -> Result<(File, bool)> {
    let exists = if let Some(m) = entry(path)? {
        ensure!(
            m.is_file() && !os::is_redirect(&m),
            "Unexpected entry at {}",
            path.display()
        );
        if !keep {
            remove_leaf(path, false)?;
            false
        } else {
            if m.permissions().readonly() {
                ensure!(
                    os::link_count(&File::open(path)?)? == 1,
                    "Shared staging file"
                );
                os::set_attributes(path, os::attributes(&m) & !1)?;
            }
            true
        }
    } else {
        false
    };
    let mut open = OpenOptions::new();
    open.read(true).write(true).create_new(!exists);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // No other writer can swap, link or edit a resumed stage while open.
        open.share_mode(0).custom_flags(0x0020_0000); // FILE_FLAG_OPEN_REPARSE_POINT
    }
    let file = open.open(path)?;
    let m = file.metadata()?;
    ensure!(
        m.is_file() && !os::is_redirect(&m) && os::link_count(&file)? == 1,
        "Unsafe or shared staging file"
    );
    Ok((file, exists))
}

fn match_block(
    ctl: &crate::Control,
    file: &mut File,
    offset: u64,
    buf: &[u8],
    scratch: &mut [u8],
) -> Result<bool> {
    file.seek(SeekFrom::Start(offset))?;
    let other = &mut scratch[..buf.len()];
    ctl.read_exact(file, other)?;
    Ok(other == buf)
}

fn write_block(file: &mut File, offset: u64, buf: &[u8]) -> Result<()> {
    file.seek(SeekFrom::Start(offset))?;
    file.write_all(buf)?;
    Ok(())
}

impl Engine<'_> {
    pub(super) fn data(
        &self,
        s: &Item,
        src: &Path,
        old: Option<&Path>,
        temp: &Path,
        counts: &mut Totals,
        buffers: &mut Buffers,
    ) -> Result<()> {
        let t = &self.run.job.options.transfer;
        let ctl = self.run.ctl;
        let delta = t.delta && old.is_some() && s.bytes >= t.delta_min_mib * 1_048_576;
        // Named streams must never survive in a resumed stage from an older
        // version. Rebuild stream-bearing files with a fresh file object.
        let resume = t.resume && !t.streams && s.bytes >= t.resume_min_mib * 1_048_576;
        let base = temp.with_extension("basis");
        let recycle = delta && t.retain_basis && !t.streams;
        let mut recycled = false;
        if recycle
            && entry(temp)?.is_none()
            && let Some(m) = entry(&base)?
        {
            ensure!(m.is_file() && !os::is_redirect(&m), "Unsafe delta basis");
            if os::link_count(&File::open(&base)?)? == 1 {
                os::publish(&base, temp, false)?;
                recycled = true;
            } else {
                // A power loss may have left a hard link to the published file.
                // Never write through it. Unlink the private name only.
                fs::remove_file(&base)?;
            }
        }
        let (mut stage, existing) = open_part(temp, resume || recycled)?;
        let original_len = if existing { stage.metadata()?.len() } else { 0 };
        let mut input = File::open(src)?;
        let mut basis = if delta {
            old.map(File::open).transpose()?
        } else {
            None
        };
        let old_len = basis
            .as_ref()
            .map(File::metadata)
            .transpose()?
            .map(|m| m.len())
            .unwrap_or(0);
        let size = if delta {
            t.block_kib * 1024
        } else {
            self.profile.buffer
        };
        let (buf, scratch) = buffers.prepare(
            self.limit.buffer_size(size),
            original_len != 0 || old_len != 0,
        );
        let mut hash = blake3::Hasher::new();
        let mut offset = 0;
        let mut can_clone = delta && t.block_clone;
        if can_clone {
            stage.set_len(s.bytes)?;
        }
        while offset < s.bytes {
            ctl.checkpoint()?;
            let n = (s.bytes - offset).min(buf.len() as u64) as usize;
            let data = &mut buf[..n];
            ctl.read_exact(&mut input, data)?;
            hash.update(data);
            let end = offset + n as u64;
            if end <= original_len && match_block(ctl, &mut stage, offset, data, scratch)? {
                if recycled {
                    counts.reused += n as u64;
                } else {
                    counts.resumed += n as u64;
                }
            } else if end <= old_len
                && let Some(old) = basis.as_mut()
                && match_block(ctl, old, offset, data, scratch)?
            {
                // Clone unchanged extents where supported. On other volumes
                // materialize them from the old destination, never from a
                // stale signature. A retained basis avoids even this write.
                if !(can_clone && os::clone_range(old, &stage, offset, n as u64)) {
                    can_clone = false;
                    self.limit.charge(n, ctl)?;
                    write_block(&mut stage, offset, &scratch[..n])?;
                }
                counts.reused += n as u64;
            } else {
                self.limit.charge(n, ctl)?;
                write_block(&mut stage, offset, data)?;
                counts.transferred += n as u64;
            }
            ctl.advance(0, n as u64);
            counts.staged += n as u64;
            offset = end;
        }
        stage.set_len(s.bytes)?;
        ensure!(input.read(&mut [0])? == 0, "Source grew during copy");
        if t.sync_data {
            stage.sync_all()?;
        }
        drop(stage);
        if t.streams {
            for name in os::stream_names(src)? {
                let mut input = File::open(stream_path(src, &name))?;
                let mut output = File::create_new(stream_path(temp, &name))?;
                loop {
                    let n = ctl.read(&mut input, buf)?;
                    if n == 0 {
                        break;
                    }
                    self.limit.charge(n, ctl)?;
                    output.write_all(&buf[..n])?;
                    counts.transferred += n as u64;
                }
                if t.sync_data {
                    output.sync_all()?;
                }
            }
        }
        let primary = hash.finalize();
        let actual = with_streams(primary, src, t.streams, ctl, buf)?;
        if let Some(expected) = &s.digest {
            ensure!(&actual == expected, "Source content changed after scanning");
        }
        if t.verify_writes {
            let check = digest(temp, t.streams, ctl, buf).context("Reread staged file")?;
            ensure!(
                actual == check,
                "Write verification mismatch, original destination preserved"
            );
            counts.verified += 1;
        }
        Ok(())
    }
}
