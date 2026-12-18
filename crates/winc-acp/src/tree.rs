//! Own the process tree even if the agent exits before the window.
use std::{
    io,
    process::{Child, Command},
};

pub(super) struct Tree {
    #[cfg(windows)]
    job: std::os::windows::io::OwnedHandle,
}

#[cfg(unix)]
pub(super) fn spawn(command: &mut Command) -> io::Result<(Child, Tree)> {
    use std::os::unix::process::CommandExt;
    Ok((command.process_group(0).spawn()?, Tree {}))
}

#[cfg(windows)]
#[allow(
    unsafe_code,
    reason = "Resume the suspended child only after job assignment"
)]
pub(super) fn spawn(command: &mut Command) -> io::Result<(Child, Tree)> {
    use std::os::windows::{io::AsRawHandle, process::CommandExt};
    use windows_sys::Win32::System::Threading::{CREATE_NO_WINDOW, CREATE_SUSPENDED};
    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn NtResumeProcess(process: windows_sys::Win32::Foundation::HANDLE) -> i32;
    }
    let mut child = command
        .creation_flags(CREATE_NO_WINDOW | CREATE_SUSPENDED)
        .spawn()?;
    if let Some(job) = job_for(&child) {
        // SAFETY: Child owns the live handle returned by CreateProcess.
        if unsafe { NtResumeProcess(child.as_raw_handle()) } >= 0 {
            return Ok((child, Tree { job }));
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    Err(io::Error::other(
        "could not start ACP agent in a Windows job",
    ))
}

impl Tree {
    #[allow(
        unsafe_code,
        reason = "Terminate only the group or job created for this child"
    )]
    pub(super) fn stop(&self, _child: &Child) {
        #[cfg(unix)]
        // SAFETY: The unreaped child is the group leader, so the ID cannot be reused.
        unsafe {
            libc::kill(-(_child.id() as libc::pid_t), libc::SIGKILL);
        }
        #[cfg(windows)]
        {
            use std::os::windows::io::AsRawHandle;
            // SAFETY: The job handle remains owned until after termination.
            unsafe {
                windows_sys::Win32::System::JobObjects::TerminateJobObject(
                    self.job.as_raw_handle(),
                    1,
                );
            }
        }
    }
}
#[cfg(windows)]
#[allow(unsafe_code, reason = "调用 Windows API 建立作业对象并放入服务器进程")]
fn job_for(child: &Child) -> Option<std::os::windows::io::OwnedHandle> {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
        SetInformationJobObject,
    };

    // SAFETY: 两个参数均可为空，表示默认的安全属性且不命名；失败时返回空句柄。
    let raw = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
    if raw.is_null() {
        return None;
    }
    // SAFETY: `raw` 是刚建立、未交给他处的有效句柄，此后由 `OwnedHandle` 负责关闭。
    let job = unsafe { OwnedHandle::from_raw_handle(raw) };
    // SAFETY: 全零是该结构的合法值，表示没有任何限制。
    let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    let size = u32::try_from(std::mem::size_of_val(&limits)).ok()?;
    // SAFETY: 指针指向大小为 `size` 的有效结构，调用期间不被修改。
    let set = unsafe {
        SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            std::ptr::from_ref(&limits).cast(),
            size,
        )
    };
    // SAFETY: 作业句柄由 `job` 持有，进程句柄由 `child` 持有，调用期间都有效。
    let assigned = set != 0
        && unsafe { AssignProcessToJobObject(job.as_raw_handle(), child.as_raw_handle()) } != 0;
    assigned.then_some(job)
}
