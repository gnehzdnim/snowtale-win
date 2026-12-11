//! SnowTale for Windows — Stage 0 PoC.
//!
//! A transparent, click-through, always-on-top snow overlay with three depth
//! layers, a tray icon to pause/quit, and live FPS/CPU/GPU/memory readouts.
//!
//! Run with `--seconds N` for an unattended performance sample.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![allow(non_snake_case, unsafe_op_in_unsafe_fn)]

use snowtale_win::render::{Gfx, Surface};
use snowtale_win::{log, stats, tray};

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Mutex;
use std::thread::JoinHandle;
use std::time::Instant;

use windows::core::{w, BOOL, PCWSTR};
use windows::Win32::Foundation::{
    GetLastError, ERROR_ALREADY_EXISTS, HANDLE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO,
};
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::System::Threading::{
    CreateMutexW, CreateWaitableTimerExW, GetCurrentThreadId, SetWaitableTimer,
    WaitForSingleObject, CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, TIMER_ALL_ACCESS,
};
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    DispatchMessageW, GetCursorPos, GetSystemMetrics, LoadCursorW, LoadIconW, MessageBoxW,
    PeekMessageW,
    PostMessageW, PostQuitMessage, RegisterClassW, SetForegroundWindow,
    SetWindowPos, ShowWindow, TrackPopupMenu, TranslateMessage, CS_HREDRAW, CS_VREDRAW,
    HWND_TOPMOST, IDC_ARROW, MB_ICONERROR, MB_OK, MF_SEPARATOR, MF_STRING,
    MONITORINFOF_PRIMARY, MSG, PM_REMOVE, SM_CXSCREEN, SM_CYSCREEN, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SW_HIDE, SW_SHOWNA, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON,
    WNDCLASSW, WM_CONTEXTMENU, WM_DESTROY, WM_HOTKEY, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_NCHITTEST, WM_NULL, WM_QUIT, WM_RBUTTONUP, WS_EX_LAYERED,
    WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
    CallNextHookEx, GetMessageW, MSLLHOOKSTRUCT, PostThreadMessageW, SetWindowsHookExW,
    UnhookWindowsHookEx, WH_MOUSE_LL,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT,
};

const CLASS_NAME: PCWSTR = w!("SnowTaleOverlay");

// Shared with the dedicated low-level mouse hook thread. The hook thread must
// answer immediately, so the render thread publishes a tiny ball snapshot and
// the hook only reads flags/positions.
static HOOK_BALLS: Mutex<Vec<(f32, f32, f32)>> = Mutex::new(Vec::new());
static HOOK_POS: Mutex<(i32, i32)> = Mutex::new((0, 0));
static HOOK_GRAB: AtomicBool = AtomicBool::new(false);
static HOOK_RELEASE: AtomicBool = AtomicBool::new(false);
static HOOK_ACTIVE: AtomicBool = AtomicBool::new(false);
static HOOK_TID: AtomicU32 = AtomicU32::new(0);

struct Args {
    total_flakes: usize,
    target_fps: f32,
    auto_seconds: Option<f32>,
    small: bool,
    clear_only: bool,
    red_debug: bool,
    full: bool,
}

impl Args {
    fn parse() -> Self {
        let mut args = Args {
            total_flakes: 1000,
            target_fps: 60.0,
            auto_seconds: None,
            small: false,
            clear_only: false,
            red_debug: false,
            full: false,
        };
        let mut it = std::env::args().skip(1);
        while let Some(a) = it.next() {
            match a.as_str() {
                "--seconds" => {
                    if let Some(v) = it.next().and_then(|v| v.parse::<f32>().ok()) {
                        args.auto_seconds = Some(v);
                    }
                }
                "--count" => {
                    if let Some(v) = it.next().and_then(|v| v.parse::<usize>().ok()) {
                        args.total_flakes = v.clamp(1, 5000);
                    }
                }
                "--fps" => {
                    if let Some(v) = it.next().and_then(|v| v.parse::<f32>().ok()) {
                        args.target_fps = v.clamp(5.0, 240.0);
                    }
                }
                "--small" => args.small = true,
                "--clear-only" => args.clear_only = true,
                "--red" => args.red_debug = true,
                "--full" => args.full = true,
                _ => {}
            }
        }
        args
    }
}

