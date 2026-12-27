//! Session-only discovery for standard Windows x64 OpenXR loaders.
use std::{
    io,
    os::windows::{
        ffi::OsStrExt,
        io::{FromRawHandle, OwnedHandle},
    },
    path::Path,
    ptr::{null, null_mut},
};
use windows_sys::{
    Win32::{
        Foundation::{
            ERROR_ALREADY_EXISTS, ERROR_FILE_NOT_FOUND, GetLastError, INVALID_HANDLE_VALUE,
        },
        System::{Memory::*, Registry::*},
    },
    core::w,
};

const KEY: *const u16 = w!(r"SOFTWARE\Khronos\OpenXR\1\ApiLayers\Implicit");
const SESSION: *const u16 = w!(r"Local\PSVRP_Pro_QuadSession_1");
const MANIFEST: &str = r"openxr\psvrp_quad.json";
const SIZE: usize = size_of::<u32>();

// The manifest advertises extensions at enumeration time, before we can
// query the game. Keep it out of sessions using a different default runtime.
pub(super) fn steamvr_active() -> bool {
    let mut buffer = [0u16; 2048];
    let mut len = std::mem::size_of_val(&buffer) as u32;
    // SAFETY: fixed-size buffer, capacity in bytes, NUL-terminated key names.
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!(r"SOFTWARE\Khronos\OpenXR\1"),
            w!("ActiveRuntime"),
            RRF_RT_REG_SZ,
            null_mut(),
            buffer.as_mut_ptr().cast(),
            &mut len,
        )
    };
    status == 0
        && Path::new(String::from_utf16_lossy(&buffer).trim_end_matches('\0'))
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case("steamxr_win64.json"))
}

// Publish only the managed vrserver PID. The layer validates it against
// the driver-owned queue at xrCreateInstance.
fn publish(server: u32) -> io::Result<OwnedHandle> {
    // SAFETY: create a new process-local-session mapping, populate before
    // registering the layer. Never write an existing mapping.
    unsafe {
        let h = CreateFileMappingW(
            INVALID_HANDLE_VALUE,
            null(),
            PAGE_READWRITE,
            0,
            SIZE as u32,
            SESSION,
        );
        let err = GetLastError();
        if h.is_null() {
            return Err(io::Error::from_raw_os_error(err as i32));
        }
        let handle = OwnedHandle::from_raw_handle(h);
        if err == ERROR_ALREADY_EXISTS {
            return Err(io::Error::other("四视图会话已存在。"));
        }
        let view = MapViewOfFile(h, FILE_MAP_WRITE, 0, 0, SIZE);
        if view.Value.is_null() {
            return Err(io::Error::last_os_error());
        }
        view.Value.cast::<u32>().write(server);
        UnmapViewOfFile(view);
        Ok(handle)
    }
}

fn win(code: u32) -> io::Result<()> {
    if code == 0 {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(code as i32))
    }
}

// The manifest's full path is the registry value name. Never enumerate,
// reorder or rewrite another vendor's values, or override a disabled entry.
fn register(path: &[u16], install: bool) -> io::Result<()> {
    let mut key = null_mut();
    // SAFETY: path and KEY are NUL-terminated. Each opened key is closed
    // below. The value is always exactly one DWORD.
    unsafe {
        if install {
            win(RegCreateKeyExW(
                HKEY_CURRENT_USER,
                KEY,
                0,
                null(),
                0,
                KEY_SET_VALUE | KEY_QUERY_VALUE,
                null(),
                &mut key,
                null_mut(),
            ))?;
        } else {
            let code = RegOpenKeyExW(
                HKEY_CURRENT_USER,
                KEY,
                0,
                KEY_SET_VALUE | KEY_QUERY_VALUE,
                &mut key,
            );
            if code == ERROR_FILE_NOT_FOUND {
                return Ok(());
            }
            win(code)?;
        }
        let mut value = 0u32;
        let mut len = 4;
        let code = RegGetValueW(
            key,
            null(),
            path.as_ptr(),
            RRF_RT_REG_DWORD,
            null_mut(),
            (&mut value as *mut u32).cast(),
            &mut len,
        );
        let result = match (code, install) {
            (ERROR_FILE_NOT_FOUND, true) => win(RegSetValueExW(
                key,
                path.as_ptr(),
                0,
                REG_DWORD,
                0u32.to_le_bytes().as_ptr(),
                4,
            )),
            (ERROR_FILE_NOT_FOUND, false) => Ok(()),
            (0, false) if value == 0 => win(RegDeleteValueW(key, path.as_ptr())),
            (0, true) if value != 0 => Err(io::Error::other("当前用户已在外部禁用此 OpenXR 层。")),
            (0, _) => Ok(()),
            _ => win(code),
        };
        RegCloseKey(key);
        result
    }
}

fn manifest(driver: &Path) -> Vec<u16> {
    driver
        .join(MANIFEST)
        .as_os_str()
        .encode_wide()
        .chain([0])
        .collect()
}

pub(super) fn cleanup(driver: &Path) {
    // Recover only this installation's orphaned entry after abrupt exit.
    // SAFETY: open without creation and close our own handle immediately.
    unsafe {
        let handle = OpenFileMappingW(FILE_MAP_READ, 0, SESSION);
        if !handle.is_null() {
            drop(OwnedHandle::from_raw_handle(handle));
        } else if GetLastError() == ERROR_FILE_NOT_FOUND {
            let _ = register(&manifest(driver), false);
        }
    }
}

pub(super) struct Registration {
    name: Vec<u16>,
    _session: OwnedHandle,
}
impl Registration {
    pub(super) fn start(driver: &Path, server: u32) -> io::Result<Self> {
        if !driver.join(MANIFEST).is_file() || !driver.join(r"openxr\psvrp_quad.dll").is_file() {
            return Err(io::Error::other("缺少 OpenXR 四视图组件。"));
        }
        let name = manifest(driver);
        let mapping = publish(server)?;
        register(&name, true)?;
        Ok(Self {
            name,
            _session: mapping,
        })
    }
}
impl Drop for Registration {
    fn drop(&mut self) {
        if let Err(e) = register(&self.name, false) {
            eprintln!("OpenXR layer cleanup: {e}");
        }
    }
}
