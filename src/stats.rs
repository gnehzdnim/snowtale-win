//! Real-time process / GPU measurements for the PoC report.
//!
//! CPU  = share of one logical core (0..=100*ncores).
//! GPU  = sum of all `engtype_3D` engine utilization from PDH (0..=100 per engine),
//!        i.e. "how busy are the 3D engines in total", system-wide.
//! MEM  = private working set.

use std::time::Instant;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::Performance::*;
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};

#[derive(Clone, Copy, Default)]
pub struct Sample {
    pub fps: f32,
    pub cpu: f32,
    pub mem_mb: f32,
    pub gpu: f32,
}

pub struct Stats {
    last: Instant,
    frames: u64,
    cpu_last: u64,
    pub samples: u32,
}

impl Stats {
    pub fn new() -> Self {
        Self {
            last: Instant::now(),
            frames: 0,
            cpu_last: process_cpu_100ns(),
            samples: 0,
        }
    }

    pub fn frame(&mut self) {
        self.frames += 1;
    }

    /// Returns a sample roughly once per second, otherwise `None`.
    pub fn maybe_sample(&mut self) -> Option<Sample> {
        let elapsed = self.last.elapsed();
        if elapsed < std::time::Duration::from_secs(1) {
            return None;
        }
        let secs = elapsed.as_secs_f32();
        let fps = self.frames as f32 / secs;
        self.frames = 0;
        self.last = Instant::now();

        let cpu_now = process_cpu_100ns();
        let cpu_delta = cpu_now.saturating_sub(self.cpu_last) as f64;
        self.cpu_last = cpu_now;
        let cpu = (cpu_delta / (secs as f64 * 10_000_000.0) * 100.0) as f32;

        let mut counters = PROCESS_MEMORY_COUNTERS::default();
        counters.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        let mem_mb = unsafe {
            GetProcessMemoryInfo(
                GetCurrentProcess(),
                &mut counters,
                std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
            )
            .ok()
            .map(|_| counters.WorkingSetSize as f32 / (1024.0 * 1024.0))
            .unwrap_or(0.0)
        };

        let gpu = GPU.with(|g| g.borrow_mut().sample());

        self.samples += 1;
        Some(Sample {
            fps,
            cpu,
            mem_mb,
            gpu,
        })
    }
}

fn process_cpu_100ns() -> u64 {
    unsafe {
        let proc = GetCurrentProcess();
        let mut creation = FILETIME::default();
        let mut exit = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        if GetProcessTimes(proc, &mut creation, &mut exit, &mut kernel, &mut user).is_err() {
            return 0;
        }
        let k = ((kernel.dwHighDateTime as u64) << 32) | kernel.dwLowDateTime as u64;
        let u = ((user.dwHighDateTime as u64) << 32) | user.dwLowDateTime as u64;
        k + u
    }
}

// ---------------------------------------------------------------------------
// GPU utilization via PDH ("\GPU Engine(*)\Utilization Percentage")
// ---------------------------------------------------------------------------

struct GpuMeter {
    query: PDH_HQUERY,
    counter: PDH_HCOUNTER,
    ok: bool,
}

impl GpuMeter {
    fn new() -> Self {
        unsafe {
            let mut query = PDH_HQUERY::default();
            let mut counter = PDH_HCOUNTER::default();
            let mut ok = false;
            if PdhOpenQueryW(PCWSTR::null(), 0, &mut query) == 0 {
                if PdhAddEnglishCounterW(
                    query,
                    w!("\\GPU Engine(*)\\Utilization Percentage"),
                    0,
                    &mut counter,
                ) == 0
                {
                    let _ = PdhCollectQueryData(query); // prime it
                    ok = true;
                } else {
                    let _ = PdhCloseQuery(query);
                }
            }
            Self { query, counter, ok }
        }
    }

    fn sample(&mut self) -> f32 {
        if !self.ok {
            return 0.0;
        }
        unsafe {
            if PdhCollectQueryData(self.query) != 0 {
                return 0.0;
            }
            let mut size = 0u32;
            let mut count = 0u32;
            let status = PdhGetFormattedCounterArrayW(
                self.counter,
                PDH_FMT_DOUBLE,
                &mut size,
                &mut count,
                None,
            );
            if status != PDH_MORE_DATA || size == 0 {
                return 0.0;
            }

            let item_size = std::mem::size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>();
            let cap = size as usize / item_size + 1;
            let mut buf: Vec<PDH_FMT_COUNTERVALUE_ITEM_W> = Vec::with_capacity(cap);
            let status = PdhGetFormattedCounterArrayW(
                self.counter,
                PDH_FMT_DOUBLE,
                &mut size,
                &mut count,
                Some(buf.as_mut_ptr()),
            );
            if status != 0 || count as usize > cap {
                return 0.0;
            }
            buf.set_len(count as usize);

            let mut total = 0.0f64;
            for item in &buf {
                if item.szName.is_null() {
                    continue;
                }
                let name = item.szName.to_string().unwrap_or_default();
                if name.contains("engtype_3D") {
                    total += item.FmtValue.Anonymous.doubleValue;
                }
            }
            total as f32
        }
    }
}

impl Drop for GpuMeter {
    fn drop(&mut self) {
        if self.ok {
            unsafe {
                let _ = PdhCloseQuery(self.query);
            }
        }
    }
}

thread_local! {
    static GPU: std::cell::RefCell<GpuMeter> = std::cell::RefCell::new(GpuMeter::new());
}
