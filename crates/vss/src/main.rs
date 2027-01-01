#![cfg_attr(windows, windows_subsystem = "windows")]
#![deny(unsafe_op_in_unsafe_fn)]

#[cfg(windows)]
mod provider;
#[cfg(windows)]
mod server;
#[cfg(windows)]
mod token;

#[cfg(windows)]
fn main() {
    if token::restrict().and_then(|_| server::run()).is_err() {
        std::process::exit(1);
    }
}

#[cfg(not(windows))]
fn main() {}
