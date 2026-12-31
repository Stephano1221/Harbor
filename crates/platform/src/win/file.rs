use super::{check, os_string, wide};
use crate::MetadataOptions;
use anyhow::{Context, Result, ensure};
use std::{
    ffi::OsString,
    fs::{self, File, FileTimes, OpenOptions},
    io,
    os::windows::{
        fs::{FileTimesExt, MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::Path,
    ptr::null_mut,
};
use windows_sys::Win32::{
    Foundation::{ERROR_HANDLE_EOF, HANDLE, INVALID_HANDLE_VALUE},
    Security::{
        DACL_SECURITY_INFORMATION, GetFileSecurityW, GetSecurityDescriptorControl,
        SE_DACL_AUTO_INHERIT_REQ, SE_DACL_AUTO_INHERITED, SetFileSecurityW,
        SetSecurityDescriptorControl,
    },
    Storage::FileSystem::*,
    System::{
        IO::DeviceIoControl,
        Ioctl::{DUPLICATE_EXTENTS_DATA, FSCTL_DUPLICATE_EXTENTS_TO_FILE},
    },
};

const PORTABLE_ATTRS: u32 = FILE_ATTRIBUTE_ARCHIVE
    | FILE_ATTRIBUTE_HIDDEN
    | FILE_ATTRIBUTE_READONLY
    | FILE_ATTRIBUTE_SYSTEM
    | FILE_ATTRIBUTE_NOT_CONTENT_INDEXED
    | FILE_ATTRIBUTE_TEMPORARY;

/// Ignore the read-only bit only for this deletion. A nonempty folder
/// (including one containing excluded files) keeps all its attributes.
pub fn remove_empty_dir(path: &Path, protect_readonly: bool) -> io::Result<()> {
    match fs::remove_dir(path) {
        Err(e) if !protect_readonly && e.kind() == io::ErrorKind::PermissionDenied => {
            let dir = attr_handle(path, DELETE | FILE_READ_ATTRIBUTES)?;
            let m = dir.metadata()?;
            if !m.is_dir() || crate::is_redirect(&m) || !m.permissions().readonly() {
                return Err(e);
            }
            let disposition = FILE_DISPOSITION_INFO_EX {
                Flags: FILE_DISPOSITION_FLAG_DELETE
                    | FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE,
            };
            // SAFETY: the handle remains open and the buffer matches FileDispositionInfoEx.
            unsafe {
                check(SetFileInformationByHandle(
                    dir.as_raw_handle(),
                    FileDispositionInfoEx,
                    (&raw const disposition).cast(),
                    size_of::<FILE_DISPOSITION_INFO_EX>() as u32,
                ))
            }
        }
        result => result,
    }
}

pub fn attributes(m: &fs::Metadata) -> u32 {
    m.file_attributes()
}

pub fn set_attributes(path: &Path, bits: u32) -> Result<()> {
    let path = wide(path)?;
    let flags = bits & PORTABLE_ATTRS;
    // SAFETY: path is a live NUL-terminated wide string.
    unsafe {
        check(SetFileAttributesW(
            path.as_ptr(),
            if flags == 0 {
                FILE_ATTRIBUTE_NORMAL
            } else {
                flags
            },
        ))?;
    }
    Ok(())
}

/// Open the entry itself, never the target of a junction or symbolic link.
fn attr_handle(path: &Path, access: u32) -> io::Result<File> {
    OpenOptions::new()
        .access_mode(access)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
}

/// Include NTFS change time in the cache key, so backdated same-size writes
/// invalidate the cache. Unsupported file systems simply get no cache hits.
pub fn identity(path: &Path) -> Option<String> {
    let f = attr_handle(path, FILE_READ_ATTRIBUTES).ok()?;
    let mut file_id = FILE_ID_INFO::default();
    let mut info = FILE_BASIC_INFO::default();
    // SAFETY: output buffers and sizes correspond to the requested info classes.
    unsafe {
        check(GetFileInformationByHandleEx(
            f.as_raw_handle(),
            FileIdInfo,
            (&raw mut file_id).cast(),
            size_of::<FILE_ID_INFO>() as u32,
        ))
        .ok()?;
        check(GetFileInformationByHandleEx(
            f.as_raw_handle(),
            FileBasicInfo,
            (&raw mut info).cast(),
            size_of::<FILE_BASIC_INFO>() as u32,
        ))
        .ok()?;
    }
    let id = u128::from_le_bytes(file_id.FileId.Identifier);
    if id == 0 || info.ChangeTime == 0 {
        return None;
    }
    Some(format!(
        "{:x}:{id:x}:{:x}",
        file_id.VolumeSerialNumber, info.ChangeTime
    ))
}

pub fn link_count(file: &File) -> io::Result<u32> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: file owns the handle, info is a complete writable structure.
    unsafe {
        check(GetFileInformationByHandle(file.as_raw_handle(), &mut info))?;
    }
    Ok(info.nNumberOfLinks)
}

pub fn copy_metadata(from: &Path, to: &Path, opts: MetadataOptions) -> Result<()> {
    let m = fs::metadata(from)?;
    if opts.modified || opts.accessed || opts.created {
        let mut t = FileTimes::new();
        if opts.modified {
            t = t.set_modified(m.modified()?);
        }
        if opts.created {
            t = t.set_created(m.created()?);
        }
        if opts.accessed {
            t = t.set_accessed(m.accessed()?);
        }
        attr_handle(to, FILE_WRITE_ATTRIBUTES)?.set_times(t)?;
    }
    if opts.attributes {
        set_attributes(to, attributes(&m))?;
    }
    if opts.permissions {
        copy_acl(from, to).context("Preserving Windows DACL")?;
    }
    Ok(())
}

/// Return the self-relative security descriptor containing the discretionary
/// ACL. Keep the allocation aligned for the native security APIs.
fn discretionary_acl(path: &Path) -> Result<Vec<u64>> {
    let from = wide(path)?;
    let mut n = 0;
    // SAFETY: first call obtains the required byte count. The subsequent
    // aligned allocation contains that many writable bytes.
    unsafe {
        GetFileSecurityW(
            from.as_ptr(),
            DACL_SECURITY_INFORMATION,
            null_mut(),
            0,
            &mut n,
        );
        ensure!(
            n > 0 && n <= 16 * 1024 * 1024,
            "Cannot get DACL size: {}",
            io::Error::last_os_error()
        );
        let mut buffer = vec![0u64; (n as usize).div_ceil(8)];
        let ptr = buffer.as_mut_ptr().cast();
        check(GetFileSecurityW(
            from.as_ptr(),
            DACL_SECURITY_INFORMATION,
            ptr,
            n,
            &mut n,
        ))?;
        Ok(buffer)
    }
}

pub fn permissions_bytes(path: &Path) -> Result<Vec<u8>> {
    Ok(discretionary_acl(path)?
        .into_iter()
        .flat_map(u64::to_le_bytes)
        .collect())
}

fn copy_acl(from: &Path, to: &Path) -> Result<()> {
    let mut buffer = discretionary_acl(from)?;
    let to = wide(to)?;
    let descriptor = buffer.as_mut_ptr().cast();
    // SAFETY: buffer owns a valid, aligned self-relative descriptor throughout.
    unsafe {
        let mut control = 0;
        let mut revision = 0;
        check(GetSecurityDescriptorControl(
            descriptor,
            &mut control,
            &mut revision,
        ))?;
        // SetFileSecurityW clears AUTO_INHERITED unless the write also requests it.
        if control & SE_DACL_AUTO_INHERITED != 0 {
            check(SetSecurityDescriptorControl(
                descriptor,
                SE_DACL_AUTO_INHERIT_REQ,
                SE_DACL_AUTO_INHERIT_REQ,
            ))?;
        }
        check(SetFileSecurityW(
            to.as_ptr(),
            DACL_SECURITY_INFORMATION,
            descriptor,
        ))?;
    }
    Ok(())
}

pub fn stream_names(file: &Path) -> Result<Vec<OsString>> {
    struct Find(HANDLE);
    impl Drop for Find {
        fn drop(&mut self) {
            // SAFETY: self owns a valid stream enumeration handle.
            unsafe {
                FindClose(self.0);
            }
        }
    }
    let path = wide(file)?;
    let mut info = WIN32_FIND_STREAM_DATA::default();
    let mut names = vec![];
    // SAFETY: FindStreamInfoStandard requires WIN32_FIND_STREAM_DATA and both
    // buffers outlive the synchronous calls. Find owns the successful result.
    unsafe {
        let h = FindFirstStreamW(
            path.as_ptr(),
            FindStreamInfoStandard,
            (&raw mut info).cast(),
            0,
        );
        if h == INVALID_HANDLE_VALUE {
            let e = io::Error::last_os_error();
            if e.raw_os_error() == Some(ERROR_HANDLE_EOF as i32) {
                return Ok(names);
            }
            return Err(e.into());
        }
        let h = Find(h);
        loop {
            let name = os_string(&info.cStreamName);
            if name != "::$DATA" {
                let s = name.to_string_lossy();
                ensure!(
                    s.starts_with(':') && s.ends_with(":$DATA") && !s.contains(['/', '\\']),
                    "Invalid data stream name"
                );
                names.push(name);
            }
            if FindNextStreamW(h.0, (&raw mut info).cast()) == 0 {
                let e = io::Error::last_os_error();
                if e.raw_os_error() != Some(ERROR_HANDLE_EOF as i32) {
                    return Err(e.into());
                }
                break;
            }
        }
    }
    names.sort();
    Ok(names)
}

/// Same-volume, write-through rename. The OS enforces the no-clobber case.
pub fn publish(from: &Path, to: &Path, replace: bool) -> Result<()> {
    let (from, to) = (wide(from)?, wide(to)?);
    let mut flags = MOVEFILE_WRITE_THROUGH;
    if replace {
        flags |= MOVEFILE_REPLACE_EXISTING;
    }
    // SAFETY: paths are terminated and valid through the call.
    unsafe {
        check(MoveFileExW(from.as_ptr(), to.as_ptr(), flags))?;
    }
    Ok(())
}

/// Clone one aligned range on volumes with block sharing. Failure is expected
/// on NTFS and many SMB servers. The caller then streams the original bytes.
pub fn clone_range(src: &File, dst: &File, offset: u64, len: u64) -> bool {
    let data = DUPLICATE_EXTENTS_DATA {
        FileHandle: src.as_raw_handle(),
        SourceFileOffset: offset as i64,
        TargetFileOffset: offset as i64,
        ByteCount: len as i64,
    };
    let mut returned = 0;
    // SAFETY: both handles remain live, no overlapped I/O, data matches FSCTL.
    unsafe {
        DeviceIoControl(
            dst.as_raw_handle(),
            FSCTL_DUPLICATE_EXTENTS_TO_FILE,
            (&raw const data).cast(),
            size_of::<DUPLICATE_EXTENTS_DATA>() as u32,
            null_mut(),
            0,
            &mut returned,
            null_mut(),
        ) != 0
    }
}

pub fn create_link(target: &Path, link: &Path, dir: bool) -> Result<()> {
    use std::os::windows::fs::{symlink_dir, symlink_file};
    if dir {
        symlink_dir(target, link)
    } else {
        symlink_file(target, link)
    }
    .context("Creating Windows symlink requires Developer Mode or the symlink privilege")
}

pub fn is_directory_link(m: &fs::Metadata) -> bool {
    attributes(m) & FILE_ATTRIBUTE_DIRECTORY != 0
}
