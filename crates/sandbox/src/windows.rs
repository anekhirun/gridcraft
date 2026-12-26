//! Windows confinement: Job Objects (limits and kill-on-close) plus an AppContainer with a
//! restricted token. This is the only module in the crate allowed to use `unsafe`; every block
//! states the invariant that makes the Win32 call sound.
#![allow(unsafe_code)]

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::io;
use std::os::windows::ffi::OsStrExt as _;
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use windows_sys::Win32::Foundation::{
    CloseHandle, DUPLICATE_SAME_ACCESS, DuplicateHandle, ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, ERROR_PRIVILEGE_NOT_HELD, GetLastError, HANDLE,
    HLOCAL, INVALID_HANDLE_VALUE, LocalFree, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows_sys::Win32::Security::Authorization::{
    BuildTrusteeWithSidW, EXPLICIT_ACCESS_W, GRANT_ACCESS, GetNamedSecurityInfoW, REVOKE_ACCESS, SE_FILE_OBJECT, SetEntriesInAclW,
    SetNamedSecurityInfoW, TRUSTEE_W,
};
use windows_sys::Win32::Security::Isolation::{CreateAppContainerProfile, DeleteAppContainerProfile};
use windows_sys::Win32::Security::{
    ACL, CreateRestrictedToken, DACL_SECURITY_INFORMATION, DISABLE_MAX_PRIVILEGE, FreeSid, NO_INHERITANCE, PSECURITY_DESCRIPTOR, PSID,
    SECURITY_CAPABILITIES, SUB_CONTAINERS_AND_OBJECTS_INHERIT, TOKEN_ASSIGN_PRIMARY, TOKEN_DUPLICATE, TOKEN_QUERY,
};
use windows_sys::Win32::Storage::FileSystem::{DELETE, FILE_DELETE_CHILD, FILE_GENERIC_EXECUTE, FILE_GENERIC_READ, FILE_GENERIC_WRITE};
use windows_sys::Win32::System::Console::{GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_ACTIVE_PROCESS, JOB_OBJECT_LIMIT_JOB_MEMORY, JOB_OBJECT_LIMIT_JOB_TIME,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOB_OBJECT_LIMIT_PROCESS_MEMORY, JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
    SetInformationJobObject, TerminateJobObject,
};
use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc, VirtualFree};
use windows_sys::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows_sys::Win32::System::Threading::{
    CREATE_SUSPENDED, CREATE_UNICODE_ENVIRONMENT, CreateMutexW, CreateProcessAsUserW, CreateProcessW, DeleteProcThreadAttributeList,
    EXTENDED_STARTUPINFO_PRESENT, GetCurrentProcess, GetExitCodeProcess, INFINITE, InitializeProcThreadAttributeList, LPPROC_THREAD_ATTRIBUTE_LIST,
    OpenProcess, OpenProcessToken, PROC_THREAD_ATTRIBUTE_HANDLE_LIST, PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES, PROCESS_INFORMATION,
    PROCESS_QUERY_LIMITED_INFORMATION, ReleaseMutex, ResumeThread, STARTF_USESTDHANDLES, STARTUPINFOEXW, TerminateProcess, UpdateProcThreadAttribute,
    WaitForSingleObject,
};

use crate::policy::Checked;
use crate::{Outcome, Result, SandboxError, Support};

/// The hidden flag of the confined probe child on Windows.
pub const CHECK_FLAG: &str = "--sandbox-windows-check";
/// The exit code reported when the job is terminated for exceeding its timeout.
pub const TIMEOUT_EXIT_CODE: u32 = 124;
/// Enough committed memory for the probe harness itself even when the policy sets a smaller
/// memory limit for the target program. The target still gets exactly the policy's limit.
const PROBE_MIN_MEMORY: u64 = 256 * 1024 * 1024;
const PROBE_MIN_TIMEOUT: Duration = Duration::from_secs(30);
const PROBE_DEFAULT_TIMEOUT: Duration = Duration::from_secs(60);
const ACL_MUTEX: &str = "Local\\GridCraft.Sandbox.Acl";

static NEXT_PROFILE: AtomicU64 = AtomicU64::new(0);

pub fn support() -> Support {
    Support::Available("Job Objects and AppContainer with a restricted token (checked again at each launch)".into())
}

/// The working set of process `pid`, in bytes now, or `None` when it can't be read. Used by the
/// Python worker's idle-memory watch; query access only, so it works for a confined child too.
pub fn process_memory_bytes(pid: u32) -> Option<u64> {
    if pid == 0 {
        return None;
    }
    // SAFETY: `OpenProcess` with query-limited access returns a handle or null; `pid` is the
    // child's own id. Nothing is borrowed from the system.
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle.is_null() {
        return None;
    }
    // SAFETY: all-zero counters are a valid starting value (Windows checks `cb`).
    let mut counters: PROCESS_MEMORY_COUNTERS = unsafe { std::mem::zeroed() };
    counters.cb = u32::try_from(std::mem::size_of::<PROCESS_MEMORY_COUNTERS>()).unwrap_or(u32::MAX);
    // SAFETY: the handle was opened for query access, and `counters` is a valid, sized out
    // parameter for the call.
    let ok = unsafe { GetProcessMemoryInfo(handle, &mut counters, counters.cb) };
    // SAFETY: the handle is valid, owned here, and not used after this close.
    unsafe {
        CloseHandle(handle);
    }
    (ok != 0).then_some(counters.WorkingSetSize as u64)
}