struct Monitor {
    rect: RECT,
    work: RECT,
    primary: bool,
}

struct App {
    log: log::Log,
    surfaces: Vec<Surface>,
    stats: stats::Stats,
    stats_text: String,
    visible: bool,
    tray: tray::Tray,
    timer: HANDLE,
    target_fps: f32,
    effective_fps: f32,
    last_frame: Instant,
    start: Instant,
    auto_seconds: Option<f32>,
    draw_errors: u32,
    present_anomalies: u32,
    clear_only: bool,
    red_debug: bool,
    hook_thread: Option<JoinHandle<()>>,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|cell| cell.borrow_mut().as_mut().map(f))
}

impl App {
    fn new(args: Args) -> windows::core::Result<Self> {
        let mut log = log::Log::new();
        unsafe {
            let hinstance = windows::Win32::System::LibraryLoader::GetModuleHandleW(None::<&PCWSTR>)?
                .into();

            // Icon embedded from app.rc (resource id 1).
            let app_icon = LoadIconW(Some(hinstance), PCWSTR(1 as *const u16)).unwrap_or_default();
            if app_icon.0.is_null() {
                log.line("warning: embedded app icon (resource 1) not found");
            }

            let wc = WNDCLASSW {
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(wndproc),
                hInstance: hinstance,
                hIcon: app_icon,
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                lpszClassName: CLASS_NAME,
                ..Default::default()
            };
            let atom = RegisterClassW(&wc);
            if atom == 0 {
                log.line("RegisterClassW returned 0 (class may already exist)");
            }

            let monitors = enumerate_monitors();
            if monitors.is_empty() {
                log.line("no monitors enumerated; using virtual primary screen");
            }
            let monitors = if monitors.is_empty() {
                vec![Monitor {
                    rect: RECT {
                        left: 0,
                        top: 0,
                        right: GetSystemMetrics(SM_CXSCREEN),
                        bottom: GetSystemMetrics(SM_CYSCREEN),
                    },
                    work: RECT {
                        left: 0,
                        top: 0,
                        right: GetSystemMetrics(SM_CXSCREEN),
                        bottom: GetSystemMetrics(SM_CYSCREEN),
                    },
                    primary: true,
                }]
            } else {
                monitors
            };

            // Debug aid: render into one small window instead of full-screen.
            let monitors = if args.small {
                vec![Monitor {
                    rect: RECT {
                        left: 200,
                        top: 200,
                        right: 800,
                        bottom: 600,
                    },
                    work: RECT {
                        left: 200,
                        top: 200,
                        right: 800,
                        bottom: 600,
                    },
                    primary: true,
                }]
            } else {
                monitors
            };

            let total_area: f64 = monitors
                .iter()
                .map(|m| {
                    let r = if args.full { m.rect } else { m.work };
                    ((r.right - r.left) as f64) * ((r.bottom - r.top) as f64)
                })
                .sum();

            // WS_EX_LAYERED is what makes the window truly click-through for
            // other processes; WS_EX_TRANSPARENT alone is not enough.
            // DirectComposition content still composites in this combination.
            let ex_style = WS_EX_TOPMOST
                | WS_EX_LAYERED
                | WS_EX_TOOLWINDOW
                | WS_EX_TRANSPARENT
                | WS_EX_NOREDIRECTIONBITMAP;

            // Phase 1: create and show every overlay window before touching
            // D3D/D2D/DComp (matches the working probe order).
            let mut created = Vec::new();
            for (i, m) in monitors.iter().enumerate() {
                let rect = if args.full { m.rect } else { m.work };
                let width = rect.right - rect.left;
                let height = rect.bottom - rect.top;
                let area = (width as f64) * (height as f64);
                let flakes = ((args.total_flakes as f64) * area / total_area)
                    .round()
                    .max(50.0) as usize;

                let hwnd = CreateWindowExW(
                    ex_style,
                    CLASS_NAME,
                    w!("SnowTale"),
                    WS_POPUP,
                    rect.left,
                    rect.top,
                    width,
                    height,
                    None,
                    None,
                    Some(hinstance),
                    None,
                )?;
                let _ = ShowWindow(hwnd, SW_SHOWNA);
                created.push((hwnd, rect, flakes, i, m.primary));
            }

            // Phase 2: create graphics devices and bind composition content.
            let gfx = Gfx::new()?;

            let mut surfaces = Vec::new();
            for (hwnd, rect, flakes, i, primary) in created {
                let surface = Surface::new(&gfx, hwnd, rect, flakes, 0x5EED + i as u64)?;
                log.line(&format!(
                    "monitor {i}: {}x{} at ({},{}) primary={} flakes={} hwnd={:?}",
                    rect.right - rect.left,
                    rect.bottom - rect.top,
                    rect.left,
                    rect.top,
                    primary,
                    flakes,
                    hwnd
                ));
                surfaces.push(surface);
            }

            // Emergency exit: Ctrl+Alt+Q. Always available even if the overlay
            // somehow intercepts pointer input.
            if let Err(e) = RegisterHotKey(
                Some(surfaces[0].hwnd),
                1,
                MOD_CONTROL | MOD_ALT | MOD_NOREPEAT,
                'Q' as u32,
            ) {
                log.line(&format!("RegisterHotKey failed: {e:?}"));
            }

            let tray = tray::Tray::new(surfaces[0].hwnd, app_icon);
            let timer = CreateWaitableTimerExW(
                None,
                PCWSTR::null(),
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                TIMER_ALL_ACCESS.0,
            )?;

            // Low-level mouse hook on its own thread, so it never delays input
            // behind the render loop.
            let hook_thread = Some(spawn_mouse_hook());

            let total_flakes: usize = surfaces.iter().map(|s| s.flake_count()).sum();
            log.line(&format!(
                "ready: {total_flakes} flakes, target {:.0} fps, auto_seconds={:?}",
                args.target_fps, args.auto_seconds
            ));

            Ok(Self {
                log,
                surfaces,
                stats: stats::Stats::new(),
                stats_text: format!("SnowTale PoC — {total_flakes} flakes"),
                visible: true,
                tray,
                timer,
                target_fps: args.target_fps,
                effective_fps: args.target_fps,
                last_frame: Instant::now(),
                start: Instant::now(),
                auto_seconds: args.auto_seconds,
                draw_errors: 0,
                present_anomalies: 0,
                clear_only: args.clear_only,
                red_debug: args.red_debug,
                hook_thread,
            })
        }
    }

