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
    selected: Option<OsString>,
}

impl Startup {
    /// Uninstall must leave a registration for a different Harbor copy intact.
    pub fn remove_for_current_exe() -> Result<()> {
        let exe = std::env::current_exe()?;
        if let Some(line) = read()?
            && belongs_to(&line, &exe)
        {
            let mut entry = Self::new(Some(line.clone()), line);
            entry.set_enabled(false);
            entry.save_with(|| Ok(()))?;
        }
        Ok(())
    }

    pub fn load(home: &Path) -> Result<Self> {
        let original = read().context("Read Harbor's Windows startup setting")?;
        let target = command(&std::env::current_exe()?, home);
        Ok(Self::new(original, target))
    }

    fn new(original: Option<OsString>, target: OsString) -> Self {
        Self {
            selected: original.clone(),
            original,
            target,
        }
    }

    pub fn enabled(&self) -> bool {
        self.selected.is_some()
    }

    pub fn other_copy_or_profile(&self) -> bool {
        self.selected
            .as_ref()
            .is_some_and(|entry| entry != &self.target)
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        self.selected = enabled.then(|| self.target.clone());
    }

    pub fn changed(&self) -> bool {
        self.selected != self.original
    }

    pub fn save_with<T>(&self, save: impl FnOnce() -> Result<T>) -> Result<T> {
        if !self.changed() {
            return save();
        }
        ensure!(
            read()? == self.original,
            "Windows startup changed elsewhere. Reset preferences and try again."
        );
        write(self.selected.as_ref())?;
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

fn belongs_to(line: &std::ffi::OsStr, exe: &Path) -> bool {
    let mut prefix = OsString::from("\"");
    prefix.push(exe);
    prefix.push("\" --home \"");
    line.as_encoded_bytes()
        .starts_with(prefix.as_encoded_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uninstall_matches_only_its_own_executable_across_profiles() {
        let exe = Path::new(r"C:\My Programs\Harbor.exe");
        let line = command(exe, Path::new(r"D:\Second profile"));
        assert!(belongs_to(&line, exe));
        assert!(!belongs_to(&line, Path::new(r"C:\My Programs\Harbor")));
        assert!(!belongs_to(&line, Path::new(r"D:\Harbor.exe")));
    }

    #[test]
    fn another_copy_or_profile_is_preserved_until_cleared_or_replaced() {
        let exe = Path::new(r"C:\Harbor\Harbor.exe");
        let home = Path::new(r"C:\Profile");
        let current = command(exe, home);
        for other in [
            command(Path::new(r"D:\Harbor\Harbor.exe"), home),
            command(exe, Path::new(r"C:\Second profile")),
        ] {
            let mut entry = Startup::new(Some(other.clone()), current.clone());
            assert!(entry.enabled() && entry.other_copy_or_profile());
            assert!(!entry.changed());
            entry.set_enabled(!entry.enabled());
            assert!(!entry.enabled() && !entry.other_copy_or_profile());
            assert!(entry.changed());
            entry.set_enabled(!entry.enabled());
            assert!(entry.enabled() && !entry.other_copy_or_profile());
            assert_eq!(entry.selected.as_ref(), Some(&current));
            assert!(entry.changed());
            assert_eq!(entry.original, Some(other));
        }
    }

    #[test]
    fn toggling_twice_restores_current_or_disabled_registration() {
        let current = OsString::from("Harbor.exe");
        for original in [None, Some(current.clone())] {
            let mut entry = Startup::new(original, current.clone());
            assert!(!entry.other_copy_or_profile());
            entry.set_enabled(!entry.enabled());
            assert!(entry.changed());
            assert!(!entry.other_copy_or_profile());
            entry.set_enabled(!entry.enabled());
            assert!(!entry.changed());
        }
    }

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
