//! Engines must not outlive the host: an orphan keeps gigabytes of video memory and its port.
//! Programs opened for the user (a document, a browser) are not tied and stay open.

#[cfg(windows)]
pub fn tie(child: &tokio::process::Child) {
    use std::sync::OnceLock;
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };
    // The handle is never closed by us: Windows closes it when the host ends, however it ends, and then ends the engines.
    static JOB: OnceLock<usize> = OnceLock::new();
    let job = *JOB.get_or_init(|| unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if job.is_null() {
            return 0;
        }
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let size = std::mem::size_of_val(&info) as u32;
        if SetInformationJobObject(job, JobObjectExtendedLimitInformation, std::ptr::addr_of!(info).cast(), size) == 0 {
            return 0;
        }
        job as usize
    });
    let Some(process) = child.raw_handle() else { return };
    if job == 0 || unsafe { AssignProcessToJobObject(job as _, process as _) } == 0 {
        tracing::warn!("движок не привязан к хосту: {}", std::io::Error::last_os_error());
    }
}

#[cfg(not(windows))]
pub fn tie(_child: &tokio::process::Child) {}
