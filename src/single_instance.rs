//! Named-mutex single-instance guard, with optional wait for the old process
//! to exit during a self-update restart.

use std::time::{Duration, Instant};

use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE,
};
use windows::Win32::System::Threading::CreateMutexW;

#[cfg(debug_assertions)]
pub const APP_MUTEX: &str = "Local\\SnowTaleWin.SingleInstance.Debug";
#[cfg(not(debug_assertions))]
pub const APP_MUTEX: &str = "Local\\SnowTaleWin.SingleInstance";

/// Acquire the named mutex, retrying until `wait` elapses.
///
/// Returns the handle on success; the caller must keep it alive for as long as
/// single-instance behavior is required. Tests may close it explicitly.
pub fn acquire(name: &str, wait: Duration) -> Option<HANDLE> {
    let name: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    let deadline = Instant::now() + wait;
    loop {
        let handle = unsafe { CreateMutexW(None, false, PCWSTR(name.as_ptr())) }.ok()?;
        if unsafe { GetLastError() } != ERROR_ALREADY_EXISTS {
            return Some(handle);
        }
        unsafe {
            let _ = CloseHandle(handle);
        }
        if Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::mpsc;
    use std::time::Instant;
    use windows::Win32::Foundation::CloseHandle;

    static NEXT: AtomicU64 = AtomicU64::new(0);

    fn unique_name() -> String {
        let n = NEXT.fetch_add(1, Ordering::SeqCst);
        format!("Local\\SnowTaleTest-{}-{n}", std::process::id())
    }

    #[test]
    fn acquire_waits_for_release() {
        let name = unique_name();
        let holder_name = name.clone();
        let (ready_tx, ready_rx) = mpsc::channel();
        let holder = std::thread::spawn(move || {
            let handle = acquire(&holder_name, Duration::ZERO).expect("holder acquire");
            ready_tx.send(()).unwrap();
            std::thread::sleep(Duration::from_millis(500));
            unsafe {
                let _ = CloseHandle(handle);
            }
        });
        ready_rx.recv().unwrap();

        let start = Instant::now();
        let handle = acquire(&name, Duration::from_secs(2)).expect("second acquire");
        let elapsed = start.elapsed();
        unsafe {
            let _ = CloseHandle(handle);
        }
        holder.join().unwrap();
        assert!(elapsed >= Duration::from_millis(300), "{elapsed:?}");
    }

    #[test]
    fn acquire_times_out() {
        let name = unique_name();
        let holder_name = name.clone();
        let (ready_tx, ready_rx) = mpsc::channel();
        let holder = std::thread::spawn(move || {
            let handle = acquire(&holder_name, Duration::ZERO).expect("holder acquire");
            ready_tx.send(()).unwrap();
            std::thread::sleep(Duration::from_millis(1000));
            unsafe {
                let _ = CloseHandle(handle);
            }
        });
        ready_rx.recv().unwrap();

        assert!(acquire(&name, Duration::from_millis(100)).is_none());
        holder.join().unwrap();
        let handle = acquire(&name, Duration::ZERO).expect("after release");
        unsafe {
            let _ = CloseHandle(handle);
        }
    }
}
