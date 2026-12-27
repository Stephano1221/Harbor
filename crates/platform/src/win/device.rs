use super::{check, os_string, wide};
use crate::Volume;
use anyhow::{Context, Result, bail, ensure};
use std::{
    fs::{File, OpenOptions},
    io,
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::{Component, Path, PathBuf, Prefix},
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Devices::DeviceAndDriverInstallation::*,
    Foundation::ERROR_NO_MORE_ITEMS,
    Storage::FileSystem::*,
    System::{IO::DeviceIoControl, Ioctl::*, WindowsProgramming::*},
};

fn drive_letter(path: &Path) -> Option<char> {
    match path.components().next()? {
        Component::Prefix(p) => match p.kind() {
            Prefix::Disk(b) | Prefix::VerbatimDisk(b) => Some(char::from(b)),
            _ => None,
        },
        _ => None,
    }
}

fn query_handle(path: &Path) -> io::Result<File> {
    OpenOptions::new().access_mode(0).open(path)
}

fn drive_path(letter: char) -> PathBuf {
    PathBuf::from(format!(r"\\.\{letter}:"))
}

/// The volume interface is queried without raw-disk read or write access.
fn device_properties(file: &File) -> (bool, bool) {
    let mut hot = STORAGE_HOTPLUG_INFO::default();
    let mut seek = DEVICE_SEEK_PENALTY_DESCRIPTOR::default();
    let q = STORAGE_PROPERTY_QUERY {
        PropertyId: StorageDeviceSeekPenaltyProperty,
        QueryType: PropertyStandardQuery,
        ..Default::default()
    };
    let mut n = 0;
    // SAFETY: fixed-size input and output match their synchronous IOCTLs.
    unsafe {
        let removable = DeviceIoControl(
            file.as_raw_handle(),
            IOCTL_STORAGE_GET_HOTPLUG_INFO,
            null(),
            0,
            (&raw mut hot).cast(),
            size_of_val(&hot) as u32,
            &mut n,
            null_mut(),
        ) != 0
            && (hot.DeviceHotplug || hot.MediaRemovable);
        let ssd = DeviceIoControl(
            file.as_raw_handle(),
            IOCTL_STORAGE_QUERY_PROPERTY,
            (&raw const q).cast(),
            size_of_val(&q) as u32,
            (&raw mut seek).cast(),
            size_of_val(&seek) as u32,
            &mut n,
            null_mut(),
        ) != 0
            && n >= size_of_val(&seek) as u32
            && !seek.IncursSeekPenalty;
        (removable, ssd)
    }
}

pub fn volume(path: &Path) -> Result<Volume> {
    let name = wide(path)?;
    let mut root = vec![0u16; 32768];
    let mut serial = 0;
    let mut fs = [0u16; 256];
    // SAFETY: all strings are terminated and lengths count u16 units.
    let kind = unsafe {
        check(GetVolumePathNameW(
            name.as_ptr(),
            root.as_mut_ptr(),
            root.len() as u32,
        ))?;
        check(GetVolumeInformationW(
            root.as_ptr(),
            null_mut(),
            0,
            &mut serial,
            null_mut(),
            null_mut(),
            fs.as_mut_ptr(),
            fs.len() as u32,
        ))?;
        GetDriveTypeW(root.as_ptr())
    };
    let root = PathBuf::from(os_string(&root));
    let (hot, ssd) = drive_letter(&root)
        .filter(|_| kind != DRIVE_REMOTE)
        .and_then(|c| query_handle(&drive_path(c)).ok())
        .as_ref()
        .map(device_properties)
        .unwrap_or_default();
    Ok(Volume {
        root,
        serial: format!("{serial:08X}"),
        filesystem: os_string(&fs).to_string_lossy().into_owned(),
        removable: matches!(kind, DRIVE_REMOVABLE | DRIVE_CDROM) || hot,
        remote: kind == DRIVE_REMOTE,
        ssd,
    })
}

pub fn volumes() -> Vec<Volume> {
    // SAFETY: these Win32 queries do not retain their arguments.
    let mask = unsafe { GetLogicalDrives() };
    ('A'..='Z')
        .enumerate()
        .filter(|(i, _)| mask & (1 << i) != 0)
        .filter_map(|(_, c)| {
            let path = PathBuf::from(format!("{c}:\\"));
            let wide = wide(&path).ok()?;
            // SAFETY: root points to a terminated drive root.
            if unsafe { GetDriveTypeW(wide.as_ptr()) } == DRIVE_REMOTE {
                return None;
            }
            volume(&path).ok()
        })
        .collect()
}

fn device_number(file: &File) -> io::Result<STORAGE_DEVICE_NUMBER> {
    let mut number = STORAGE_DEVICE_NUMBER::default();
    let mut n = 0;
    // SAFETY: number is a correctly sized, initialized output buffer.
    unsafe {
        check(DeviceIoControl(
            file.as_raw_handle(),
            IOCTL_STORAGE_GET_DEVICE_NUMBER,
            null(),
            0,
            (&raw mut number).cast(),
            size_of_val(&number) as u32,
            &mut n,
            null_mut(),
        ))?;
    }
    Ok(number)
}