    fn frame(&mut self) -> bool {
        let now = Instant::now();
        let dt = (now - self.last_frame).as_secs_f32().clamp(0.0, 0.1);
        self.last_frame = now;
        self.stats.frame();

        if let Some(s) = self.stats.maybe_sample() {
            let flakes: usize = self.surfaces.iter().map(|s| s.flake_count()).sum();
            let balls: usize = self.surfaces.iter().map(|s| s.ball_count()).sum();
            let snow: f32 = self.surfaces.iter().map(|s| s.snow_mass()).sum();
            self.stats_text = format!(
                "SnowTale PoC   FPS {:.0}   snow {}   CPU {:.1}%   GPU {:.1}%   MEM {:.0} MB",
                s.fps, flakes, s.cpu, s.gpu, s.mem_mb
            );
            self.log.line(&format!(
                "fps={:.1} cpu={:.1}% mem={:.1}MB gpu3d={:.1}% flakes={} balls={} pile={:.0} visible={} idle={}s",
                s.fps,
                s.cpu,
                s.mem_mb,
                s.gpu,
                flakes,
                balls,
                snow,
                self.visible,
                idle_seconds()
            ));
            self.update_effective_fps();
            self.reassert_topmost();
        }

        if let Some(secs) = self.auto_seconds {
            if self.start.elapsed().as_secs_f32() >= secs {
                self.log.line("auto-quit reached");
                return false;
            }
        }

        self.process_hook();

        if self.visible {
            for surface in &mut self.surfaces {
                match surface.draw(
                    dt,
                    &self.stats_text,
                    !self.clear_only,
                    self.red_debug,
                ) {
                    Ok(hr) => {
                        if hr != 0 {
                            self.present_anomalies += 1;
                            if self.present_anomalies <= 5 {
                                self.log.line(&format!("present hr=0x{hr:08X}"));
                            }
                        }
                    }
                    Err(e) => {
                        self.draw_errors += 1;
                        if self.draw_errors <= 5 {
                            self.log.line(&format!("draw error: {e:?}"));
                        }
                    }
                }
            }
        }

        self.update_hook_snapshot();

        let frame_time = 1.0 / self.effective_fps.max(1.0);
        self.wait_until(now + std::time::Duration::from_secs_f32(frame_time));
        true
    }

