//! Windows ownership boundary for an isolated SteamVR process tree.

use std::{
    ffi::{OsStr, OsString},
    io,
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::Path,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{
        ERROR_NO_MORE_FILES, HWND, INVALID_HANDLE_VALUE, LPARAM, WAIT_OBJECT_0, WAIT_TIMEOUT,
    },
    System::{
        Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
            TH32CS_SNAPPROCESS,
        },
        JobObjects::{
            CreateJobObjectW, IsProcessInJob, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
            SetInformationJobObject,
        },
        Threading::{
            CREATE_NO_WINDOW, CREATE_UNICODE_ENVIRONMENT, CreateProcessW,
            DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT,
            InitializeProcThreadAttributeList, OpenProcess, PROC_THREAD_ATTRIBUTE_JOB_LIST,
            PROCESS_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION, STARTF_USESHOWWINDOW,
            STARTUPINFOEXW, UpdateProcThreadAttribute, WaitForSingleObject,
        },
    },
    UI::WindowsAndMessaging::{
        EnumWindows, GW_OWNER, GWL_EXSTYLE, GetWindow, GetWindowLongW, GetWindowThreadProcessId,
        IsWindowVisible, PostMessageW, SW_HIDE, WM_CLOSE, WS_EX_TOOLWINDOW,
    },
};

/// Match only relevant images. A failed enumeration must not be mistaken for
/// an idle desktop.
pub(super) fn running() -> io::Result<Vec<(u32, String)>> {
    const NAMES: [&str; 4] = [
        "vrserver.exe",
        "vrstartup.exe",
        "vrmonitor.exe",
        "vrcompositor.exe",
    ];
    // SAFETY: the snapshot is owned for the duration of enumeration and the
    // entry is initialized with its required buffer size.
    unsafe {
        let handle = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if handle == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        let _snapshot = OwnedHandle::from_raw_handle(handle);
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut processes = Vec::new();
        let mut ok = Process32FirstW(handle, &mut entry);
        while ok != 0 {
            let end = entry
                .szExeFile
                .iter()
                .position(|&x| x == 0)
                .unwrap_or(entry.szExeFile.len());
            let name = String::from_utf16_lossy(&entry.szExeFile[..end]).to_ascii_lowercase();
            if NAMES.contains(&name.as_str()) {
                processes.push((entry.th32ProcessID, name));
            }
            ok = Process32NextW(handle, &mut entry);
        }
        let error = io::Error::last_os_error();
        if error.raw_os_error() != Some(ERROR_NO_MORE_FILES as i32) {
            return Err(error);
        }
        Ok(processes)
    }
}

/// Build the double-NUL-terminated Unicode environment locally. The core
/// and every unrelated program keep their own unmodified environment.
pub(super) fn environment(overrides: &[(&str, &Path)]) -> Vec<u16> {
    environment_from(std::env::vars_os(), overrides)
}

fn environment_from(
    inherited: impl Iterator<Item = (OsString, OsString)>,
    overrides: &[(&str, &Path)],
) -> Vec<u16> {
    let mut variables: Vec<_> = inherited
        .filter(|(key, _)| {
            // A parent test harness can otherwise force a different driver
            // or settings file even when the registry and config are correct.
            !key.eq_ignore_ascii_case("VR_FORCE_TEST_DRIVER")
                && !key.eq_ignore_ascii_case("VR_SETTINGS_FILE")
                // Only an explicitly isolated OpenHouse launch may set this.
                && !key.eq_ignore_ascii_case("PSVRP_OPENHOUSE_ROOM")
                // Serial, adapter and routing flags must all come from this
                // session, including when a single hand has been selected.
                && !key.to_ascii_uppercase().as_encoded_bytes().starts_with(b"PSVRP_FUSION_")
                && !overrides
                    .iter()
                    .any(|(name, _)| key.eq_ignore_ascii_case(name))
        })
        .collect();
    for &(key, path) in overrides {
        variables.push((OsString::from(key), path.as_os_str().to_owned()));
    }
    variables.sort_by_cached_key(|(name, _)| name.to_ascii_uppercase());
    let mut block = Vec::new();
    for (key, value) in variables {
        block.extend(key.encode_wide());
        block.push(b'=' as u16);
        block.extend(value.encode_wide());
        block.push(0);
    }
    block.push(0);
    block
}

#[test]
fn fusion_environment_replaces_inherited_serials_profiles_and_routes() {
    let inherited = [
        "PSVRP_FUSION_LEFT",
        "psvrp_fusion_left_profile",
        "PSVRP_FUSION_RIGHT",
        "PSVRP_FUSION_RIGHT_PROFILE",
        "Psvrp_Fusion_Routes",
        "PSVRP_KEEP",
    ]
    .into_iter()
    .map(|name| (OsString::from(name), OsString::from("old")));
    let block = environment_from(
        inherited,
        &[
            ("PSVRP_FUSION_LEFT", Path::new("LHR-A1B2C3D4")),
            ("PSVRP_FUSION_LEFT_PROFILE", Path::new("index")),
        ],
    );
    assert_eq!(
        String::from_utf16(&block).unwrap(),
        "PSVRP_FUSION_LEFT=LHR-A1B2C3D4\0PSVRP_FUSION_LEFT_PROFILE=index\0PSVRP_KEEP=old\0\0"
    );
}

fn wide(value: &OsStr) -> Vec<u16> {
    value.encode_wide().chain([0]).collect()
}

pub(super) struct Child {
    handle: OwnedHandle,
    pub id: u32,
}