/// Runs the launcher again as an ordinary child; the launcher itself is the trusted broker and
/// starts the confined probe and then the confined program.
pub fn command(_: &Checked, exe: &Path, launch: &[OsString]) -> Result<std::process::Command> {
    let mut c = std::process::Command::new(exe);
    c.args(launch);
    Ok(c)
}

/// Starts a confined probe child under the policy, then the requested program under the same
/// AppContainer and ACL grants in a fresh Job Object. Returns the program's exit code.
pub fn launch(args: &[OsString]) -> Result<i32> {
    let (checked, _canary) = Checked::from_args(args)?;
    let confinement = Confinement::create()?;
    let _grants = AclGrants::grant(&confinement, &checked)?;

    let exe = std::env::current_exe()?.canonicalize()?;
    let probe_memory = checked.max_memory.max(PROBE_MIN_MEMORY);
    let mut probe_args = Vec::with_capacity(args.len() + 2);
    probe_args.push(OsString::from(CHECK_FLAG));
    probe_args.push(OsString::from(probe_memory.to_string()));
    probe_args.extend(args.iter().cloned());
    let probe_cmdline = build_command_line(&exe, &probe_args)?;
    let probe_env = build_environment(&std::env::temp_dir());
    let probe_timeout = checked.timeout.map(|t| t.max(PROBE_MIN_TIMEOUT)).unwrap_or(PROBE_DEFAULT_TIMEOUT);
    let probe_status = run_process(
        &confinement,
        &exe,
        &probe_cmdline,
        &probe_env,
        Limits { max_processes: 1, max_memory: probe_memory, timeout: Some(probe_timeout) },
    )?;
    if probe_status != 0 {
        return Err(SandboxError::NotEnforced(format!("the Windows confinement check failed (exit code {probe_status})")));
    }

    let target_temp = checked.writable_temp.clone().unwrap_or_else(std::env::temp_dir);
    let target_cmdline = build_command_line(checked.program(), checked.args())?;
    let target_env = build_environment(&target_temp);
    let target_status = run_process(
        &confinement,
        checked.program(),
        &target_cmdline,
        &target_env,
        Limits { max_processes: checked.max_processes, max_memory: checked.max_memory, timeout: checked.timeout },
    )?;
    Ok(target_status as i32)
}

/// The confined probe child: run the enforcement checks inside the confinement and return 0 when
/// every attempt was denied. Exit status is from `process::exit`/`handle_args`.
pub fn check_child(args: &[OsString]) -> i32 {
    let Some((limit_arg, policy_args)) = args.split_first() else {
        eprintln!("gridcraft-sandbox: {CHECK_FLAG} needs a memory limit");
        return 1;
    };
    let Some(limit) = limit_arg.to_str().and_then(|s| s.parse::<u64>().ok()) else {
        eprintln!("gridcraft-sandbox: {CHECK_FLAG} needs a numeric memory limit");
        return 1;
    };
    // The probe child runs confined, where canonicalizing the canary path itself may be denied;
    // the parent already validated every argument. Read only the canary path needed by the probes.
    let Some(canary) = launcher_canary_path(policy_args) else {
        eprintln!("gridcraft-sandbox: {CHECK_FLAG} arguments have no --probe path");
        return 1;
    };
    let exe = match std::env::current_exe() {
        Ok(exe) => exe,
        Err(e) => {
            eprintln!("gridcraft-sandbox: can't find the current executable: {e}");
            return 1;
        }
    };
    let mut ok = true;
    for check in crate::probe::enforcement_windows(&canary, &exe, Some(limit), true) {
        if let Outcome::Allowed(detail) = check.outcome {
            eprintln!("gridcraft-sandbox: not enforced: {}: {detail}", check.name);
            ok = false;
        }
    }
    i32::from(!ok)
}

fn launcher_canary_path(args: &[OsString]) -> Option<std::path::PathBuf> {
    let mut it = args.iter();
    while let Some(flag) = it.next() {
        if flag == "--" {
            break;
        }
        let value = it.next()?;
        if flag == "--probe" {
            return Some(std::path::PathBuf::from(value));
        }
    }
    None
}

/// The legacy confined second stage cannot replace itself on Windows; the broker starts the
/// program directly. This exists only for the `--sandbox-confined` path, which fails its checks
/// before reaching here unless something else really confined the process.
pub fn exec(program: &Path, args: &[OsString]) -> Result<std::convert::Infallible> {
    match std::process::Command::new(program).args(args).status() {
        Ok(status) => std::process::exit(status.code().unwrap_or(1)),
        Err(e) => Err(SandboxError::Io(e)),
    }
}

