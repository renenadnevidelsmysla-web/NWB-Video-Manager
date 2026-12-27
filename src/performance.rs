//! Windows scheduling hints; failures are nonfatal (OS retains final control).
#[cfg(windows)]
mod win {
    use std::ffi::c_void;
    type Handle = *mut c_void;
    #[repr(C)]
    struct PowerState { version: u32, control_mask: u32, state_mask: u32 }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetSystemCpuSetInformation(info: *mut c_void, len: u32, returned: *mut u32, process: Handle, flags: u32) -> i32;
        fn SetProcessDefaultCpuSets(process: Handle, ids: *const u32, count: u32) -> i32;
        fn GetCurrentProcess() -> Handle;
        fn SetPriorityClass(process: Handle, class: u32) -> i32;
        fn SetProcessInformation(process: Handle, class: i32, info: *const c_void, size: u32) -> i32;
    }
    // Optional P-core preference. CPU-set records are variable length; parse only
    // documented fixed prefix of CpuSet records, without alignment assumptions.
    fn prefer_p_cores(handle: Handle) {
        if std::env::var_os("NWB_P_CORES_ONLY").as_deref() != Some(std::ffi::OsStr::new("1")) { return; }
        let mut len = 0u32;
        unsafe { GetSystemCpuSetInformation(std::ptr::null_mut(), 0, &mut len, handle, 0); }
        if len == 0 || len > 16 * 1024 * 1024 { return; }
        let mut buf = vec![0u64; (len as usize + 7) / 8];
        if unsafe { GetSystemCpuSetInformation(buf.as_mut_ptr().cast(), len, &mut len, handle, 0) } == 0 { return; }
        let bytes = unsafe { std::slice::from_raw_parts(buf.as_ptr().cast::<u8>(), len as usize) };
        let mut records = Vec::new();
        let mut offset = 0;
        while offset + 8 <= bytes.len() {
            let size = u32::from_ne_bytes(bytes[offset..offset+4].try_into().unwrap()) as usize;
            if size < 8 || size > bytes.len() - offset { break; }
            let kind = u32::from_ne_bytes(bytes[offset+4..offset+8].try_into().unwrap());
            if kind == 0 && size >= 20 {
                let id = u32::from_ne_bytes(bytes[offset+8..offset+12].try_into().unwrap());
                let efficiency = bytes[offset+18];
                records.push((id, efficiency));
            }
            offset += size;
        }
        if let Some(max) = records.iter().map(|r| r.1).max() {
            let ids: Vec<u32> = records.iter().filter(|r| r.1 == max).map(|r| r.0).collect();
            if !ids.is_empty() { unsafe { SetProcessDefaultCpuSets(handle, ids.as_ptr(), ids.len() as u32); } }
        }
    }
    pub fn tune(handle: Handle) {
        let state = PowerState { version: 1, control_mask: 1, state_mask: 0 };
        unsafe {
            SetPriorityClass(handle, 0x80); // HIGH_PRIORITY_CLASS
            SetProcessInformation(handle, 4, (&state as *const PowerState).cast(), std::mem::size_of::<PowerState>() as u32);
        }
        prefer_p_cores(handle);
    }
    pub fn current() { tune(unsafe { GetCurrentProcess() }); }
}
pub fn current() { #[cfg(windows)] win::current(); }
pub fn child(child: &std::process::Child) {
    #[cfg(windows)] { use std::os::windows::io::AsRawHandle; win::tune(child.as_raw_handle()); }
    #[cfg(not(windows))] let _ = child;
}