impl Child {
    pub fn wait(&self, timeout_ms: u32) -> io::Result<bool> {
        // SAFETY: handle is the retained process handle, not a reusable PID.
        match unsafe { WaitForSingleObject(self.handle.as_raw_handle(), timeout_ms) } {
            WAIT_OBJECT_0 => Ok(true),
            WAIT_TIMEOUT => Ok(false),
            _ => Err(io::Error::last_os_error()),
        }
    }
    pub fn alive(&self) -> io::Result<bool> {
        Ok(!self.wait(0)?)
    }
}

pub(super) struct Job(OwnedHandle);

impl Job {
    pub fn new() -> io::Result<Self> {
        // SAFETY: no name or inheritable handles. The only job handle in
        // the entire process tree is retained by the owning core.
        unsafe {
            let handle = CreateJobObjectW(null(), null());
            if handle.is_null() {
                return Err(io::Error::last_os_error());
            }
            let job = Self(OwnedHandle::from_raw_handle(handle));
            let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            if SetInformationJobObject(
                handle,
                JobObjectExtendedLimitInformation,
                std::ptr::from_ref(&info).cast(),
                size_of_val(&info) as u32,
            ) == 0
            {
                return Err(io::Error::last_os_error());
            }
            Ok(job)
        }
    }

    /// Attach the new child at creation, closing the gap between spawning
    /// and assigning a job if this process is forcibly terminated.
    pub fn spawn(&self, exe: &Path, args: &str, environment: &[u16]) -> io::Result<Child> {
        if !environment.ends_with(&[0, 0]) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let dir = wide(exe.parent().ok_or(io::ErrorKind::InvalidInput)?.as_os_str());
        let mut command = OsString::from("\"");
        command.push(exe);
        command.push("\" ");
        command.push(args);
        let mut line = wide(&command);
        let program = wide(exe.as_os_str());
        let job = self.0.as_raw_handle();
        let mut bytes = 0;
        let mut process = PROCESS_INFORMATION::default();
        let mut startup = STARTUPINFOEXW::default();
        startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
        startup.StartupInfo.dwFlags = STARTF_USESHOWWINDOW;
        startup.StartupInfo.wShowWindow = SW_HIDE as u16;
        // SAFETY: size is determined before allocation. The aligned list
        // storage, the job entry and both Unicode strings remain valid
        // through CreateProcessW. No standard or job handles are inherited.
        unsafe {
            InitializeProcThreadAttributeList(null_mut(), 1, 0, &mut bytes);
            if bytes == 0 {
                return Err(io::Error::last_os_error());
            }
            let mut storage = vec![0usize; bytes.div_ceil(size_of::<usize>())];
            startup.lpAttributeList = storage.as_mut_ptr().cast();
            if InitializeProcThreadAttributeList(startup.lpAttributeList, 1, 0, &mut bytes) == 0 {
                return Err(io::Error::last_os_error());
            }
            let ok = UpdateProcThreadAttribute(
                startup.lpAttributeList,
                0,
                PROC_THREAD_ATTRIBUTE_JOB_LIST as usize,
                std::ptr::from_ref(&job).cast(),
                size_of_val(&job),
                null_mut(),
                null(),
            ) != 0
                && CreateProcessW(
                    program.as_ptr(),
                    line.as_mut_ptr(),
                    null(),
                    null(),
                    0,
                    EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT | CREATE_NO_WINDOW,
                    environment.as_ptr().cast(),
                    dir.as_ptr(),
                    &startup.StartupInfo,
                    &mut process,
                ) != 0;
            let result = if ok {
                drop(OwnedHandle::from_raw_handle(process.hThread));
                Ok(Child {
                    handle: OwnedHandle::from_raw_handle(process.hProcess),
                    id: process.dwProcessId,
                })
            } else {
                Err(io::Error::last_os_error())
            };
            DeleteProcThreadAttributeList(startup.lpAttributeList);
            result
        }
    }

    pub fn owns(&self, pid: u32) -> bool {
        // SAFETY: open only for identity verification. Failure never grants
        // permission to act on a window.
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if handle.is_null() {
                return false;
            }
            let _process = OwnedHandle::from_raw_handle(handle);
            let mut member = 0;
            IsProcessInJob(handle, self.0.as_raw_handle(), &mut member) != 0 && member != 0
        }
    }

    pub fn close_monitor(&self) -> bool {
        struct Close<'a> {
            job: &'a Job,
            monitor: u32,
            sent: bool,
        }
        unsafe extern "system" fn request(window: HWND, param: LPARAM) -> i32 {
            // SAFETY: EnumWindows invokes this synchronously with our stack
            // context. Only post to a main window in the owned job.
            unsafe {
                let state = &mut *(param as *mut Close<'_>);
                let mut pid = 0;
                GetWindowThreadProcessId(window, &mut pid);
                if pid == state.monitor
                    && IsWindowVisible(window) != 0
                    && GetWindow(window, GW_OWNER).is_null()
                    // vrmonitor also has an unowned notification window.
                    // Closing that would skip normal driver shutdown.
                    && GetWindowLongW(window, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW == 0
                    && state.job.owns(pid)
                {
                    state.sent = PostMessageW(window, WM_CLOSE, 0, 0) != 0;
                }
                i32::from(!state.sent)
            }
        }
        let Ok(active) = running() else { return false };
        for (pid, name) in active {
            if name == "vrmonitor.exe" && self.owns(pid) {
                let mut state = Close {
                    job: self,
                    monitor: pid,
                    sent: false,
                };
                // SAFETY: the callback retains no pointer after this call.
                unsafe {
                    EnumWindows(Some(request), std::ptr::from_mut(&mut state) as LPARAM);
                }
                if state.sent {
                    return true;
                }
            }
        }
        false
    }
}