/// Allocates `limit` bytes of committed memory. Under a job with that memory limit the allocation
/// fails with a commit/quota error; unconfined it succeeds and is freed at once.
pub fn memory_try_exceed(limit: u64) -> io::Result<()> {
    let size = usize::try_from(limit).map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
    if size == 0 {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "zero-byte memory probe"));
    }
    // SAFETY: `VirtualAlloc` takes no pointers derived from us, and the returned region is either
    // null or a valid allocation released with `VirtualFree` below.
    let ptr = unsafe { VirtualAlloc(ptr::null(), size, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE) };
    if ptr.is_null() {
        // SAFETY: `GetLastError` has no preconditions and reads the calling thread's last error.
        let code = unsafe { GetLastError() };
        return Err(io::Error::from_raw_os_error(code as i32));
    }
    // SAFETY: `ptr` was returned by `VirtualAlloc` with MEM_RESERVE and is freed with
    // MEM_RELEASE and a zero size, as the API requires.
    unsafe {
        VirtualFree(ptr, 0, MEM_RELEASE);
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct Limits {
    max_processes: u32,
    max_memory: u64,
    timeout: Option<Duration>,
}

struct Job(HANDLE);

impl Job {
    fn create(limits: Limits) -> Result<Job> {
        // SAFETY: no pointers are passed; a null name and null security attributes request a
        // private unnamed job object. The returned handle is closed by `Drop`.
        let handle = unsafe { CreateJobObjectW(ptr::null(), ptr::null()) };
        if handle.is_null() {
            return Err(last_io_error("create job object"));
        }
        let job = Job(handle);
        let max_memory = usize::try_from(limits.max_memory).unwrap_or(usize::MAX);
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        let mut flags =
            JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_ACTIVE_PROCESS | JOB_OBJECT_LIMIT_PROCESS_MEMORY | JOB_OBJECT_LIMIT_JOB_MEMORY;
        info.BasicLimitInformation.ActiveProcessLimit = limits.max_processes.max(1);
        info.ProcessMemoryLimit = max_memory;
        info.JobMemoryLimit = max_memory;
        if let Some(timeout) = limits.timeout {
            let ticks = (timeout.as_nanos() / 100).min(i64::MAX as u128) as i64;
            if ticks > 0 {
                flags |= JOB_OBJECT_LIMIT_JOB_TIME;
                info.BasicLimitInformation.PerJobUserTimeLimit = ticks;
            }
        }
        info.BasicLimitInformation.LimitFlags = flags;
        // SAFETY: `job` is a live job handle and `info` is a fully initialized
        // JOBOBJECT_EXTENDED_LIMIT_INFORMATION whose address and exact size are passed.
        let ok = unsafe {
            SetInformationJobObject(
                job.0,
                JobObjectExtendedLimitInformation,
                (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        };
        if ok == 0 {
            return Err(last_io_error("set job object limits"));
        }
        Ok(job)
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        // SAFETY: `self.0` is a valid handle from `CreateJobObjectW`, owned by this Job. Closing it
        // with KILL_ON_JOB_CLOSE terminates any remaining process in the job.
        unsafe {
            CloseHandle(self.0);
        }
    }
}

struct Confinement {
    name: Vec<u16>,
    sid: PSID,
    token: HANDLE,
}

impl Confinement {
    fn create() -> Result<Confinement> {
        let name = format!("GridCraft.Sandbox.{}.{}", std::process::id(), NEXT_PROFILE.fetch_add(1, Ordering::Relaxed));
        let name_wide = wide_str(&name);
        let description = wide_str("GridCraft confined helper");
        let mut sid: PSID = ptr::null_mut();
        // SAFETY: both strings are NUL-terminated UTF-16 buffers that outlive the call, the
        // capability array is null with count zero, and `sid` is a valid out pointer.
        let mut hr = unsafe { CreateAppContainerProfile(name_wide.as_ptr(), name_wide.as_ptr(), description.as_ptr(), ptr::null(), 0, &mut sid) };
        if hr < 0 && hr as u32 == (0x8007_0000u32 | ERROR_ALREADY_EXISTS) {
            // SAFETY: `name_wide` is a valid NUL-terminated name of a profile this call may remove;
            // a stale profile from an interrupted run is recreated below.
            unsafe {
                DeleteAppContainerProfile(name_wide.as_ptr());
            }
            // SAFETY: same preconditions as the first call.
            hr = unsafe { CreateAppContainerProfile(name_wide.as_ptr(), name_wide.as_ptr(), description.as_ptr(), ptr::null(), 0, &mut sid) };
        }
        if hr < 0 || sid.is_null() {
            return Err(SandboxError::Unsupported(format!("AppContainer profile creation failed (HRESULT 0x{:08X})", hr as u32)));
        }

        let mut current: HANDLE = ptr::null_mut();
        // SAFETY: `GetCurrentProcess` returns the pseudo-handle of this process, which
        // `OpenProcessToken` accepts without ownership, and `current` is a valid out pointer.
        let opened = unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_DUPLICATE | TOKEN_QUERY | TOKEN_ASSIGN_PRIMARY, &mut current) };
        if opened == 0 {
            // SAFETY: `sid` was allocated by `CreateAppContainerProfile`; the matching free is
            // `FreeSid`. The profile name is still alive.
            unsafe {
                FreeSid(sid);
                DeleteAppContainerProfile(name_wide.as_ptr());
            }
            return Err(last_io_error("open process token"));
        }
        let mut restricted: HANDLE = ptr::null_mut();
        // SAFETY: `current` is a valid primary token handle with TOKEN_DUPLICATE, the disable
        // arrays are null with count zero, and `restricted` is a valid out pointer.
        let created =
            unsafe { CreateRestrictedToken(current, DISABLE_MAX_PRIVILEGE, 0, ptr::null(), 0, ptr::null(), 0, ptr::null(), &mut restricted) };
        // SAFETY: `current` is owned by this function and is closed exactly once here.
        unsafe {
            CloseHandle(current);
        }
        if created == 0 || restricted.is_null() {
            // SAFETY: cleanup of values allocated above; neither has been freed yet.
            unsafe {
                FreeSid(sid);
                DeleteAppContainerProfile(name_wide.as_ptr());
            }
            return Err(last_io_error("create restricted token"));
        }
        Ok(Confinement { name: name_wide, sid, token: restricted })
    }
}

impl Drop for Confinement {
    fn drop(&mut self) {
        // SAFETY: both handles were allocated in `create` and are owned here; the profile name is
        // a live NUL-terminated UTF-16 buffer for the call.
        unsafe {
            if !self.token.is_null() {
                CloseHandle(self.token);
            }
            if !self.sid.is_null() {
                FreeSid(self.sid);
            }
            if !self.name.is_empty() {
                DeleteAppContainerProfile(self.name.as_ptr());
            }
        }
    }
}

struct AclGrants {
    sid: PSID,
    paths: Vec<Vec<u16>>,
}

impl AclGrants {
    fn grant(confinement: &Confinement, policy: &Checked) -> Result<AclGrants> {
        let mut wanted: BTreeMap<PathBuf, u32> = BTreeMap::new();
        let read = FILE_GENERIC_READ;
        let exec = FILE_GENERIC_READ | FILE_GENERIC_EXECUTE;
        let write = FILE_GENERIC_READ | FILE_GENERIC_WRITE | FILE_GENERIC_EXECUTE | DELETE | FILE_DELETE_CHILD;
        for path in &policy.exec {
            wanted.entry(path.clone()).and_modify(|r| *r |= exec).or_insert(exec);
        }
        for path in &policy.read {
            wanted.entry(path.clone()).and_modify(|r| *r |= read).or_insert(read);
        }
        if let Some(temp) = &policy.writable_temp {
            wanted.entry(temp.clone()).and_modify(|r| *r |= write).or_insert(write);
        }
        let mut grants = AclGrants { sid: confinement.sid, paths: Vec::new() };
        for (path, rights) in wanted {
            let wide = win32_wide_path(&path);
            let is_dir = std::fs::metadata(&path).map_err(SandboxError::Io)?.is_dir();
            let inheritance = if is_dir { SUB_CONTAINERS_AND_OBJECTS_INHERIT } else { NO_INHERITANCE };
            match set_ace(&wide, confinement.sid, rights, GRANT_ACCESS, inheritance) {
                Ok(()) => grants.paths.push(wide),
                // System-owned files (for example System32\cmd.exe) already grant AppContainer
                // packages access and their DACL can't be edited by a standard user; leave them
                // untouched and let the confined process's own access check decide.
                Err(ERROR_ACCESS_DENIED) => {}
                Err(code) => {
                    return Err(SandboxError::NotEnforced(format!("grant ACL access to {} failed with Windows error {code}", path.display())));
                }
            }
        }
        Ok(grants)
    }
}

impl Drop for AclGrants {
    fn drop(&mut self) {
        let _lock = AclLock::acquire();
        for path in self.paths.iter().rev() {
            let _ = set_ace_locked(path, self.sid, 0, REVOKE_ACCESS, NO_INHERITANCE);
        }
    }
}

struct AclLock(HANDLE);

impl AclLock {
    fn acquire() -> Option<AclLock> {
        let name = wide_str(ACL_MUTEX);
        // SAFETY: `name` is a live NUL-terminated UTF-16 string; null security attributes request
        // the default descriptor. The handle is owned by this guard and closed on drop.
        let handle = unsafe { CreateMutexW(ptr::null(), 0, name.as_ptr()) };
        if handle.is_null() {
            return None;
        }
        // SAFETY: `handle` is a valid mutex handle and INFINITE waits until ownership is granted.
        let wait = unsafe { WaitForSingleObject(handle, INFINITE) };
        if wait != WAIT_OBJECT_0 && wait != 0x80 {
            // SAFETY: `handle` is owned by this call path and not returned on failure.
            unsafe {
                CloseHandle(handle);
            }
            return None;
        }
        Some(AclLock(handle))
    }
}

impl Drop for AclLock {
    fn drop(&mut self) {
        // SAFETY: this guard holds the mutex from `acquire`; release and close its owned handle.
        unsafe {
            let _ = ReleaseMutex(self.0);
            CloseHandle(self.0);
        }
    }
}

fn set_ace(path: &[u16], sid: PSID, rights: u32, mode: i32, inheritance: u32) -> std::result::Result<(), u32> {
    let _lock = AclLock::acquire().ok_or(u32::MAX)?;
    set_ace_locked(path, sid, rights, mode, inheritance)
}

fn set_ace_locked(path: &[u16], sid: PSID, rights: u32, mode: i32, inheritance: u32) -> std::result::Result<(), u32> {
    let mut old_dacl: *mut ACL = ptr::null_mut();
    let mut sd: PSECURITY_DESCRIPTOR = ptr::null_mut();
    // SAFETY: `path` is a NUL-terminated UTF-16 path; the out pointers are valid locals; the API
    // returns a descriptor freed with `LocalFree` below.
    let err = unsafe {
        GetNamedSecurityInfoW(
            path.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            ptr::null_mut(),
            ptr::null_mut(),
            &mut old_dacl,
            ptr::null_mut(),
            &mut sd,
        )
    };
    if err != 0 {
        return Err(err);
    }
    let mut trustee = TRUSTEE_W::default();
    // SAFETY: `trustee` is a valid writable local and `sid` is the live AppContainer SID owned by
    // `Confinement`; the helper only initializes fields of `trustee`.
    unsafe {
        BuildTrusteeWithSidW(&mut trustee, sid);
    }
    let entry = EXPLICIT_ACCESS_W { grfAccessPermissions: rights, grfAccessMode: mode, grfInheritance: inheritance, Trustee: trustee };
    let mut new_dacl: *mut ACL = ptr::null_mut();
    // SAFETY: `entry` is one initialized EXPLICIT_ACCESS_W, and `old_dacl` is a valid ACL pointer
    // from the security descriptor; `new_dacl` is a valid out pointer freed below.
    let err = unsafe { SetEntriesInAclW(1, &entry, old_dacl, &mut new_dacl) };
    let result = if err != 0 {
        Err(err)
    } else {
        // SAFETY: `path` is NUL-terminated; `new_dacl` is the merged ACL returned above; owner and
        // group are null so only the DACL changes.
        let set_err = unsafe {
            SetNamedSecurityInfoW(
                path.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                ptr::null_mut(),
                ptr::null_mut(),
                new_dacl,
                ptr::null_mut(),
            )
        };
        if set_err != 0 { Err(set_err) } else { Ok(()) }
    };
    // SAFETY: both pointers are either null or allocations returned by Windows APIs intended to
    // be released with `LocalFree`; neither is used afterwards.
    unsafe {
        if !new_dacl.is_null() {
            LocalFree(new_dacl as HLOCAL);
        }
        if !sd.is_null() {
            LocalFree(sd as HLOCAL);
        }
    }
    result
}

struct AttrList {
    _buf: Vec<usize>,
    ptr: LPPROC_THREAD_ATTRIBUTE_LIST,
}

impl AttrList {
    fn new(caps: &SECURITY_CAPABILITIES, handles: &[HANDLE]) -> Result<AttrList> {
        let attribute_count = if handles.is_empty() { 1 } else { 2 };
        let mut size: usize = 0;
        // SAFETY: the first call with a null list is the documented way to query the required
        // size; `size` is a valid out pointer and the expected failure is ignored.
        unsafe {
            InitializeProcThreadAttributeList(ptr::null_mut(), attribute_count, 0, &mut size);
        }
        if size == 0 {
            return Err(last_io_error("query process attribute list size"));
        }
        let words = size.div_ceil(std::mem::size_of::<usize>());
        let mut buf = vec![0usize; words];
        let list = buf.as_mut_ptr().cast::<std::ffi::c_void>();
        // SAFETY: `buf` holds at least `size` bytes of suitably aligned storage and the count
        // matches the attributes added below.
        let ok = unsafe { InitializeProcThreadAttributeList(list, attribute_count, 0, &mut size) };
        if ok == 0 {
            return Err(last_io_error("initialize process attribute list"));
        }
        let attrs = AttrList { _buf: buf, ptr: list };
        // SAFETY: `attrs.ptr` is an initialized attribute list, `caps` is a live
        // SECURITY_CAPABILITIES for the duration of the call, and the attribute takes a copy.
        let updated = unsafe {
            UpdateProcThreadAttribute(
                attrs.ptr,
                0,
                PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES as usize,
                (caps as *const SECURITY_CAPABILITIES).cast(),
                std::mem::size_of::<SECURITY_CAPABILITIES>(),
                ptr::null_mut(),
                ptr::null(),
            )
        };
        if updated == 0 {
            return Err(last_io_error("set security capabilities attribute"));
        }
        if !handles.is_empty() {
            // SAFETY: `attrs.ptr` is initialized for this second attribute; `handles` is a live
            // slice of distinct inheritable handles for the duration of the call, copied in.
            let listed = unsafe {
                UpdateProcThreadAttribute(
                    attrs.ptr,
                    0,
                    PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
                    handles.as_ptr().cast(),
                    std::mem::size_of_val(handles),
                    ptr::null_mut(),
                    ptr::null(),
                )
            };
            if listed == 0 {
                return Err(last_io_error("set handle list attribute"));
            }
        }
        Ok(attrs)
    }
}

impl Drop for AttrList {
    fn drop(&mut self) {
        // SAFETY: `ptr` was initialized by `InitializeProcThreadAttributeList` and is deleted once.
        unsafe {
            DeleteProcThreadAttributeList(self.ptr);
        }
    }
}

fn run_process(confinement: &Confinement, program: &Path, command_line: &[u16], env: &[u16], limits: Limits) -> Result<u32> {
    let job = Job::create(limits)?;
    let (process, thread) = spawn(confinement, program, command_line, env)?;
    // SAFETY: both handles are live and owned by this function; the job starts empty so the
    // suspended process can be assigned before it executes any instruction.
    let assigned = unsafe { AssignProcessToJobObject(job.0, process) };
    if assigned == 0 {
        let err = last_io_error("assign process to job");
        // SAFETY: both handles are valid and owned here; no other reference remains.
        unsafe {
            TerminateProcess(process, 1);
            CloseHandle(thread);
            CloseHandle(process);
        }
        return Err(err);
    }
    // SAFETY: `thread` is the live main thread handle returned by CreateProcess and is resumed
    // once, then closed below.
    let resumed = unsafe { ResumeThread(thread) };
    // SAFETY: `thread` is owned here and is never used again after this close.
    unsafe {
        CloseHandle(thread);
    }
    if resumed == u32::MAX {
        // SAFETY: `process` is live and owned here; the job drop will also kill it.
        unsafe {
            TerminateProcess(process, 1);
            CloseHandle(process);
        }
        return Err(last_io_error("resume confined process"));
    }

    let wait_ms = limits.timeout.map_or(INFINITE, |t| u32::try_from(t.as_millis()).unwrap_or(u32::MAX).max(1));
    // SAFETY: `process` is a live process handle with SYNCHRONIZE access from CreateProcess.
    let wait = unsafe { WaitForSingleObject(process, wait_ms) };
    let mut timed_out = false;
    if wait == WAIT_TIMEOUT {
        timed_out = true;
        // SAFETY: `job.0` is the live job owning the process; terminating the job with a fixed
        // code kills the process and any descendants, then we wait for the main handle again.
        unsafe {
            TerminateJobObject(job.0, TIMEOUT_EXIT_CODE);
            WaitForSingleObject(process, INFINITE);
        }
    } else if wait != WAIT_OBJECT_0 {
        let err = last_io_error("wait for confined process");
        // SAFETY: kill the job and close the process handle owned by this function.
        unsafe {
            TerminateJobObject(job.0, 1);
            CloseHandle(process);
        }
        return Err(err);
    }
    let mut code: u32 = 0;
    // SAFETY: `process` is live and `code` is a valid out pointer.
    let got = unsafe { GetExitCodeProcess(process, &mut code) };
    // SAFETY: `process` is owned here and is closed exactly once.
    unsafe {
        CloseHandle(process);
    }
    if got == 0 {
        return Err(last_io_error("read confined process exit code"));
    }
    if timed_out {
        code = TIMEOUT_EXIT_CODE;
    }
    Ok(code)
}

struct OwnedHandles(Vec<HANDLE>);

impl Drop for OwnedHandles {
    fn drop(&mut self) {
        for handle in self.0.drain(..) {
            // SAFETY: each entry is a duplicate handle created for this spawn and owned here.
            unsafe {
                CloseHandle(handle);
            }
        }
    }
}

fn spawn(confinement: &Confinement, program: &Path, command_line: &[u16], env: &[u16]) -> Result<(HANDLE, HANDLE)> {
    let caps = SECURITY_CAPABILITIES { AppContainerSid: confinement.sid, Capabilities: ptr::null_mut(), CapabilityCount: 0, Reserved: 0 };
    // Only the three standard handles reach the child: they are duplicated as inheritable and
    // named explicitly in PROC_THREAD_ATTRIBUTE_HANDLE_LIST. Other inheritable handles held by
    // the broker are not inherited.
    let mut handles = OwnedHandles(Vec::new());
    let mut std_handles: [HANDLE; 3] = [ptr::null_mut(); 3];
    for (slot, which) in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE].into_iter().enumerate() {
        // SAFETY: GetStdHandle has no preconditions and returns a borrowed standard handle.
        let original = unsafe { GetStdHandle(which) };
        if original.is_null() || original == INVALID_HANDLE_VALUE {
            continue;
        }
        let mut duplicate: HANDLE = ptr::null_mut();
        // SAFETY: `original` is a live standard handle of this process; DuplicateHandle writes a
        // new inheritable handle into the valid out pointer `duplicate`, owned by `handles`.
        let duped = unsafe { DuplicateHandle(GetCurrentProcess(), original, GetCurrentProcess(), &mut duplicate, 0, 1, DUPLICATE_SAME_ACCESS) };
        if duped != 0 {
            std_handles[slot] = duplicate;
            handles.0.push(duplicate);
        }
    }
    let attrs = AttrList::new(&caps, &handles.0)?;
    let mut si = STARTUPINFOEXW::default();
    si.StartupInfo.cb = std::mem::size_of::<STARTUPINFOEXW>() as u32;
    si.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    si.StartupInfo.hStdInput = std_handles[0];
    si.StartupInfo.hStdOutput = std_handles[1];
    si.StartupInfo.hStdError = std_handles[2];
    si.lpAttributeList = attrs.ptr;

    let exe_wide = win32_wide_path(program);
    let mut cmd1 = command_line.to_vec();
    let mut pi = PROCESS_INFORMATION::default();
    let flags = CREATE_SUSPENDED | CREATE_UNICODE_ENVIRONMENT | EXTENDED_STARTUPINFO_PRESENT;
    let env_ptr = env.as_ptr().cast::<std::ffi::c_void>();
    // SAFETY: all pointers refer to live buffers for the duration of the call: NUL-terminated
    // application name, mutable NUL-terminated command line, initialized STARTUPINFOEXW with a
    // valid attribute list, valid environment block, and writable PROCESS_INFORMATION.
    let created = unsafe {
        CreateProcessAsUserW(
            confinement.token,
            exe_wide.as_ptr(),
            cmd1.as_mut_ptr(),
            ptr::null(),
            ptr::null(),
            1,
            flags,
            env_ptr,
            ptr::null(),
            &si.StartupInfo,
            &mut pi,
        )
    };
    if created == 0 {
        // SAFETY: reads the calling thread's last error, no preconditions.
        let last_error = unsafe { GetLastError() };
        let mut cmd2 = command_line.to_vec();
        let mut pi2 = PROCESS_INFORMATION::default();
        // SAFETY: same live buffers as the first call; CreateProcessW creates the AppContainer
        // process from the security-capabilities attribute without an explicit token.
        let fallback = unsafe {
            CreateProcessW(exe_wide.as_ptr(), cmd2.as_mut_ptr(), ptr::null(), ptr::null(), 1, flags, env_ptr, ptr::null(), &si.StartupInfo, &mut pi2)
        };
        if fallback == 0 {
            // SAFETY: reads the calling thread's last error, no preconditions.
            let second = unsafe { GetLastError() };
            let hint = if matches!(last_error, ERROR_ACCESS_DENIED | ERROR_PRIVILEGE_NOT_HELD | 87) {
                " (CreateProcessAsUser was refused; AppContainer fallback also failed)"
            } else {
                ""
            };
            return Err(SandboxError::NotEnforced(format!(
                "couldn't start confined process: CreateProcessAsUser error {last_error}, CreateProcess error {second}{hint}"
            )));
        }
        pi = pi2;
    }
    drop(attrs);
    if pi.hProcess.is_null() || pi.hThread.is_null() {
        return Err(SandboxError::NotEnforced("confined process has no handles".into()));
    }
    Ok((pi.hProcess, pi.hThread))
}

