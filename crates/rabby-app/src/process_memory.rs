/// Memory currently occupied by the running process, in bytes.
pub fn current_process_memory() -> Option<u64> {
    platform_memory()
}

#[cfg(target_os = "macos")]
fn platform_memory() -> Option<u64> {
    let mut info: libc::rusage_info_v2 = unsafe { std::mem::zeroed() };
    let result = unsafe {
        libc::proc_pid_rusage(
            std::process::id() as libc::c_int,
            libc::RUSAGE_INFO_V2,
            &mut info as *mut libc::rusage_info_v2 as *mut libc::rusage_info_t,
        )
    };
    if result != 0 {
        return None;
    }
    // Use resident size rather than physical footprint: macOS intermittently
    // accounts GPU ("owned unmapped graphics") pages in the footprint, making
    // it jump by tens of megabytes between samples.
    Some(info.ri_resident_size)
}

#[cfg(target_os = "linux")]
fn platform_memory() -> Option<u64> {
    let statm = std::fs::read_to_string("/proc/self/statm").ok()?;
    let resident_pages: u64 = statm.split_whitespace().nth(1)?.parse().ok()?;
    let page_size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    (page_size > 0).then_some(resident_pages * page_size as u64)
}

#[cfg(target_os = "windows")]
fn platform_memory() -> Option<u64> {
    use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows::Win32::System::Threading::GetCurrentProcess;

    let mut counters = PROCESS_MEMORY_COUNTERS {
        cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        ..Default::default()
    };
    unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, counters.cb) }.ok()?;
    Some(counters.WorkingSetSize as u64)
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
fn platform_memory() -> Option<u64> {
    None
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
#[cfg(test)]
mod tests {
    #[test]
    fn current_process_memory_is_positive() {
        assert!(super::current_process_memory().is_some_and(|bytes| bytes > 0));
    }
}