    fn wait_until(&self, deadline: Instant) {
        let now = Instant::now();
        if deadline <= now {
            return;
        }
        let nanos = (deadline - now).as_nanos() as i64;
        if nanos > 1_000_000 {
            let due = -(nanos / 100);
            unsafe {
                if SetWaitableTimer(self.timer, &due, 0, None, None, false).is_ok() {
                    let _ = WaitForSingleObject(self.timer, u32::MAX);
                }
            }
        } else {
            while Instant::now() < deadline {
                std::hint::spin_loop();
            }
        }
    }

    fn update_effective_fps(&mut self) {
        let idle = idle_seconds();
        self.effective_fps = if !self.visible {
            30.0
        } else if idle >= 300 {
            15.0
        } else if idle >= 60 {
            30.0
        } else {
            self.target_fps
        };
    }

    fn reassert_topmost(&mut self) {
        for s in &self.surfaces {
            if s.visible {
                unsafe {
                    let _ = SetWindowPos(
                        s.hwnd,
                        Some(HWND_TOPMOST),
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                    );
                }
            }
        }
    }

    fn toggle_visible(&mut self) {
        self.visible = !self.visible;
        for s in &mut self.surfaces {
            s.visible = self.visible;
            let _ = unsafe {
                ShowWindow(
                    s.hwnd,
                    if self.visible { SW_SHOWNA } else { SW_HIDE },
                )
            };
        }
        if self.visible {
            self.reassert_topmost();
        }
        self.update_effective_fps();
        self.log
            .line(&format!("overlay visible = {}", self.visible));
    }

    fn mouse_down(&mut self, pt: (i32, i32)) -> bool {
        if !self.visible {
            return false;
        }
        for s in &mut self.surfaces {
            let local = (
                (pt.0 - s.rect.left) as f32,
                (pt.1 - s.rect.top) as f32,
            );
            if local.0 >= -4.0
                && local.1 >= -4.0
                && local.0 <= s.width + 4.0
                && local.1 <= s.height + 4.0
            {
                if s.grab_ball(local) {
                    return true;
                }
                if s.claim_gift(local) {
                    return true;
                }
                if s.tap_tree(local) {
                    return true;
                }
                if s.grab_buddy(local) {
                    return true;
                }
            }
        }
        false
    }

    fn mouse_move(&mut self, pt: (i32, i32)) {
        if !self.visible {
            return;
        }
        for s in &mut self.surfaces {
            if s.is_dragging() {
                let local = (
                    (pt.0 - s.rect.left) as f32,
                    (pt.1 - s.rect.top) as f32,
                );
                s.drag_any(local);
            }
        }
    }

    fn mouse_up(&mut self, pt: (i32, i32)) -> bool {
        for s in &mut self.surfaces {
            if s.is_dragging() {
                let local = (
                    (pt.0 - s.rect.left) as f32,
                    (pt.1 - s.rect.top) as f32,
                );
                return s.release_any(local);
            }
        }
        false
    }

    /// Consume hook-thread requests once per frame.
    fn process_hook(&mut self) {
        if !self.visible {
            HOOK_GRAB.store(false, Ordering::SeqCst);
            HOOK_RELEASE.store(false, Ordering::SeqCst);
            HOOK_ACTIVE.store(false, Ordering::SeqCst);
            return;
        }
        if HOOK_GRAB.swap(false, Ordering::SeqCst) {
            let pos = HOOK_POS.lock().map(|p| *p).unwrap_or((0, 0));
            if self.mouse_down(pos) {
                HOOK_ACTIVE.store(true, Ordering::SeqCst);
            }
        }
        if HOOK_ACTIVE.load(Ordering::SeqCst) {
            let mut p = POINT::default();
            let _ = unsafe { GetCursorPos(&mut p) };
            self.mouse_move((p.x, p.y));
            if HOOK_RELEASE.swap(false, Ordering::SeqCst) {
                let pos = HOOK_POS.lock().map(|p| *p).unwrap_or((p.x, p.y));
                self.mouse_up(pos);
                HOOK_ACTIVE.store(false, Ordering::SeqCst);
            }
        } else {
            HOOK_RELEASE.store(false, Ordering::SeqCst);
        }
    }

