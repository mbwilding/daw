//! Windows compatibility launcher for older Line 6 VST2s. Only the isolated
//! worker opts out of high-entropy address allocation. Image ASLR stays enabled.
use super::*;
use std::ffi::c_void;
use std::fs::OpenOptions;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::os::windows::process::ExitStatusExt;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{HANDLE_FLAG_INHERIT, SetHandleInformation, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows_sys::Win32::System::Pipes::CreatePipe;
use windows_sys::Win32::System::Threading::*;

pub struct Process {
    handle: OwnedHandle,
    pub(super) id: u32,
    pub(super) stdin: Option<std::fs::File>,
    pub(super) stdout: Option<std::fs::File>,
}

fn check(ok: i32) -> io::Result<()> {
    if ok == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

impl Process {
    pub(super) fn status(&self, timeout: u32) -> io::Result<Option<ExitStatus>> {
        let handle = self.handle.as_raw_handle();
        // SAFETY: the owned handle stays alive until both calls return.
        unsafe {
            match WaitForSingleObject(handle, timeout) {
                WAIT_TIMEOUT => Ok(None),
                WAIT_OBJECT_0 => {
                    let mut code = 0;
                    check(GetExitCodeProcess(handle, &mut code))?;
                    Ok(Some(ExitStatus::from_raw(code)))
                }
                _ => Err(io::Error::last_os_error()),
            }
        }
    }

    pub(super) fn kill(&self) -> io::Result<()> {
        unsafe { check(TerminateProcess(self.handle.as_raw_handle(), 1)) }
    }
}

fn pipe() -> io::Result<(OwnedHandle, OwnedHandle)> {
    let (mut read, mut write) = (null_mut(), null_mut());
    // SAFETY: successful CreatePipe transfers ownership of both ends.
    unsafe {
        check(CreatePipe(&mut read, &mut write, null(), 0))?;
        Ok((OwnedHandle::from_raw_handle(read), OwnedHandle::from_raw_handle(write)))
    }
}

struct Attributes(Vec<usize>);

impl Drop for Attributes {
    fn drop(&mut self) {
        unsafe { DeleteProcThreadAttributeList(self.0.as_mut_ptr().cast()) }
    }
}

pub(super) fn spawn(cmd: &Command) -> io::Result<Process> {
    let exe = std::env::current_exe()?;
    if cmd.get_program() != exe || cmd.get_current_dir().is_some() || cmd.get_envs().next().is_some() {
        return Err(io::Error::other("Expected a local plugin worker command"));
    }
    let application: Vec<_> = exe.as_os_str().encode_wide().chain([0]).collect();
    let mut line = Vec::new();
    // Worker arguments are known switches, VST2 IDs and file names. Reject
    // embedded quotes, NUL and trailing slashes rather than reinterpret them.
    for arg in std::iter::once(cmd.get_program()).chain(cmd.get_args()) {
        if arg.encode_wide().any(|x| x == 0 || x == 34) || arg.as_encoded_bytes().ends_with(b"\\") {
            return Err(io::Error::other("Invalid plugin worker argument"));
        }
        if !line.is_empty() { line.push(32); }
        line.push(34);
        line.extend(arg.encode_wide());
        line.push(34);
    }
    line.push(0);
    let (input, to) = pipe()?;
    let (from, output) = pipe()?;
    let errors = OpenOptions::new().write(true).open("NUL")?;
    let handles = [input.as_raw_handle(), output.as_raw_handle(), errors.as_raw_handle()];
    // PROCESS_CREATION_MITIGATION_POLICY_HIGH_ENTROPY_ASLR_ALWAYS_OFF
    const LEGACY_LAYOUT: u64 = 2 << 20;
    // SAFETY: all pointer arguments and inherited handles stay live through
    // CreateProcessW. The explicit handle list limits inheritance to stdio.
    unsafe {
        for handle in handles {
            check(SetHandleInformation(handle, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT))?;
        }
        let mut bytes = 0;
        InitializeProcThreadAttributeList(null_mut(), 2, 0, &mut bytes);
        if bytes == 0 { return Err(io::Error::last_os_error()); }
        let mut storage = vec![0usize; bytes.div_ceil(size_of::<usize>())];
        let list = storage.as_mut_ptr().cast();
        check(InitializeProcThreadAttributeList(list, 2, 0, &mut bytes))?;
        let _attributes = Attributes(storage);
        let set = |key: u32, data: *const c_void, size| {
            check(UpdateProcThreadAttribute(list, 0, key as usize, data, size, null_mut(), null()))
        };
        set(PROC_THREAD_ATTRIBUTE_HANDLE_LIST, handles.as_ptr().cast(), size_of_val(&handles))?;
        set(PROC_THREAD_ATTRIBUTE_MITIGATION_POLICY, (&LEGACY_LAYOUT as *const u64).cast(), size_of::<u64>())?;
        let mut startup = STARTUPINFOEXW::default();
        startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
        startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        startup.StartupInfo.hStdInput = handles[0];
        startup.StartupInfo.hStdOutput = handles[1];
        startup.StartupInfo.hStdError = handles[2];
        startup.lpAttributeList = list;
        let mut info = PROCESS_INFORMATION::default();
        check(CreateProcessW(application.as_ptr(), line.as_mut_ptr(), null(), null(), 1,
            EXTENDED_STARTUPINFO_PRESENT | CREATE_NO_WINDOW, null(), null(), &startup.StartupInfo, &mut info))?;
        drop(OwnedHandle::from_raw_handle(info.hThread));
        Ok(Process {
            handle: OwnedHandle::from_raw_handle(info.hProcess),
            id: info.dwProcessId,
            stdin: Some(to.into()),
            stdout: Some(from.into()),
        })
    }
}
