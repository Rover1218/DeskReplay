//! How much memory and processor time this program really uses.

use windows::Win32::Foundation::FILETIME;
use windows::Win32::Graphics::Dxgi::{
    DXGI_MEMORY_SEGMENT_GROUP, DXGI_MEMORY_SEGMENT_GROUP_LOCAL,
    DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL, DXGI_QUERY_VIDEO_MEMORY_INFO, IDXGIAdapter3,
};
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX2};
use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
use windows::core::{Interface, Result};

use super::gpu::Gpu;

#[derive(Clone, Copy, Debug, Default)]
pub struct Memory {
    /// Private bytes: what the memory target is about.
    pub private: u64,
    /// The private part that is in RAM right now (Task Manager's figure).
    pub in_ram: u64,
    /// Graphics memory. On a built-in chip this is ordinary RAM.
    pub graphics: u64,
}

impl Memory {
    pub fn now(gpu: &Gpu) -> Result<Self> {
        let mut counters = PROCESS_MEMORY_COUNTERS_EX2::default();
        let size = size_of_val(&counters) as u32;
        unsafe { GetProcessMemoryInfo(GetCurrentProcess(), (&raw mut counters).cast(), size)? };
        Ok(Self {
            private: counters.PrivateUsage as u64,
            in_ram: counters.PrivateWorkingSetSize as u64,
            graphics: graphics(gpu, DXGI_MEMORY_SEGMENT_GROUP_LOCAL)?
                + graphics(gpu, DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL)?,
        })
    }

    pub fn max(self, other: Self) -> Self {
        Self {
            private: self.private.max(other.private),
            in_ram: self.in_ram.max(other.in_ram),
            graphics: self.graphics.max(other.graphics),
        }
    }
}

fn graphics(gpu: &Gpu, group: DXGI_MEMORY_SEGMENT_GROUP) -> Result<u64> {
    let mut info = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
    unsafe {
        gpu.adapter
            .cast::<IDXGIAdapter3>()?
            .QueryVideoMemoryInfo(0, group, &mut info)?
    };
    Ok(info.CurrentUsage)
}

/// This program's private memory and the part of it in RAM, without asking the graphics chip.
pub fn process_memory() -> (u64, u64) {
    let mut counters = PROCESS_MEMORY_COUNTERS_EX2::default();
    let size = size_of_val(&counters) as u32;
    let _ = unsafe { GetProcessMemoryInfo(GetCurrentProcess(), (&raw mut counters).cast(), size) };
    (
        counters.PrivateUsage as u64,
        counters.PrivateWorkingSetSize as u64,
    )
}

/// Processor time used so far by all threads, in 100 ns units.
pub fn processor_time() -> Result<i64> {
    let (mut created, mut ended, mut kernel, mut user) = Default::default();
    unsafe {
        GetProcessTimes(
            GetCurrentProcess(),
            &mut created,
            &mut ended,
            &mut kernel,
            &mut user,
        )?
    };
    let ticks = |t: FILETIME| (i64::from(t.dwHighDateTime) << 32) | i64::from(t.dwLowDateTime);
    Ok(ticks(kernel) + ticks(user))
}