struct DeviceList(HDEVINFO);
impl Drop for DeviceList {
    fn drop(&mut self) {
        // SAFETY: the list owns this valid SetupAPI information set.
        unsafe {
            SetupDiDestroyDeviceInfoList(self.0);
        }
    }
}

/// Only eject the removable disk node or its immediate removable parent.
/// Don't walk arbitrarily high up a device tree (e.g. to a whole USB hub).
fn removable_node(number: STORAGE_DEVICE_NUMBER) -> Result<u32> {
    let guid = GUID_DEVINTERFACE_DISK;
    // SAFETY: GUID and structures are live, all required cbSize fields set,
    // and the variable-sized path buffer is aligned to at least 8 bytes.
    unsafe {
        let raw = SetupDiGetClassDevsW(
            &guid,
            null(),
            null_mut(),
            DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
        );
        if raw == -1 {
            return Err(io::Error::last_os_error().into());
        }
        let list = DeviceList(raw);
        for i in 0.. {
            let mut interface = SP_DEVICE_INTERFACE_DATA {
                cbSize: size_of::<SP_DEVICE_INTERFACE_DATA>() as u32,
                ..Default::default()
            };
            if SetupDiEnumDeviceInterfaces(list.0, null(), &guid, i, &mut interface) == 0 {
                let e = io::Error::last_os_error();
                if e.raw_os_error() == Some(ERROR_NO_MORE_ITEMS as i32) {
                    break;
                }
                return Err(e.into());
            }
            let mut node = SP_DEVINFO_DATA {
                cbSize: size_of::<SP_DEVINFO_DATA>() as u32,
                ..Default::default()
            };
            let mut storage = vec![0u64; 8192];
            let raw = storage
                .as_mut_ptr()
                .cast::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>();
            (*raw).cbSize = size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
            if SetupDiGetDeviceInterfaceDetailW(
                list.0,
                &interface,
                raw,
                (storage.len() * 8) as u32,
                null_mut(),
                &mut node,
            ) == 0
            {
                continue;
            }
            let words = std::slice::from_raw_parts(
                storage.as_ptr().cast::<u16>().add(2),
                storage.len() * 4 - 2,
            );
            let file = query_handle(Path::new(&os_string(words)));
            let Ok(id) = file.and_then(|f| device_number(&f)) else {
                continue;
            };
            if id.DeviceType != number.DeviceType || id.DeviceNumber != number.DeviceNumber {
                continue;
            }
            let mut instance = node.DevInst;
            for _ in 0..2 {
                let (mut status, mut problem) = (0, 0);
                if CM_Get_DevNode_Status(&mut status, &mut problem, instance, 0) == CR_SUCCESS
                    && status & DN_REMOVABLE != 0
                {
                    return Ok(instance);
                }
                let mut parent = 0;
                if CM_Get_Parent(&mut parent, instance, 0) != CR_SUCCESS {
                    break;
                }
                instance = parent;
            }
            break;
        }
    }
    bail!("The drive has no safely ejectable device node")
}

pub fn eject(path: &Path, expected: &str, media: bool) -> Result<()> {
    let v = volume(path)?;
    ensure!(
        v.removable && !v.remote && !expected.is_empty() && v.serial.eq_ignore_ascii_case(expected),
        "Ejection requires a matching, pinned removable drive"
    );
    let letter = drive_letter(&v.root).context("Ejection needs a drive letter")?;
    let device = drive_path(letter);
    ensure!(
        volume(Path::new(&format!("{letter}:\\")))?.serial == v.serial,
        "Cannot eject a nested mount"
    );
    if media {
        let f = OpenOptions::new().read(true).write(true).open(&device)?;
        let mut n = 0;
        // SAFETY: this IOCTL has no input or output buffer. Never force dismount.
        unsafe {
            check(DeviceIoControl(
                f.as_raw_handle(),
                IOCTL_STORAGE_EJECT_MEDIA,
                null(),
                0,
                null_mut(),
                0,
                &mut n,
                null_mut(),
            ))?;
        }
    } else {
        let number = device_number(&query_handle(&device)?)?;
        let node = removable_node(number)?;
        let mut veto = 0;
        let mut reason = [0u16; 512];
        // SAFETY: node is the matching current disk, reason is writable.
        let status = unsafe {
            CM_Request_Device_EjectW(node, &mut veto, reason.as_mut_ptr(), reason.len() as u32, 0)
        };
        ensure!(
            status == CR_SUCCESS,
            "Eject veto {veto} (code {status}): {}",
            os_string(&reason).to_string_lossy()
        );
    }
    Ok(())
}