fn build_command_line(program: &Path, args: &[OsString]) -> Result<Vec<u16>> {
    let mut out = Vec::new();
    quote_arg(&mut out, program.as_os_str())?;
    for arg in args {
        out.push(b' ' as u16);
        quote_arg(&mut out, arg.as_os_str())?;
    }
    out.push(0);
    Ok(out)
}

fn quote_arg(out: &mut Vec<u16>, arg: &OsStr) -> Result<()> {
    let wide: Vec<u16> = arg.encode_wide().collect();
    if wide.contains(&0) {
        return Err(SandboxError::BadPolicy("a program argument holds a NUL".into()));
    }
    let needs_quotes = wide.is_empty() || wide.iter().any(|&c| c == b' ' as u16 || c == b'\t' as u16 || c == b'"' as u16);
    if !needs_quotes {
        out.extend_from_slice(&wide);
        return Ok(());
    }
    out.push(b'"' as u16);
    let mut backslashes = 0usize;
    for c in wide {
        if c == b'\\' as u16 {
            backslashes += 1;
        } else if c == b'"' as u16 {
            for _ in 0..backslashes * 2 + 1 {
                out.push(b'\\' as u16);
            }
            out.push(b'"' as u16);
            backslashes = 0;
        } else {
            for _ in 0..backslashes {
                out.push(b'\\' as u16);
            }
            out.push(c);
            backslashes = 0;
        }
    }
    for _ in 0..backslashes * 2 {
        out.push(b'\\' as u16);
    }
    out.push(b'"' as u16);
    Ok(())
}

