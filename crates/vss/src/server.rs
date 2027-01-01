use crate::provider::Snapshot;
use anyhow::{Context, Result, ensure};
use std::{
    env,
    fs::File,
    io::{self, Read, Write},
    os::windows::io::{AsRawHandle, FromRawHandle},
    thread::sleep,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::*,
    Security::{Authorization::*, SECURITY_ATTRIBUTES},
    Storage::FileSystem::*,
    System::Pipes::*,
};

fn pipe(sid: &str) -> Result<File> {
    ensure!(
        sid.starts_with("S-1-")
            && sid.len() <= 184
            && sid[4..].bytes().all(|b| b.is_ascii_digit() || b == b'-'),
        "Invalid SID"
    );
    let name: Vec<_> = format!(r"\\.\pipe\Harbor-VSS-v1-{sid}")
        .encode_utf16()
        .chain([0])
        .collect();
    // No create-instance permission for the client. The owner is checked
    // by the client before it sends any data.
    let owner = if cfg!(test) { "" } else { "O:SY" };
    let acl: Vec<_> = format!("{owner}D:P(A;;GA;;;SY)(A;;0x12019b;;;{sid})")
        .encode_utf16()
        .chain([0])
        .collect();
    let mut security = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: std::ptr::null_mut(),
        bInheritHandle: 0,
    };
    // SAFETY: the strings are NUL terminated, the descriptor is valid through
    // CreateNamedPipeW, and only a successful handle is transferred to File.
    unsafe {
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            acl.as_ptr(),
            SDDL_REVISION_1,
            &mut security.lpSecurityDescriptor,
            std::ptr::null_mut(),
        ) == 0
        {
            return Err(io::Error::last_os_error().into());
        }
        let handle = CreateNamedPipeW(
            name.as_ptr(),
            PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_TYPE_BYTE | PIPE_NOWAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            4096,
            4096,
            0,
            &security,
        );
        let error = io::Error::last_os_error();
        LocalFree(security.lpSecurityDescriptor);
        if handle == INVALID_HANDLE_VALUE {
            return Err(error.into());
        }
        Ok(File::from_raw_handle(handle))
    }
}

fn accept(file: &File) -> Result<()> {
    let start = Instant::now();
    loop {
        // SAFETY: the live, non-overlapped pipe is owned by file.
        if unsafe { ConnectNamedPipe(file.as_raw_handle(), std::ptr::null_mut()) } != 0 {
            return Ok(());
        }
        let error = io::Error::last_os_error();
        match error.raw_os_error().map(|c| c as u32) {
            Some(ERROR_PIPE_CONNECTED) => return Ok(()),
            Some(ERROR_PIPE_LISTENING)
                if start.elapsed().as_secs() < if cfg!(test) { 5 } else { 30 } =>
            {
                sleep(Duration::from_millis(50))
            }
            _ => return Err(error.into()),
        }
    }
}

fn receive(file: &mut File, mut buf: &mut [u8], seconds: u64) -> Result<()> {
    let start = Instant::now();
    while !buf.is_empty() {
        ensure!(start.elapsed().as_secs() < seconds, "VSS client timed out");
        let mut available = 0;
        // SAFETY: file owns this pipe and is its only reader. Reading an
        // empty nonblocking pipe can otherwise look like EOF on Windows.
        unsafe {
            if PeekNamedPipe(
                file.as_raw_handle(),
                std::ptr::null_mut(),
                0,
                std::ptr::null_mut(),
                &mut available,
                std::ptr::null_mut(),
            ) == 0
            {
                return Err(io::Error::last_os_error().into());
            }
        }
        if available == 0 {
            sleep(Duration::from_millis(100));
            continue;
        }
        let n = file.read(buf)?;
        ensure!(n > 0, "Client disconnected");
        buf = &mut buf[n..];
    }
    Ok(())
}

fn volume_name(bytes: [u8; 16]) -> String {
    let id = u128::from_be_bytes(bytes);
    format!(
        r"\\?\Volume{{{:08x}-{:04x}-{:04x}-{:04x}-{:012x}}}\",
        ((id >> 96) as u32).swap_bytes(),
        ((id >> 80) as u16).swap_bytes(),
        ((id >> 64) as u16).swap_bytes(),
        (id >> 48) as u16,
        id & 0xffffffffffff
    )
}

fn serve(file: &mut File) -> Result<()> {
    let mut bytes = [0; 16];
    receive(file, &mut bytes, 5)?;
    let created = Instant::now();
    let mut snapshot = Snapshot::create(&volume_name(bytes)).context("Creating shadow copy")?;
    writeln!(file, "OK {} {}", snapshot.id, snapshot.device()?)?;
    loop {
        ensure!(
            created.elapsed().as_secs() < 48 * 3600,
            "Maximum snapshot lifetime reached"
        );
        let mut command = [0];
        receive(file, &mut command, 120)?;
        match command[0] {
            b'+' => continue,
            b'\n' => break,
            _ => anyhow::bail!("Invalid lease command"),
        }
    }
    snapshot.release().context("Releasing shadow copy")?;
    writeln!(file, "Released")?;
    Ok(())
}

pub fn run() -> Result<()> {
    let mut args = env::args().skip(1);
    let sid = args.next().context("Missing account")?;
    ensure!(args.next().is_none(), "Unexpected arguments");
    let mut file = pipe(&sid)?;
    accept(&file)?;
    let result = serve(&mut file);
    if let Err(error) = &result {
        if let Some(code) = error.downcast_ref::<crate::provider::ProviderError>() {
            let _ = writeln!(file, "Error {code}");
        } else {
            let _ = writeln!(file, "Error Snapshot");
        }
    }
    // Allow delivery of the last reply without an unbounded FlushFileBuffers.
    let _ = receive(&mut file, &mut [0], 2);
    result
}

#[test]
fn dotnet_guid_byte_order() {
    assert_eq!(
        volume_name([
            0x78, 0x56, 0x34, 0x12, 0x34, 0x12, 0x78, 0x56, 0x90, 0xab, 1, 2, 3, 4, 5, 6
        ]),
        r"\\?\Volume{12345678-1234-5678-90ab-010203040506}\"
    );
}

#[test]
fn local_client_can_renew_and_end_lease() {
    use std::process::Command;
    let sid = "S-1-1-0";
    let mut server = pipe(sid).unwrap();
    assert!(pipe(sid).is_err());
    let mut client = Command::new("powershell.exe").args(["-NoProfile","-NonInteractive","-Command", r#"
$ErrorActionPreference = 'Stop'
$p = [IO.Pipes.NamedPipeClientStream]::new('.', 'Harbor-VSS-v1-S-1-1-0', [IO.Pipes.PipeAccessRights]::ReadWrite, 'None', 'Anonymous', 'None')
$p.Connect(5000)
[void]$p.GetAccessControl().GetOwner([Security.Principal.SecurityIdentifier])
[Threading.Thread]::Sleep(250)
$p.WriteByte(43)
$p.WriteByte(10)
[void]$p.ReadByte()
$p.Dispose()
"#]).spawn().unwrap();
    accept(&server).unwrap();
    let mut bytes = [0; 2];
    receive(&mut server, &mut bytes, 5).unwrap();
    assert_eq!(&bytes, b"+\n");
    server.write_all(b".").unwrap();
    assert!(client.wait().unwrap().success());
    assert!(receive(&mut server, &mut bytes, 1).is_err());
}