    fn update_hook_snapshot(&self) {
        let mut balls = Vec::new();
        if self.visible {
            for s in &self.surfaces {
                for (x, y, r) in s.click_targets() {
                    balls.push((x + s.rect.left as f32, y + s.rect.top as f32, r));
                }
            }
        }
        if let Ok(mut guard) = HOOK_BALLS.lock() {
            *guard = balls;
        }
    }

    fn shutdown(&mut self) {
        self.log.line("shutting down");
        if let Some(thread) = self.hook_thread.take() {
            let mut tid = HOOK_TID.load(Ordering::SeqCst);
            for _ in 0..100 {
                if tid != 0 {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
                tid = HOOK_TID.load(Ordering::SeqCst);
            }
            if tid != 0 {
                let _ = unsafe { PostThreadMessageW(tid, WM_QUIT, WPARAM(0), LPARAM(0)) };
            }
            let _ = thread.join();
        }
        self.tray.remove();
        for s in &self.surfaces {
            let _ = unsafe { DestroyWindow(s.hwnd) };
        }
        self.surfaces.clear();
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, _wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_NCHITTEST => return LRESULT(HTTRANSPARENT_VALUE),
        m if m == tray::TRAY_CALLBACK => {
            let event = (lparam.0 as u32) & 0xFFFF;
            if event == WM_RBUTTONUP || event == WM_CONTEXTMENU {
                show_tray_menu(hwnd);
            } else if event == WM_LBUTTONUP {
                with_app(|app| app.toggle_visible());
            }
            return LRESULT(0);
        }
        WM_HOTKEY => {
            PostQuitMessage(0);
            return LRESULT(0);
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            return LRESULT(0);
        }
        _ => {}
    }
    unsafe { DefWindowProcW(hwnd, msg, _wparam, lparam) }
}

// HTTRANSPARENT as a constant usable in this module without importing the
// (i32) Win32 constant into the match arm above.
const HTTRANSPARENT_VALUE: isize = -1;

/// Global low-level mouse hook. Only clicks that land on a snowball are
/// swallowed; everything else is passed straight through to the desktop.
unsafe extern "system" fn hook_cb(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 {
        let msg = wparam.0 as u32;
        let info = &*(lparam.0 as *const MSLLHOOKSTRUCT);
        match msg {
            WM_LBUTTONDOWN => {
                let over_ball = HOOK_BALLS
                    .lock()
                    .map(|balls| {
                        let x = info.pt.x as f32;
                        let y = info.pt.y as f32;
                        balls.iter().any(|(bx, by, r)| {
                            let dx = x - bx;
                            let dy = y - by;
                            dx * dx + dy * dy <= (r + 2.0) * (r + 2.0)
                        })
                    })
                    .unwrap_or(false);
                if over_ball {
                    if let Ok(mut p) = HOOK_POS.lock() {
                        *p = (info.pt.x, info.pt.y);
                    }
                    HOOK_GRAB.store(true, Ordering::SeqCst);
                    return LRESULT(1);
                }
            }
            WM_LBUTTONUP => {
                if HOOK_ACTIVE.load(Ordering::SeqCst) || HOOK_GRAB.load(Ordering::SeqCst) {
                    if let Ok(mut p) = HOOK_POS.lock() {
                        *p = (info.pt.x, info.pt.y);
                    }
                    HOOK_RELEASE.store(true, Ordering::SeqCst);
                    return LRESULT(1);
                }
            }
            _ => {}
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

/// Install the low-level hook on a dedicated thread with its own message loop,
/// so input never waits for the render frame.
fn spawn_mouse_hook() -> JoinHandle<()> {
    std::thread::spawn(|| unsafe {
        let Ok(hmodule) = windows::Win32::System::LibraryLoader::GetModuleHandleW(None::<&PCWSTR>)
        else {
            return;
        };
        let hinstance = hmodule.into();
        let Ok(hook) = SetWindowsHookExW(WH_MOUSE_LL, Some(hook_cb), Some(hinstance), 0) else {
            return;
        };
        HOOK_TID.store(GetCurrentThreadId(), Ordering::SeqCst);
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        let _ = UnhookWindowsHookEx(hook);
    })
}

unsafe fn show_tray_menu(hwnd: HWND) {
    let Ok(menu) = CreatePopupMenu() else {
        return;
    };
    let _ = AppendMenuW(menu, MF_STRING, 1, w!("暂停 / 继续"));
    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
    let _ = AppendMenuW(menu, MF_STRING, 2, w!("退出 SnowTale"));
    let _ = SetForegroundWindow(hwnd);

    let mut pt = POINT::default();
    let _ = GetCursorPos(&mut pt);
    let cmd = TrackPopupMenu(
        menu,
        TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY,
        pt.x,
        pt.y,
        Some(0),
        hwnd,
        None,
    );
    let _ = DestroyMenu(menu);
    let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));

    match cmd.0 {
        1 => {
            with_app(|app| app.toggle_visible());
        }
        2 => unsafe { PostQuitMessage(0) },
        _ => {}
    }
}

unsafe extern "system" fn monitor_enum(
    monitor: HMONITOR,
    _hdc: HDC,
    _rect: *mut RECT,
    data: LPARAM,
) -> BOOL {
    let list = &mut *(data.0 as *mut Vec<Monitor>);
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        rcMonitor: RECT::default(),
        rcWork: RECT::default(),
        dwFlags: 0,
    };
    if GetMonitorInfoW(monitor, &mut info).as_bool() {
        list.push(Monitor {
            rect: info.rcMonitor,
            work: info.rcWork,
            primary: info.dwFlags & MONITORINFOF_PRIMARY != 0,
        });
    }
    BOOL(1)
}

fn enumerate_monitors() -> Vec<Monitor> {
    let mut monitors: Vec<Monitor> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(monitor_enum),
            LPARAM(&mut monitors as *mut _ as isize),
        );
    }
    monitors
}

