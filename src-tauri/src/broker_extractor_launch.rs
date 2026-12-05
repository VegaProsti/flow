//! Native AppContainer launch unit. Linked in Windows tests and opt-in QA pending
//! manifest, scratch provisioning, broker lifecycle and distribution review.
use std::{
    ffi::{OsStr, OsString},
    io,
    mem::{size_of, zeroed},
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::{Path, PathBuf},
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{
        DuplicateHandle, GetHandleInformation, DUPLICATE_SAME_ACCESS, ERROR_INSUFFICIENT_BUFFER,
        HANDLE, HANDLE_FLAG_INHERIT, INVALID_HANDLE_VALUE, WAIT_OBJECT_0, WAIT_TIMEOUT,
    },
    Security::{
        CreateWellKnownSid, EqualSid, GetTokenInformation, TokenAppContainerSid, TokenCapabilities,
        TokenIsAppContainer, PSID, SECURITY_CAPABILITIES, TOKEN_APPCONTAINER_INFORMATION,
        TOKEN_QUERY, TOKEN_GROUPS, SID_AND_ATTRIBUTES, WinCapabilityInternetClientSid,
    },
    Storage::FileSystem::{GetFileType, FILE_TYPE_PIPE},
    System::{
        JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JobObjectBasicAccountingInformation,
            JobObjectExtendedLimitInformation, QueryInformationJobObject, SetInformationJobObject,
            JOBOBJECT_BASIC_ACCOUNTING_INFORMATION, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
            JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        },
        SystemInformation::GetWindowsDirectoryW,
        Threading::{
            CreateProcessW, DeleteProcThreadAttributeList, GetCurrentProcess, GetExitCodeProcess,
            InitializeProcThreadAttributeList, OpenProcessToken, ResumeThread, TerminateProcess,
            UpdateProcThreadAttribute, WaitForSingleObject, CREATE_NO_WINDOW, CREATE_SUSPENDED,
            CREATE_UNICODE_ENVIRONMENT, EXTENDED_STARTUPINFO_PRESENT, LPPROC_THREAD_ATTRIBUTE_LIST,
            PROCESS_INFORMATION, PROC_THREAD_ATTRIBUTE_HANDLE_LIST,
            PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES, STARTF_USESTDHANDLES, STARTUPINFOEXW,
        },
    },
};

#[cfg(test)]
use windows_sys::Win32::System::{
    JobObjects::IsProcessInJob,
    Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION},
};

fn fail(what: &'static str) -> io::Error {
    io::Error::other(what)
}

fn owned(handle: HANDLE) -> io::Result<OwnedHandle> {
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: callers transfer a new, real non-pseudohandle.
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}

fn utf16(value: &OsStr) -> io::Result<Vec<u16>> {
    let v: Vec<_> = value.encode_wide().collect();
    if v.contains(&0) {
        return Err(fail("NUL in trusted extractor configuration"));
    }
    Ok(v)
}

fn terminated(value: &OsStr) -> io::Result<Vec<u16>> {
    let mut v = utf16(value)?;
    v.push(0);
    Ok(v)
}

// Windows C-runtime argv quoting; no shell, concatenated command language, or
// subprocess-controlled values. Windows receives a separate absolute app path.
fn append_arg(line: &mut Vec<u16>, value: &OsStr) -> io::Result<()> {
    const QUOTE: u16 = b'"' as u16;
    const SLASH: u16 = b'\\' as u16;
    let value = utf16(value)?;
    if !line.is_empty() {
        line.push(u16::from(b' '));
    }
    line.push(QUOTE);
    let mut slashes = 0;
    for c in value {
        if c == SLASH {
            slashes += 1;
            continue;
        }
        let count = if c == QUOTE { slashes * 2 + 1 } else { slashes };
        line.extend(std::iter::repeat_n(SLASH, count));
        slashes = 0;
        line.push(c);
    }
    line.extend(std::iter::repeat_n(SLASH, slashes * 2));
    line.push(QUOTE);
    if line.len() >= 32767 {
        return Err(fail("trusted extractor command line too long"));
    }
    Ok(())
}

