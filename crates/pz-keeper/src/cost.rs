//! What a program costs the computer.

/// Memory of its own in bytes, and the processor time it has used in
/// seconds.
#[cfg(target_os = "linux")]
pub fn of(pid: u32) -> Option<(u64, f64)> {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    let kilobytes = |key: &str| status.lines().find_map(|l| l.strip_prefix(key)?.split_whitespace().next()?.parse::<u64>().ok());
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The name, between brackets, may hold anything.
    let mut fields = stat.rsplit_once(')')?.1.split_whitespace().skip(11);
    let ticks: u64 = fields.next()?.parse::<u64>().ok()? + fields.next()?.parse::<u64>().ok()?;
    Some((kilobytes("RssAnon:")? * 1024, ticks as f64 / 100.0))
}

#[cfg(windows)]
pub fn of(pid: u32) -> Option<(u64, f64)> {
    use windows_sys::Win32::Foundation::{CloseHandle, FILETIME};
    use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX};
    use windows_sys::Win32::System::Threading::{GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    // SAFETY: the handle is open while it is used, and each structure is of
    // the size that is said.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return None;
        }
        let size = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
        let mut memory: PROCESS_MEMORY_COUNTERS_EX = std::mem::zeroed();
        memory.cb = size;
        let mut times: [FILETIME; 4] = std::mem::zeroed();
        let [began, ended, kernel, user] = &mut times;
        let good = K32GetProcessMemoryInfo(process, (&mut memory as *mut PROCESS_MEMORY_COUNTERS_EX).cast::<PROCESS_MEMORY_COUNTERS>(), size) != 0
            && GetProcessTimes(process, began, ended, kernel, user) != 0;
        CloseHandle(process);
        let seconds = |t: &FILETIME| (u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime)) as f64 / 1e7;
        good.then(|| (memory.WorkingSetSize as u64, seconds(kernel) + seconds(user)))
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
pub fn of(_pid: u32) -> Option<(u64, f64)> {
    None
}

#[cfg(test)]
mod tests {
    #[test]
    #[cfg(any(target_os = "linux", windows))]
    fn this_one_costs_something() {
        let (memory, _) = super::of(std::process::id()).unwrap();
        assert!(memory > 100_000);
    }
}
