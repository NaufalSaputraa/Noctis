use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetGuiResources, GR_GDIOBJECTS, GR_USEROBJECTS,
};

/// Returns the count of GDI objects currently allocated by the process.
pub fn gdi_object_count() -> u32 {
    unsafe { GetGuiResources(GetCurrentProcess(), GR_GDIOBJECTS) }
}

/// Returns the count of USER objects currently allocated by the process.
pub fn user_object_count() -> u32 {
    unsafe { GetGuiResources(GetCurrentProcess(), GR_USEROBJECTS) }
}

/// Returns the current process working set size in bytes.
pub fn working_set_bytes() -> u64 {
    let mut pmc = PROCESS_MEMORY_COUNTERS {
        cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        ..Default::default()
    };
    let ok = unsafe {
        GetProcessMemoryInfo(
            GetCurrentProcess(),
            &mut pmc,
            std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        )
    };
    if ok.is_ok() {
        pmc.WorkingSetSize as u64
    } else {
        0
    }
}
