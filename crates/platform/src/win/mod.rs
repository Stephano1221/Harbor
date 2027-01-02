use anyhow::{Result, ensure};
use std::{
    ffi::{OsStr, OsString},
    io,
    os::windows::ffi::{OsStrExt, OsStringExt},
};

mod device;
mod file;
mod instance;
mod network;
mod power;
mod startup;
mod vss;
pub use device::*;
pub use file::*;
pub use instance::*;
pub use network::*;
pub use power::*;
pub use startup::*;
pub use vss::*;

#[cfg(feature = "webview2-com")]
mod webview;
#[cfg(feature = "webview2-com")]
pub use webview::*;

fn wide(value: impl AsRef<OsStr>) -> Result<Vec<u16>> {
    let mut value: Vec<_> = value.as_ref().encode_wide().collect();
    ensure!(!value.contains(&0), "Embedded NUL in Windows argument");
    value.push(0);
    Ok(value)
}

fn os_string(value: &[u16]) -> OsString {
    OsString::from_wide(&value[..value.iter().position(|&c| c == 0).unwrap_or(value.len())])
}

fn check(ok: i32) -> io::Result<()> {
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}