pub(crate) fn os_windows_dir() -> io::Result<PathBuf> {
    let mut buf = vec![0u16; 32768];
    // SAFETY: correctly sized writable UTF-16 buffer, no ambient env lookup.
    let len = unsafe { GetWindowsDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
    if len == 0 || len >= buf.len() {
        return Err(fail("could not resolve trusted Windows directory"));
    }
    Ok(PathBuf::from(OsString::from_wide(&buf[..len])))
}

fn environment(scratch: &Path) -> io::Result<Vec<u16>> {
    let windows = os_windows_dir()?;
    let system = windows.join("System32");
    let shell = system.join("cmd.exe");
    let mut block = Vec::new();
    // Case-insensitively sorted; HOME, TEMP and TMP point only at owned scratch.
    let pairs = [
        ("ComSpec", shell.as_os_str()),
        ("HOME", scratch.as_os_str()),
        ("LOCALAPPDATA", scratch.as_os_str()),
        ("PATH", system.as_os_str()),
        ("SystemRoot", windows.as_os_str()),
        ("TEMP", scratch.as_os_str()),
        ("TMP", scratch.as_os_str()),
        ("USERPROFILE", scratch.as_os_str()),
        ("WINDIR", windows.as_os_str()),
        ("YTDLP_NO_PLUGINS", OsStr::new("1")),
    ];
    for (name, value) in pairs {
        block.extend(name.encode_utf16());
        block.push(u16::from(b'='));
        block.extend(terminated(value)?);
    }
    block.push(0);
    Ok(block)
}

struct Attributes {
    storage: Vec<usize>,
}
impl Attributes {
    fn new() -> io::Result<Self> {
        let mut size = 0;
        // SAFETY: the documented probe writes the required buffer size.
        unsafe { InitializeProcThreadAttributeList(null_mut(), 2, 0, &mut size) };
        if size == 0 || size > 65536 {
            return Err(fail("invalid process attribute size"));
        }
        let mut storage = vec![0usize; size.div_ceil(size_of::<usize>())];
        // SAFETY: aligned stable storage, at least the probed size.
        if unsafe {
            InitializeProcThreadAttributeList(storage.as_mut_ptr().cast(), 2, 0, &mut size)
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(Self { storage })
    }

    fn pointer(&mut self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
        self.storage.as_mut_ptr().cast()
    }

    // Payloads must remain live and stable until the list is deleted.
    unsafe fn add<T>(&mut self, kind: u32, payload: &T) -> io::Result<()> {
        // SAFETY: caller provides stable storage with corresponding Win32 type.
        if unsafe {
            UpdateProcThreadAttribute(
                self.pointer(),
                0,
                kind as usize,
                (payload as *const T).cast(),
                size_of::<T>(),
                null_mut(),
                null(),
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}
impl Drop for Attributes {
    fn drop(&mut self) {
        // SAFETY: successful Initialize owns this list exactly once.
        unsafe { DeleteProcThreadAttributeList(self.pointer()) };
    }
}

fn inheritable_pipe(handle: &OwnedHandle) -> io::Result<OwnedHandle> {
    let mut flags = 0;
    let mut duplicate = null_mut();
    let raw = handle.as_raw_handle();
    // SAFETY: handles are borrowed; flags and duplicate are valid out-pointers.
    unsafe {
        if GetFileType(raw) != FILE_TYPE_PIPE
            || GetHandleInformation(raw, &mut flags) == 0
            || flags & HANDLE_FLAG_INHERIT != 0
        {
            return Err(fail("extractor requires a private noninheritable pipe"));
        }
        let current = GetCurrentProcess();
        if DuplicateHandle(
            current,
            raw,
            current,
            &mut duplicate,
            0,
            1,
            DUPLICATE_SAME_ACCESS,
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
    }
    owned(duplicate)
}

fn verify_token_with_capability(process: HANDLE, expected_sid: PSID, expected_capability: Option<PSID>) -> io::Result<()> {
    let mut token = null_mut();
    // SAFETY: process is live, requesting read-only token query access.
    if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let token = owned(token)?;
    let raw = token.as_raw_handle();
    let mut app_container = 0u32;
    let mut length = 0u32;
    // SAFETY: scalar type/length for TokenIsAppContainer and live token.
    if unsafe {
        GetTokenInformation(
            raw,
            TokenIsAppContainer,
            (&mut app_container as *mut u32).cast(),
            size_of::<u32>() as u32,
            &mut length,
        )
    } == 0
        || app_container != 1
    {
        return Err(fail("extractor token is not AppContainer"));
    }

    let read = |class| -> io::Result<(Vec<usize>, usize)> {
        let mut len = 0;
        // SAFETY: documented sizing probe; token remains live.
        if unsafe { GetTokenInformation(raw, class, null_mut(), 0, &mut len) } != 0
            || io::Error::last_os_error().raw_os_error() != Some(ERROR_INSUFFICIENT_BUFFER as i32)
            || len == 0
            || len > 65536
        {
            return Err(fail("invalid extractor token information size"));
        }
        let mut data = vec![0usize; (len as usize).div_ceil(size_of::<usize>())];
        // SAFETY: aligned buffer with capacity at least len.
        if unsafe { GetTokenInformation(raw, class, data.as_mut_ptr().cast(), len, &mut len) } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok((data, len as usize))
    };
    let (data, len) = read(TokenAppContainerSid)?;
    if len < size_of::<TOKEN_APPCONTAINER_INFORMATION>() {
        return Err(fail("missing extractor package SID"));
    }
    // SAFETY: TokenAppContainerSid returned the documented aligned structure;
    // the kernel's returned SID pointer is valid while the vector is held.
    let sid =
        unsafe { (*data.as_ptr().cast::<TOKEN_APPCONTAINER_INFORMATION>()).TokenAppContainer };
    if sid.is_null() || unsafe { EqualSid(sid, expected_sid) } == 0 {
        return Err(fail("extractor package SID mismatch"));
    }
    let (data, len) = read(TokenCapabilities)?;
    if len < size_of::<u32>() {
        return Err(fail("missing extractor token capabilities"));
    }
    let count = unsafe { *data.as_ptr().cast::<u32>() };
    match expected_capability {
        None if count == 0 => Ok(()),
        Some(wanted) if count == 1 && len >= size_of::<TOKEN_GROUPS>() => {
            // SAFETY: token returned a complete aligned TOKEN_GROUPS with one SID.
            let capability = unsafe { (*data.as_ptr().cast::<TOKEN_GROUPS>()).Groups[0] };
            if capability.Sid.is_null() || unsafe { EqualSid(capability.Sid, wanted) } == 0
                || capability.Attributes & 4 == 0
            {
                return Err(fail("extractor Internet capability did not match"));
            }
            Ok(())
        }
        _ => Err(fail("unexpected extractor token capabilities")),
    }
}

#[cfg(test)]
fn verify_token(process: HANDLE, expected_sid: PSID) -> io::Result<()> {
    verify_token_with_capability(process, expected_sid, None)
}

fn containment_job() -> io::Result<OwnedHandle> {
    // SAFETY: unnamed private job, noninheritable default attributes.
    let job = owned(unsafe { CreateJobObjectW(null(), null()) })?;
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    // SAFETY: correct information class and structure, live job.
    if unsafe {
        SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(job)
}

#[cfg(test)]
fn own_for_fixture_process(pid: u32) -> io::Result<OwnedHandle> {
    if pid == 0 {
        return Err(fail("invalid fixture process ID"));
    }
    // SAFETY: a query-only handle scoped to the trusted suspended QA PID.
    owned(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) })
}

pub(crate) struct ContainedChild {
    // Never duplicate or expose this Job handle to the child.
    job: Option<OwnedHandle>,
    process: OwnedHandle,
}
impl ContainedChild {
    /// QA observation only: verifies a suspended trusted fixture descendant
    /// reported by our supervisor against its exact image, job and package.
    ///
    /// SAFETY: expected_sid belongs to a live, owned package approved for this
    /// specific local test. pid comes exclusively from the trusted supervisor.
    #[cfg(test)]
    pub(crate) unsafe fn verify_fenced_fixture(
        &self,
        pid: u32,
        expected_sid: PSID,
        expected_image: &Path,
    ) -> io::Result<()> {
        let handle = own_for_fixture_process(pid)?;
        let job = self
            .job
            .as_ref()
            .ok_or_else(|| fail("fixture Job unavailable"))?;
        let mut member = 0;
        // SAFETY: query only; live process and own exact Job handles.
        if unsafe { IsProcessInJob(handle.as_raw_handle(), job.as_raw_handle(), &mut member) } == 0
            || member != 1
        {
            return Err(fail("fixture descendant is outside the expected Job"));
        }
        verify_token(handle.as_raw_handle(), expected_sid)?;
        let mut image = vec![0u16; 32768];
        let mut length = image.len() as u32;
        // SAFETY: this is a query-only process handle and a correct UTF-16 buffer.
        if unsafe {
            QueryFullProcessImageNameW(handle.as_raw_handle(), 0, image.as_mut_ptr(), &mut length)
        } == 0
            || length as usize >= image.len()
        {
            return Err(fail("could not identify fixture descendant image"));
        }
        let observed = PathBuf::from(OsString::from_wide(&image[..length as usize]));
        if observed.canonicalize()? != expected_image.canonicalize()? {
            return Err(fail(
                "fixture descendant image path did not match sealed artifact",
            ));
        }
        Ok(())
    }

    pub(crate) fn await_job_empty(&self, millis: u32) -> io::Result<bool> {
        use std::{
            thread,
            time::{Duration, Instant},
        };
        let job = self
            .job
            .as_ref()
            .ok_or_else(|| fail("fixture Job unavailable"))?;
        let deadline = Instant::now() + Duration::from_millis(u64::from(millis));
        loop {
            let mut info = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
            // SAFETY: job is held exclusively by this object; query only.
            if unsafe {
                QueryInformationJobObject(
                    job.as_raw_handle(),
                    JobObjectBasicAccountingInformation,
                    (&mut info as *mut JOBOBJECT_BASIC_ACCOUNTING_INFORMATION).cast(),
                    size_of::<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION>() as u32,
                    null_mut(),
                )
            } == 0
            {
                return Err(io::Error::last_os_error());
            }
            if info.ActiveProcesses == 0 {
                return Ok(true);
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Ok(false);
            }
            thread::sleep(remaining.min(Duration::from_millis(10)));
        }
    }

    pub(crate) fn wait(&self, millis: u32) -> io::Result<Option<u32>> {
        // SAFETY: live process handle, caller supplies bounded wait duration.
        match unsafe { WaitForSingleObject(self.process.as_raw_handle(), millis) } {
            WAIT_TIMEOUT => Ok(None),
            WAIT_OBJECT_0 => {
                let mut code = 0;
                // SAFETY: live signaled process and valid out-pointer.
                if unsafe { GetExitCodeProcess(self.process.as_raw_handle(), &mut code) } == 0 {
                    return Err(io::Error::last_os_error());
                }
                Ok(Some(code))
            }
            _ => Err(io::Error::last_os_error()),
        }
    }
}
impl Drop for ContainedChild {
    fn drop(&mut self) {
        // Kill before dropping process handle, even if caller abandons us.
        drop(self.job.take());
        let _ = self.wait(1000);
    }
}

struct PreResume(Option<OwnedHandle>);
impl Drop for PreResume {
    fn drop(&mut self) {
        if let Some(process) = &self.0 {
            // SAFETY: this pending child never escaped before verification.
            unsafe {
                TerminateProcess(process.as_raw_handle(), 1);
                WaitForSingleObject(process.as_raw_handle(), 1000);
            };
        }
    }
}

/// Native launch primitive. The future provisioner must hold the identity and
/// manifest-selected runtime immutable during launch. Nothing here resolves a
/// user input into an executable, operates on a user's profile, or opens sockets.
///
/// SAFETY: `sid` must be a live Windows SID for the caller's isolated package
/// and remain valid for the duration of this call. `runtime`, `scratch`,
/// `executable`, and `args` must come from the trusted local provisioner;
/// none come from network, webview, URL, filename or search PATH.
/// The process must serialize this short inheritance window with any unrelated
/// host process creation that uses unbounded handle inheritance.
pub(crate) unsafe fn launch(
    sid: PSID,
    executable: &Path,
    runtime: &Path,
    scratch: &Path,
    args: &[&OsStr],
    child_read: OwnedHandle,
    child_write: OwnedHandle,
) -> io::Result<ContainedChild> {
    unsafe { launch_impl(sid, executable, runtime, scratch, args, child_read, child_write, false) }
}

/// Same verified read/write boundary as the offline launcher, but with only
/// the operating system's outbound Internet client capability. Never grant
/// server, private-network, or loopback exemptions here.
pub(crate) unsafe fn launch_internet_client(
    sid: PSID,
    executable: &Path,
    runtime: &Path,
    scratch: &Path,
    args: &[&OsStr],
    child_read: OwnedHandle,
    child_write: OwnedHandle,
) -> io::Result<ContainedChild> {
    unsafe { launch_impl(sid, executable, runtime, scratch, args, child_read, child_write, true) }
}

unsafe fn launch_impl(
    sid: PSID,
    executable: &Path,
    runtime: &Path,
    scratch: &Path,
    args: &[&OsStr],
    child_read: OwnedHandle,
    child_write: OwnedHandle,
    internet_client: bool,
) -> io::Result<ContainedChild> {
    if sid.is_null()
        || !executable.is_absolute()
        || !runtime.is_absolute()
        || !scratch.is_absolute()
        || executable.parent() != Some(runtime)
        || child_read.as_raw_handle() == child_write.as_raw_handle()
    {
        return Err(fail("invalid trusted extractor launch configuration"));
    }
    let exe = terminated(executable.as_os_str())?;
    let cwd = terminated(runtime.as_os_str())?;
    let env = environment(scratch)?;
    let mut command = Vec::new();
    append_arg(&mut command, executable.as_os_str())?;
    for arg in args {
        append_arg(&mut command, arg)?;
    }
    command.push(0);

    let job = containment_job()?;
    let mut capability_buffer = [0usize; 16];
    let mut capability_length = size_of::<[usize; 16]>() as u32;
    let mut capability = SID_AND_ATTRIBUTES::default();
    let expected_capability = if internet_client {
        let capability_sid: PSID = capability_buffer.as_mut_ptr().cast();
        // SAFETY: aligned, sufficiently sized owned buffer, no domain SID.
        if unsafe { CreateWellKnownSid(WinCapabilityInternetClientSid, null_mut(),
            capability_sid, &mut capability_length) } == 0
        {
            return Err(io::Error::last_os_error());
        }
        capability.Sid = capability_sid;
        capability.Attributes = 4;
        Some(capability_sid)
    } else {
        None
    };
    let security = SECURITY_CAPABILITIES {
        AppContainerSid: sid,
        Capabilities: if internet_client { &mut capability } else { null_mut() },
        CapabilityCount: u32::from(internet_client),
        Reserved: 0,
    };
    let read = inheritable_pipe(&child_read)?;
    let write = inheritable_pipe(&child_write)?;
    let whitelist = [read.as_raw_handle(), write.as_raw_handle()];
    let mut list = Attributes::new()?;
    // SAFETY: exact Win32 payloads stay alive until after list drops.
    unsafe {
        list.add(PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES, &security)?;
        list.add(PROC_THREAD_ATTRIBUTE_HANDLE_LIST, &whitelist)?;
    }
    // SAFETY: all-zero is a valid starting state for these parameter structs.
    let mut start: STARTUPINFOEXW = unsafe { zeroed() };
    let mut info: PROCESS_INFORMATION = unsafe { zeroed() };
    start.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
    start.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    start.StartupInfo.hStdInput = whitelist[0];
    start.StartupInfo.hStdOutput = whitelist[1];
    // The test child emits no diagnostics; any unexpected bytes fail framing.
    // Shipping must decide a separate bounded stderr policy.
    start.StartupInfo.hStdError = whitelist[1];
    start.lpAttributeList = list.pointer();
    // SAFETY: validated terminated buffers, Unicode env block and stable
    // startup attributes. Suspended child cannot run before verification.
    let created = unsafe {
        CreateProcessW(
            exe.as_ptr(),
            command.as_mut_ptr(),
            null(),
            null(),
            1,
            CREATE_NO_WINDOW
                | CREATE_SUSPENDED
                | CREATE_UNICODE_ENVIRONMENT
                | EXTENDED_STARTUPINFO_PRESENT,
            env.as_ptr().cast(),
            cwd.as_ptr(),
            &start.StartupInfo,
            &mut info,
        )
    };
    if created == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut held = PreResume(Some(owned(info.hProcess)?));
    let thread = owned(info.hThread)?;
    // Close host copies of child endpoints before the child can run.
    drop(list);
    drop((read, write, child_read, child_write));
    let process = held.0.as_ref().unwrap().as_raw_handle();
    verify_token_with_capability(process, sid, expected_capability)?;
    // SAFETY: private job and suspended verified child.
    if unsafe { AssignProcessToJobObject(job.as_raw_handle(), process) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: live primary thread; only this launcher added suspension.
    if unsafe { ResumeThread(thread.as_raw_handle()) } != 1 {
        return Err(fail("extractor primary thread did not resume exactly once"));
    }
    Ok(ContainedChild {
        job: Some(job),
        process: held.0.take().unwrap(),
    })
}

#[cfg(test)]
use windows_sys::Win32::{
    Foundation::LocalFree,
    Security::{
        Authorization::ConvertSidToStringSidW,
        FreeSid,
        Isolation::{CreateAppContainerProfile, DeleteAppContainerProfile},
    },
};

#[cfg(test)]
pub(crate) struct FixtureIdentity {
    name: Vec<u16>,
    sid: PSID,
}
#[cfg(test)]
impl FixtureIdentity {
    pub(crate) fn create() -> Self {
        let name = terminated(OsStr::new(&format!(
            "Flow.NativeLauncher.{}",
            uuid::Uuid::new_v4().simple()
        )))
        .unwrap();
        let mut sid = null_mut();
        // SAFETY: fresh UUID profile name; no capability SIDs or policies.
        let hr = unsafe {
            CreateAppContainerProfile(
                name.as_ptr(),
                name.as_ptr(),
                name.as_ptr(),
                null(),
                0,
                &mut sid,
            )
        };
        assert!(hr >= 0 && !sid.is_null(), "create fixture profile: {hr:#x}");
        Self { name, sid }
    }

    pub(crate) fn sid(&self) -> PSID {
        self.sid
    }

    pub(crate) fn grant_read_execute(&self, scratch: &Path) -> io::Result<()> {
        let mut grant = OsString::from("*");
        grant.push(self.sid_string());
        grant.push(":(OI)(CI)(RX)");
        if std::process::Command::new(os_windows_dir()?.join("System32/icacls.exe"))
            .arg(scratch)
            .arg("/grant:r")
            .arg(grant)
            .output()?
            .status
            .success()
        {
            Ok(())
        } else {
            Err(fail("could not grant disposable fixture read/execute"))
        }
    }

    fn sid_string(&self) -> OsString {
        let mut output = null_mut();
        // SAFETY: owned Windows SID; ConvertSidToStringSid allocates string.
        assert_ne!(unsafe { ConvertSidToStringSidW(self.sid, &mut output) }, 0);
        let mut len = 0;
        while unsafe { *output.add(len) } != 0 {
            len += 1;
        }
        // SAFETY: established exact NUL-terminated buffer length.
        let display = OsString::from_wide(unsafe { std::slice::from_raw_parts(output, len) });
        unsafe { LocalFree(output.cast()) };
        display
    }
}
#[cfg(test)]
impl Drop for FixtureIdentity {
    fn drop(&mut self) {
        // SAFETY: delete only uniquely named profile allocated by the test.
        let hr = unsafe { DeleteAppContainerProfile(self.name.as_ptr()) };
        unsafe { FreeSid(self.sid) };
        if !std::thread::panicking() {
            assert!(hr >= 0, "could not delete unique fixture profile");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, io::Read, process::Command, thread, time::Duration};
    use windows_sys::Win32::{
        Security::SECURITY_ATTRIBUTES,
        System::{Pipes::CreatePipe, Threading::CreateEventW},
    };

    fn pipe() -> (OwnedHandle, OwnedHandle) {
        let (mut read, mut write) = (null_mut(), null_mut());
        // SAFETY: default attributes produce noninheritable anonymous pipe.
        assert_ne!(
            unsafe { CreatePipe(&mut read, &mut write, null(), 1024) },
            0
        );
        (owned(read).unwrap(), owned(write).unwrap())
    }

    const FIXTURE: &str = r#"
use std::{io::{self, Write}, os::windows::ffi::OsStrExt, path::PathBuf};
#[link(name = "kernel32")]
unsafe extern "system" {
    fn SetEvent(handle: *mut core::ffi::c_void) -> i32;
}
fn main() {
    let args: Vec<_> = std::env::args_os().collect();
    let scratch = PathBuf::from(&args[1]);
    let unrelated = args[2].to_str().unwrap().parse::<usize>().unwrap();
    // This numeric fixture handle is intentionally inheritable in parent,
    // but does not belong to the child. Never operate on a real user event.
    if args[3] == "probe-event" {
        unsafe { SetEvent(unrelated as *mut core::ffi::c_void); }
        return;
    }
    assert!(std::env::var_os("FLOW_QA_UNRELATED_CANARY").is_none());
    assert!(std::env::var_os("HTTPS_PROXY").is_none());
    assert_eq!(std::env::var_os("YTDLP_NO_PLUGINS").unwrap(), "1");
    for key in ["TEMP", "TMP", "USERPROFILE", "LOCALAPPDATA"] {
        // Windows may append Packages/<identity>/AC/Temp to the supplied
        // LOCALAPPDATA/TEMP for an AppContainer. It must remain in scratch.
        assert!(PathBuf::from(std::env::var_os(key).unwrap()).starts_with(&scratch), "{key} escaped scratch");
    }
    assert_eq!(PathBuf::from(std::env::var_os("PATH").unwrap()),
               PathBuf::from(std::env::var_os("WINDIR").unwrap()).join("System32"));
    assert_eq!(args[4].encode_wide().collect::<Vec<_>>(), "a b\"c\\".encode_utf16().collect::<Vec<_>>());
    io::stdout().write_all(b"native-ready").unwrap();
    io::stdout().flush().unwrap();
    if args[3]=="hold" {
        std::thread::sleep(std::time::Duration::from_secs(30));
    }
}
"#;

    #[test]
    #[ignore = "requires desktop Windows, trusted rustc, and an isolated QA parent process"]
    fn native_extractor_launcher_hides_ambient_handles_and_environment() {
        let marker = std::env::var_os("FLOW_QA_UNRELATED_CANARY").expect("set QA parent canary");
        assert_eq!(marker, "expected-parent-only");
        // Checked parent env propagation canary; no network (incl. proxy) used.
        let scratch = tempfile::Builder::new()
            .prefix("flow-native-launch-")
            .tempdir()
            .unwrap();
        let anchor = std::env::temp_dir().canonicalize().unwrap();
        let scoped = scratch.path().canonicalize().unwrap();
        if scoped.parent() != Some(anchor.as_path()) {
            let _retained = scratch.keep();
            panic!("unexpected native fixture scratch scope");
        }
        let runtime = scratch.path().join("runtime");
        fs::create_dir(&runtime).unwrap();
        let source = scratch.path().join("child_fixture.rs");
        fs::write(&source, FIXTURE).unwrap();
        let exe = runtime.join("child_fixture.exe");
        assert!(Command::new("rustc.exe")
            .args(["--edition", "2024"])
            .arg(&source)
            .arg("-o")
            .arg(&exe)
            .status()
            .unwrap()
            .success());
        let profile = FixtureIdentity::create();
        // Only this disposable, newly created directory gains AppContainer RX.
        profile.grant_read_execute(scratch.path()).unwrap();

        let attrs = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: null_mut(),
            bInheritHandle: 1,
        };
        // This unrelated event is deliberately inheritable to test exclusion.
        let sentinel = owned(unsafe { CreateEventW(&attrs, 1, 0, null()) }).unwrap();
        let sentinel_value = (sentinel.as_raw_handle() as usize).to_string();
        let launch_once = |mode: &OsStr| {
            let (child_read, input) = pipe();
            let (output, child_write) = pipe();
            // SAFETY: fixture owns new immutable files, canonical fresh
            // runtime/scratch, unique verified profile and known trusted args.
            let child = unsafe {
                launch(
                    profile.sid(),
                    &exe,
                    &runtime,
                    scratch.path(),
                    &[
                        scratch.path().as_os_str(),
                        OsStr::new(&sentinel_value),
                        mode,
                        OsStr::new("a b\"c\\"),
                    ],
                    child_read,
                    child_write,
                )
            }
            .expect("native isolated launch");
            (child, input, std::fs::File::from(output))
        };

        let (child, _stdin, mut stdout) = launch_once(OsStr::new("exit"));
        let status = child.wait(12000).unwrap();
        drop(child);
        let mut text = Vec::new();
        stdout.read_to_end(&mut text).unwrap();
        assert_eq!(
            status,
            Some(0),
            "fixture diagnostic: {}",
            String::from_utf8_lossy(&text)
        );
        assert_eq!(text, b"native-ready");

        let (child, _stdin, _event_output) = launch_once(OsStr::new("probe-event"));
        // Desktop Windows can fail the invalid handle syscall by return value or
        // by STATUS_INVALID_HANDLE under strict handle checks. In either case
        // the actual parent event must remain unsignaled.
        assert!(matches!(child.wait(12000).unwrap(), Some(0 | 0xc0000008)));
        // If a naive inherited-all launch leaked the handle, it would be signaled.
        assert_eq!(
            unsafe { WaitForSingleObject(sentinel.as_raw_handle(), 0) },
            WAIT_TIMEOUT
        );
        drop(child);

        let (child, _stdin, _stdout) = launch_once(OsStr::new("hold"));
        thread::sleep(Duration::from_millis(300));
        assert_eq!(child.wait(0).unwrap(), None);
        let mut observer = null_mut();
        let current = unsafe { GetCurrentProcess() };
        // Testing only: duplicate the process observer, never the Job.
        assert_ne!(
            unsafe {
                DuplicateHandle(
                    current,
                    child.process.as_raw_handle(),
                    current,
                    &mut observer,
                    0,
                    0,
                    DUPLICATE_SAME_ACCESS,
                )
            },
            0
        );
        let observer = owned(observer).unwrap();
        drop(child);
        assert_eq!(
            unsafe { WaitForSingleObject(observer.as_raw_handle(), 3000) },
            WAIT_OBJECT_0
        );
        assert_eq!(
            unsafe { WaitForSingleObject(sentinel.as_raw_handle(), 0) },
            WAIT_TIMEOUT
        );
        drop(profile);
        drop(observer);
        // Temporary runtime cleanup itself is part of the proof.
        drop(_stdin);
        drop(_stdout);
        drop(stdout);
        if scratch.path().canonicalize().ok().as_ref() != Some(&scoped) {
            let _retained = scratch.keep();
            panic!("native fixture scratch changed");
        }
        scratch
            .close()
            .expect("remove disposable native launcher runtime");
    }
}