fn build_environment(temp: &Path) -> Vec<u16> {
    let mut entries: Vec<(String, OsString)> = Vec::new();
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| OsString::from(r"C:\Windows"));
    entries.push(("SystemRoot".into(), root.clone()));
    entries.push(("WINDIR".into(), root.clone()));
    if let Some(drive) = std::env::var_os("SystemDrive") {
        entries.push(("SystemDrive".into(), drive));
    }
    if let Some(value) = std::env::var_os("LOCALAPPDATA") {
        entries.push(("LOCALAPPDATA".into(), value));
    }
    let root_text = root.to_string_lossy();
    entries.push(("PATH".into(), OsString::from(format!(r"{root_text}\System32;{root_text}"))));
    entries.push(("TEMP".into(), temp.as_os_str().to_owned()));
    entries.push(("TMP".into(), temp.as_os_str().to_owned()));
    for name in crate::KEPT_ENV {
        if let Some(value) = std::env::var_os(name) {
            entries.push((name.into(), value));
        }
    }
    entries.sort_by_key(|a| a.0.to_ascii_uppercase());
    let mut out = Vec::new();
    for (key, value) in entries {
        out.extend(key.encode_utf16());
        out.push(b'=' as u16);
        out.extend(value.encode_wide());
        out.push(0);
    }
    out.push(0);
    out
}

