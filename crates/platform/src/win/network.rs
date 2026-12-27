use super::wide;
use anyhow::{Context, Result, ensure};
use std::{
    io,
    path::{Component, Path, Prefix},
    ptr::null_mut,
};
use windows_sys::Win32::{NetworkManagement::WNet::*, Security::Credentials::*};

pub fn credential(name: &str) -> Result<(String, String)> {
    struct Entry(*mut CREDENTIALW);
    impl Drop for Entry {
        fn drop(&mut self) {
            // SAFETY: CredReadW allocates one block, released exactly once.
            unsafe {
                CredFree(self.0.cast());
            }
        }
    }
    let target = wide(name)?;
    let mut ptr = null_mut();
    // SAFETY: CredReadW returns a valid block until CredFree. Its username is
    // NUL terminated, whereas the blob is length-delimited and may be unaligned.
    unsafe {
        super::check(CredReadW(target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut ptr))
            .with_context(|| format!("Read generic Windows credential '{name}'"))?;
        let entry = Entry(ptr);
        let c = &*entry.0;
        ensure!(
            !c.UserName.is_null()
                && !c.CredentialBlob.is_null()
                && c.CredentialBlobSize.is_multiple_of(2),
            "Expected a generic credential with a username and UTF-16 password"
        );
        let mut n = 0;
        while *c.UserName.add(n) != 0 {
            n += 1;
        }
        let user = String::from_utf16(std::slice::from_raw_parts(c.UserName, n))?;
        let bytes = std::slice::from_raw_parts(c.CredentialBlob, c.CredentialBlobSize as usize);
        let words: Vec<_> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .copied()
            .map(u16::from_le_bytes)
            .collect();
        let pass = String::from_utf16(&words)?;
        Ok((user, pass.trim_end_matches('\0').to_owned()))
    }
}

/// Request a non-persistent, non-interactive UNC session. Do not disconnect
/// unrelated user sessions on error 1219 (conflicting credentials).
pub fn authenticate(path: &Path, name: &str) -> Result<()> {
    if name.is_empty() {
        return Ok(());
    }
    let Some(Component::Prefix(p)) = path.components().next() else {
        anyhow::bail!("Expected a UNC share")
    };
    let (Prefix::UNC(host, share) | Prefix::VerbatimUNC(host, share)) = p.kind() else {
        anyhow::bail!("Share credentials require a UNC path");
    };
    let mut remote = wide(format!(
        r"\\{}\{}",
        host.to_string_lossy(),
        share.to_string_lossy()
    ))?;
    let (user, pass) = credential(name)?;
    let (user, mut pass) = (wide(user)?, wide(pass)?);
    let res = NETRESOURCEW {
        dwType: RESOURCETYPE_DISK,
        lpRemoteName: remote.as_mut_ptr(),
        ..Default::default()
    };
    // SAFETY: credentials and the resource descriptor are valid during this call.
    let code =
        unsafe { WNetAddConnection2W(&res, pass.as_ptr(), user.as_ptr(), CONNECT_TEMPORARY) };
    pass.fill(0);
    if code != 0 {
        return Err(io::Error::from_raw_os_error(code as i32))
            .context("Connecting to network share");
    }
    Ok(())
}