fn idle_seconds() -> u32 {
    unsafe {
        let mut info = LASTINPUTINFO {
            cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
            dwTime: 0,
        };
        if GetLastInputInfo(&mut info).as_bool() {
            GetTickCount().wrapping_sub(info.dwTime) / 1000
        } else {
            0
        }
    }
}

fn main() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);

        // Single instance: leak the handle so it stays alive for the process
        // lifetime (otherwise the named mutex is destroyed immediately).
        if let Ok(mutex) = CreateMutexW(None, false, w!("Local\\SnowTaleWin.SingleInstance")) {
            if GetLastError() == ERROR_ALREADY_EXISTS {
                return;
            }
            // A raw HANDLE has no Drop impl, so this keeps the named mutex
            // alive for the whole process without explicitly closing it.
            let _ = mutex;
        }
    }

    let args = Args::parse();
    let app = match App::new(args) {
        Ok(app) => app,
        Err(e) => {
            let mut log = log::Log::new();
            log.line(&format!("FATAL startup error: {e:?}"));
            unsafe {
                let _ = MessageBoxW(
                    None,
                    w!("SnowTale 启动失败，详见 snowtale.log"),
                    w!("SnowTale"),
                    MB_OK | MB_ICONERROR,
                );
            }
            return;
        }
    };
    APP.with(|cell| *cell.borrow_mut() = Some(app));

    // Message pump + render loop. App is borrowed only for the duration of a
    // frame; window messages are dispatched without holding the borrow.
    loop {
        let mut quit = false;
        let mut msg = MSG::default();
        unsafe {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    quit = true;
                    break;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        if quit {
            break;
        }
        let keep_running = with_app(|app| app.frame()).unwrap_or(false);
        if !keep_running {
            break;
        }
    }

    APP.with(|cell| {
        if let Some(mut app) = cell.borrow_mut().take() {
            app.shutdown();
        }
    });

}