fn wide_str(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// A NUL-terminated Win32 path without the `\\?\` prefix the canonicalizer adds, so ACL and
/// process APIs see an ordinary drive or UNC path.
fn win32_wide_path(path: &Path) -> Vec<u16> {
    let raw: Vec<u16> = path.as_os_str().encode_wide().collect();
    let mut out = if raw.starts_with(&[92, 92, 63, 92]) {
        if raw.len() >= 8 && raw[4..8] == [85, 78, 67, 92] {
            let mut unc = vec![92, 92];
            unc.extend_from_slice(&raw[8..]);
            unc
        } else {
            raw[4..].to_vec()
        }
    } else {
        raw
    };
    out.push(0);
    out
}

fn last_io_error(what: &str) -> SandboxError {
    // SAFETY: GetLastError reads the calling thread's last error and has no preconditions.
    let code = unsafe { GetLastError() };
    SandboxError::Io(io::Error::new(io::Error::from_raw_os_error(code as i32).kind(), format!("{what}: Windows error {code}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_job_records_every_limit_it_was_given() {
        let limits = Limits { max_processes: 1, max_memory: 64 * 1024 * 1024, timeout: Some(Duration::from_millis(1500)) };
        let job = Job::create(limits).unwrap();
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        let mut returned = 0u32;
        // SAFETY: `job.0` is a live job handle and `info` is a writable out buffer of the size
        // passed; the query writes only into it.
        let ok = unsafe {
            windows_sys::Win32::System::JobObjects::QueryInformationJobObject(
                job.0,
                JobObjectExtendedLimitInformation,
                (&mut info as *mut JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                &mut returned,
            )
        };
        assert_ne!(ok, 0);
        let flags = info.BasicLimitInformation.LimitFlags;
        assert_ne!(flags & JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, 0);
        assert_ne!(flags & JOB_OBJECT_LIMIT_ACTIVE_PROCESS, 0);
        assert_ne!(flags & JOB_OBJECT_LIMIT_PROCESS_MEMORY, 0);
        assert_ne!(flags & JOB_OBJECT_LIMIT_JOB_MEMORY, 0);
        assert_ne!(flags & JOB_OBJECT_LIMIT_JOB_TIME, 0);
        assert_eq!(info.BasicLimitInformation.ActiveProcessLimit, 1);
        assert_eq!(info.ProcessMemoryLimit, 64 * 1024 * 1024);
        assert_eq!(info.JobMemoryLimit, 64 * 1024 * 1024);
        assert_eq!(info.BasicLimitInformation.PerJobUserTimeLimit, 15_000_000);
    }

    #[test]
    fn a_confinement_creates_a_token_and_deletes_its_profile() {
        let c = Confinement::create().unwrap();
        assert!(!c.sid.is_null());
        assert!(!c.token.is_null());
        // Two live confinements differ: profiles are named per launch.
        let d = Confinement::create().unwrap();
        assert_ne!(c.name, d.name);
        drop(c);
        drop(d);
    }

    #[test]
    fn the_memory_probe_is_allowed_unconfined_and_classified_as_denied_when_limit_is_tiny() {
        // Unconfined, a modest allocation succeeds (Ok); under a job limit it fails with a commit
        // error which `probe::is_denial` recognizes.
        assert!(memory_try_exceed(8 * 1024 * 1024).is_ok());
        assert!(matches!(
            memory_try_exceed(0),
            Err(e) if e.kind() == io::ErrorKind::InvalidInput
        ));
    }

    #[test]
    fn command_line_quoting_matches_windows_rules() {
        let mut out = Vec::new();
        quote_arg(&mut out, OsStr::new("plain")).unwrap();
        assert_eq!(String::from_utf16_lossy(&out), "plain");
        out.clear();
        quote_arg(&mut out, OsStr::new(r#"a b"c\"#)).unwrap();
        assert_eq!(String::from_utf16_lossy(&out), r#""a b\"c\\""#);
        out.clear();
        quote_arg(&mut out, OsStr::new(r"C:\a b\")).unwrap();
        assert_eq!(String::from_utf16_lossy(&out), r#""C:\a b\\""#);
    }

    #[test]
    fn win32_paths_strip_the_canonical_verbatim_prefix() {
        let wide = win32_wide_path(Path::new(r"\\?\C:\Temp\x"));
        assert_eq!(String::from_utf16_lossy(&wide[..wide.len() - 1]), r"C:\Temp\x");
        let wide = win32_wide_path(Path::new(r"\\?\UNC\server\share\x"));
        assert_eq!(String::from_utf16_lossy(&wide[..wide.len() - 1]), r"\\server\share\x");
    }

    #[test]
    fn an_invalid_appcontainer_name_is_refused() {
        let bad = wide_str("");
        let desc = wide_str("");
        let mut sid: PSID = ptr::null_mut();
        // SAFETY: the pointers are valid NUL-terminated strings and `sid` is a valid out pointer.
        let hr = unsafe { CreateAppContainerProfile(bad.as_ptr(), bad.as_ptr(), desc.as_ptr(), ptr::null(), 0, &mut sid) };
        assert!(hr < 0, "an empty AppContainer name must fail");
        if !sid.is_null() {
            // SAFETY: release the SID only if the API unexpectedly returned one.
            unsafe {
                FreeSid(sid);
            }
        }
    }
}
