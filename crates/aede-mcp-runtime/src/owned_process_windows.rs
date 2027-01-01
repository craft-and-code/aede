use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::os::windows::process::CommandExt;
use std::process::{Child, Command};
use windows::Win32::Foundation::{ERROR_NO_MORE_FILES, HANDLE};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
    SetInformationJobObject, TerminateJobObject,
};
use windows::Win32::System::Threading::{
    CREATE_SUSPENDED, GetProcessIdOfThread, OpenThread, ResumeThread,
    THREAD_QUERY_LIMITED_INFORMATION, THREAD_SUSPEND_RESUME,
};
use windows::core::PCWSTR;

pub(super) struct Job(OwnedHandle);

impl Job {
    pub(super) fn spawn(command: &mut Command) -> io::Result<(Child, Self)> {
        // SAFETY: Null arguments create an unnamed, non-inheritable job. Success transfers its handle.
        let job = Self(unsafe {
            OwnedHandle::from_raw_handle(CreateJobObjectW(None, PCWSTR::null())?.0)
        });
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: The job is live and limits has the layout and size specified by the information class.
        unsafe {
            SetInformationJobObject(
                HANDLE(job.0.as_raw_handle()),
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )?;
        }

        // Establish ownership before command code can start descendants.
        let mut child = command.creation_flags(CREATE_SUSPENDED.0).spawn()?;
        // SAFETY: These handles are owned by job and child and remain live during assignment.
        let assigned = unsafe {
            AssignProcessToJobObject(HANDLE(job.0.as_raw_handle()), HANDLE(child.as_raw_handle()))
        };
        if let Err(error) = assigned
            .map_err(io::Error::from)
            .and_then(|()| resume(&child))
        {
            child
                .kill()
                .and_then(|()| child.wait())
                .map_err(|cleanup| {
                    io::Error::other(format!("{error}; command cleanup failed: {cleanup}"))
                })?;
            return Err(error);
        }
        Ok((child, job))
    }

    pub(super) fn terminate(&self) -> io::Result<()> {
        // SAFETY: The handle targets only the job owned by this lease.
        unsafe { TerminateJobObject(HANDLE(self.0.as_raw_handle()), 1)? };
        Ok(())
    }
}

fn resume(child: &Child) -> io::Result<()> {
    // Rust's Child retains the process handle. Find the initial thread of the suspended child.
    // SAFETY: Success transfers a snapshot handle that OwnedHandle closes once.
    let snapshot =
        unsafe { OwnedHandle::from_raw_handle(CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0)?.0) };
    let snapshot_handle = HANDLE(snapshot.as_raw_handle());
    let mut entry = THREADENTRY32 {
        dwSize: size_of::<THREADENTRY32>() as u32,
        ..Default::default()
    };
    // SAFETY: The snapshot is live and entry is writable with the advertised layout.
    unsafe { Thread32First(snapshot_handle, &mut entry)? };
    while entry.th32OwnerProcessID != child.id() {
        entry.dwSize = size_of::<THREADENTRY32>() as u32;
        // SAFETY: The snapshot is live and entry is writable with the advertised layout.
        if let Err(error) = unsafe { Thread32Next(snapshot_handle, &mut entry) } {
            if error.code() == ERROR_NO_MORE_FILES.to_hresult() {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    "suspended command has no thread",
                ));
            }
            return Err(error.into());
        }
    }
    // SAFETY: Success transfers a thread handle that OwnedHandle closes once.
    let thread = unsafe {
        OwnedHandle::from_raw_handle(
            OpenThread(
                THREAD_SUSPEND_RESUME | THREAD_QUERY_LIMITED_INFORMATION,
                false,
                entry.th32ThreadID,
            )?
            .0,
        )
    };
    let handle = HANDLE(thread.as_raw_handle());
    // SAFETY: Verify ownership on the live handle in case the thread ID was reused.
    if unsafe { GetProcessIdOfThread(handle) } != child.id() {
        return Err(io::Error::other(
            "suspended thread no longer belongs to the command",
        ));
    }
    // SAFETY: This live handle belongs to the child created above and has suspend/resume access.
    match unsafe { ResumeThread(handle) } {
        1 => Ok(()),
        u32::MAX => Err(io::Error::last_os_error()),
        _ => Err(io::Error::other("unexpected command thread suspend count")),
    }
}
