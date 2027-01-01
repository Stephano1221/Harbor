//! Remove unnecessary token privileges before accepting any input.
use anyhow::{Result, ensure};
use std::{
    io,
    os::windows::io::{FromRawHandle, OwnedHandle},
};
use windows_sys::Win32::{Foundation::*, Security::*, System::Threading::*};

pub fn restrict() -> Result<()> {
    let mut token = std::ptr::null_mut();
    // SAFETY: the process owns the returned token handle. Token information
    // is a DWORD count followed by DWORD-aligned LUID_AND_ATTRIBUTES entries.
    unsafe {
        if OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_QUERY | TOKEN_ADJUST_PRIVILEGES,
            &mut token,
        ) == 0
        {
            return Err(io::Error::last_os_error().into());
        }
        let _handle = OwnedHandle::from_raw_handle(token);
        let mut length = 0;
        GetTokenInformation(token, TokenPrivileges, std::ptr::null_mut(), 0, &mut length);
        ensure!(length >= 4, "Cannot size token privileges");
        let mut words = vec![0u32; (length as usize).div_ceil(4)];
        if GetTokenInformation(
            token,
            TokenPrivileges,
            words.as_mut_ptr().cast(),
            length,
            &mut length,
        ) == 0
        {
            return Err(io::Error::last_os_error().into());
        }
        let mut keep = [LUID::default(); 2];
        for (name, luid) in [SE_CHANGE_NOTIFY_NAME, SE_BACKUP_NAME]
            .into_iter()
            .zip(&mut keep)
        {
            if LookupPrivilegeValueW(std::ptr::null(), name, luid) == 0 {
                return Err(io::Error::last_os_error().into());
            }
        }
        let entries = words[0] as usize;
        ensure!(entries <= (words.len() - 1) / 3, "Invalid token privileges");
        for entry in words[1..].chunks_exact(3).take(entries) {
            let luid = LUID {
                LowPart: entry[0],
                HighPart: entry[1] as i32,
            };
            if keep
                .iter()
                .any(|k| k.LowPart == luid.LowPart && k.HighPart == luid.HighPart)
            {
                continue;
            }
            let change = TOKEN_PRIVILEGES {
                PrivilegeCount: 1,
                Privileges: [LUID_AND_ATTRIBUTES {
                    Luid: luid,
                    Attributes: SE_PRIVILEGE_REMOVED,
                }],
            };
            if AdjustTokenPrivileges(
                token,
                0,
                &change,
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            ) == 0
                || GetLastError() != ERROR_SUCCESS
            {
                return Err(io::Error::last_os_error().into());
            }
        }
    }
    Ok(())
}
