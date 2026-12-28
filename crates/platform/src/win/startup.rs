use super::{os_string, wide};
use anyhow::{Context, Result, ensure};
use std::{ffi::OsString, io, path::Path, ptr};
use windows_sys::{
    Win32::{
        Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS},
        System::Registry::*,
    },
    core::w,
};

const RUN: *const u16 = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const NAME: *const u16 = w!("Harbor Backup");

fn read() -> io::Result<Option<OsString>> {
    let mut data = [0u16; 261];
    let mut bytes = size_of_val(&data) as u32;
    // SAFETY: Both names are terminated and bytes describes the writable buffer.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            RUN,
            NAME,
            RRF_RT_REG_SZ | RRF_NOEXPAND,
            ptr::null_mut(),
            data.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    match status {
        ERROR_SUCCESS => Ok(Some(os_string(&data))),
        ERROR_FILE_NOT_FOUND => Ok(None),
        code => Err(io::Error::from_raw_os_error(code as i32)),
    }
}

fn write(command: Option<&OsString>) -> Result<()> {
    let status = if let Some(command) = command {
        let data = wide(command)?;
        ensure!(
            data.len() <= 261,
            "Windows startup command exceeds 260 characters. Use a shorter application or profile path."
        );
        // SAFETY: The byte count includes the terminator and data lives through the call.
        unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                RUN,
                NAME,
                REG_SZ,
                data.as_ptr().cast(),
                size_of_val(data.as_slice()) as u32,
            )
        }
    } else {
        // SAFETY: Both names are static, terminated strings.
        unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, NAME) }
    };
    if status != ERROR_SUCCESS {
        return Err(io::Error::from_raw_os_error(status as i32))
            .context("Update Harbor at Windows sign-in");
    }
    Ok(())
}

fn command(exe: &Path, home: &Path) -> OsString {
    let mut line = OsString::from("\"");
    line.push(exe);
    line.push("\" --home \"");
    line.push(home);
    // A root directory ends in a backslash, which would escape the closing quote.
    if home.as_os_str().as_encoded_bytes().ends_with(b"\\") {
        line.push("\\");
    }
    line.push("\"");
    line
}

/// Windows has one Harbor sign-in entry per account, independent of profile files.
#[derive(Clone)]
pub struct Startup {
    original: Option<OsString>,
    target: OsString,
    pub enabled: bool,
}

impl Startup {
    pub fn load(home: &Path) -> Result<Self> {
        let original = read().context("Read Harbor's Windows startup setting")?;
        let target = command(&std::env::current_exe()?, home);
        let enabled = original.as_ref() == Some(&target);
        Ok(Self {
            original,
            target,
            enabled,
        })
    }

    pub fn changed(&self) -> bool {
        self.enabled != (self.original.as_ref() == Some(&self.target))
    }

    pub fn save_with<T>(&self, save: impl FnOnce() -> Result<T>) -> Result<T> {
        if !self.changed() {
            return save();
        }
        ensure!(
            read()? == self.original,
            "Windows startup changed elsewhere. Reset preferences and try again."
        );
        write(self.enabled.then_some(&self.target))?;
        save().map_err(|error| {
            if let Err(rollback) = write(self.original.as_ref()) {
                return error.context(format!(
                    "Could not restore Windows startup setting: {rollback:#}"
                ));
            }
            error
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_quotes_both_paths_and_escapes_root() {
        let exe = Path::new(r"C:\Program Files\Harbor\Harbor.exe");
        assert_eq!(
            command(exe, Path::new(r"\\?\D:\My Profile")),
            r#""C:\Program Files\Harbor\Harbor.exe" --home "\\?\D:\My Profile""#
        );
        assert_eq!(
            command(exe, Path::new(r"D:\")),
            r#""C:\Program Files\Harbor\Harbor.exe" --home "D:\\""#
        );
    }
}
