//! Diagnostic: exercises the *main application's* Gfx/Surface modules in a
//! minimal window. Run with no args for a solid red frame; pass `content` to
//! also draw snowflakes and the stats text.

use std::time::Instant;

use snowtale_win::render::{Gfx, Surface};
use windows::core::{w, PCWSTR, Result};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::*;

unsafe extern "system" fn wp(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if m == WM_NCHITTEST {
        return LRESULT(-1);
    }
    DefWindowProcW(h, m, w, l)
}

fn main() -> Result<()> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let hinst = GetModuleHandleW(None::<&PCWSTR>)?.into();
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wp),
            hInstance: hinst,
            lpszClassName: w!("AppPathTest"),
            ..Default::default()
        };
        RegisterClassW(&wc);

        let rect = RECT {
            left: 200,
            top: 200,
            right: 1000,
            bottom: 700,
        };
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST
                | WS_EX_LAYERED
                | WS_EX_TOOLWINDOW
                | WS_EX_TRANSPARENT
                | WS_EX_NOREDIRECTIONBITMAP,
            w!("AppPathTest"),
            w!("AppPathTest"),
            WS_POPUP,
            rect.left,
            rect.top,
            rect.right - rect.left,
            rect.bottom - rect.top,
            None,
            None,
            Some(hinst),
            None,
        )?;
        let _ = ShowWindow(hwnd, SW_SHOWNA);

        let gfx = Gfx::new()?;
        let mut surface = Surface::new(&gfx, hwnd, rect, 200, 7)?;
        let draw_content = std::env::args().any(|a| a == "content");
        println!(
            "apppath: 800x500 window for 12s, content={draw_content}"
        );

        let start = Instant::now();
        while start.elapsed().as_secs() < 12 {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            let _ = surface.draw(0.016, Some("apppath test"), draw_content, true);
        }

        let _ = DestroyWindow(hwnd);
    }
    Ok(())
}
