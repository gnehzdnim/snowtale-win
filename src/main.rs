//! SnowTale for Windows — Stage 0 PoC.
//!
//! A transparent, click-through, always-on-top snow overlay with three depth
//! layers, a tray icon to pause/quit, and live FPS/CPU/GPU/memory readouts.
//!
//! Run with `--seconds N` for an unattended performance sample.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![allow(non_snake_case, unsafe_op_in_unsafe_fn)]

use snowtale_win::config::{self, Config, DailyStats};
use snowtale_win::render::{Gfx, Surface};
use snowtale_win::{log, single_instance, stats, tray, update};

mod update_progress;

use std::cell::RefCell;
use std::ffi::OsString;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Mutex;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use windows::core::{w, BOOL, PCWSTR};
use windows::Win32::Foundation::{
    HANDLE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO,
};
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_SZ,
};
use windows::Win32::System::RemoteDesktop::{
    WTSRegisterSessionNotification, NOTIFY_FOR_THIS_SESSION,
};
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::System::Threading::{
    CreateWaitableTimerExW, GetCurrentThreadId, SetWaitableTimer, WaitForSingleObject,
    CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, TIMER_ALL_ACCESS,
};
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
use windows::Win32::UI::Shell::{ShellExecuteW, NIN_BALLOONUSERCLICK};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    DispatchMessageW, GetCursorPos, GetSystemMetrics, LoadCursorW, LoadIconW, MessageBoxW,
    PeekMessageW,
    PostMessageW, PostQuitMessage, RegisterClassW, SetForegroundWindow,
    SetWindowPos, ShowWindow, TrackPopupMenu, TranslateMessage, KillTimer, SetTimer,
    CS_HREDRAW, CS_VREDRAW,
    HWND_TOPMOST, IDC_ARROW, IDNO, IDYES, MB_ICONERROR, MB_ICONINFORMATION, MB_ICONQUESTION,
    MB_OK, MB_YESNO, MB_YESNOCANCEL, MESSAGEBOX_STYLE, MF_CHECKED, MF_GRAYED, MF_SEPARATOR,
    MF_STRING, MF_UNCHECKED, MONITORINFOF_PRIMARY, MSG, PM_REMOVE, PBT_APMRESUMEAUTOMATIC,
    PBT_APMRESUMESUSPEND, PBT_APMSUSPEND, SM_CXSCREEN, SM_CYSCREEN, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SW_HIDE, SW_SHOWNA, SW_SHOWNORMAL, TPM_NONOTIFY, TPM_RETURNCMD,
    TPM_RIGHTBUTTON,
    WNDCLASSW, WM_CONTEXTMENU, WM_DESTROY, WM_HOTKEY, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEMOVE, WM_NCHITTEST, WM_NULL, WM_POWERBROADCAST, WM_QUIT, WM_RBUTTONUP, WM_TIMER, WM_WTSSESSION_CHANGE,
    WTS_SESSION_LOCK, WTS_SESSION_UNLOCK, WS_EX_LAYERED,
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
static HOOK_PANEL_RECT: Mutex<Option<(i32, i32, i32, i32)>> = Mutex::new(None);
static HOOK_PANEL_ACTIVE: AtomicBool = AtomicBool::new(false);
static HOOK_PANEL_EVENTS: Mutex<Vec<(u8, i32, i32)>> = Mutex::new(Vec::new());
static TRAY_MENU_OPEN: AtomicBool = AtomicBool::new(false);
const TRAY_ANIM_TIMER_ID: usize = 0x5354;

struct Args {
    total_flakes: usize,
    count_given: bool,
    target_fps: f32,
    auto_seconds: Option<f32>,
    small: bool,
    clear_only: bool,
    red_debug: bool,
    full: bool,
    version: bool,
    no_update: bool,
    after_update: bool,
    log: bool,
    show_stats: bool,
    panel: bool,
    #[cfg(debug_assertions)]
    update_api: Option<String>,
    #[cfg(debug_assertions)]
    update_yes: bool,
}

impl Args {
    fn parse() -> Self {
        let mut args = Args {
            total_flakes: 500,
            count_given: false,
            target_fps: 60.0,
            auto_seconds: None,
            small: false,
            clear_only: false,
            red_debug: false,
            full: false,
            version: false,
            no_update: false,
            after_update: false,
            log: false,
            show_stats: cfg!(debug_assertions),
            panel: false,
            #[cfg(debug_assertions)]
            update_api: None,
            #[cfg(debug_assertions)]
            update_yes: false,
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
                        args.count_given = true;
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
                "--version" => args.version = true,
                "--no-update" => args.no_update = true,
                "--after-update" => args.after_update = true,
                "--log" => args.log = true,
                "--stats" => args.show_stats = true,
                "--no-stats" => args.show_stats = false,
                "--panel" => args.panel = true,
                #[cfg(debug_assertions)]
                "--update-api" => {
                    if let Some(v) = it.next() {
                        args.update_api = Some(v);
                    }
                }
                #[cfg(debug_assertions)]
                "--update-yes" => args.update_yes = true,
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
    show_stats: bool,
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
    update_available: Option<update::ReleaseInfo>,
    update_manual: bool,
    update_user_download: bool,
    update_page_url: Option<String>,
    update_busy: bool,
    update_progress: Option<u32>,
    update_version: Option<String>,
    update_ui: Option<update_progress::ProgressWindow>,
    next_update_check: Option<Instant>,
    update_api: Option<String>,
    update_auto_yes: bool,
    after_update: bool,
    after_update_notified: bool,
    cleanup_done: bool,
    original_args: Vec<OsString>,
    config: Config,
    saved_stats: DailyStats,
    today: String,
    stats_dirty: bool,
    last_stats_save: Instant,
    paused_external: bool,
    screen_locked: bool,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

fn with_borrow_mut<T, R>(
    cell: &RefCell<Option<T>>,
    f: impl FnOnce(&mut T) -> R,
) -> Option<R> {
    cell.try_borrow_mut()
        .ok()
        .and_then(|mut slot| slot.as_mut().map(f))
}

fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|cell| with_borrow_mut(cell, f))
}

enum UpdateAction {
    Prompt(update::ReleaseInfo),
    Message(String, MESSAGEBOX_STYLE),
    MessageOpenPage(String, MESSAGEBOX_STYLE, String),
}

fn failure_action(
    manual: bool,
    user_download: bool,
    error: &str,
    page_url: &str,
) -> Option<UpdateAction> {
    if !(manual || user_download) {
        return None;
    }
    Some(UpdateAction::MessageOpenPage(
        format!("更新失败：\n{error}\n\n要打开发布页手动下载吗？"),
        MB_YESNO | MB_ICONERROR,
        page_url.to_string(),
    ))
}

fn show_message(hwnd: HWND, text: &str, flags: MESSAGEBOX_STYLE) {
    let text: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let _ = MessageBoxW(
            Some(hwnd),
            PCWSTR(text.as_ptr()),
            w!("SnowTale"),
            flags,
        );
    }
}

fn ask_message(hwnd: HWND, text: &str, flags: MESSAGEBOX_STYLE) -> i32 {
    let text: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        MessageBoxW(
            Some(hwnd),
            PCWSTR(text.as_ptr()),
            w!("SnowTale"),
            flags,
        )
        .0
    }
}

fn open_url(url: &str) {
    let url: Vec<u16> = url.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let _ = ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(url.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

fn open_folder(path: &std::path::Path) {
    open_url(&path.to_string_lossy());
}

fn handle_update_action(hwnd: HWND, action: UpdateAction) {
    match action {
        UpdateAction::Prompt(info) => {
            if info.sha256.is_none() {
                show_message(
                    hwnd,
                    "该版本未提供 SHA-256 校验值，无法自动安装。将打开发布页。",
                    MB_OK | MB_ICONINFORMATION,
                );
                open_url(&info.page_url);
                return;
            }
            let text = format!(
                "发现新版本 v{}（当前 v{}）。\n\n更新来自 GitHub Releases，当前构建未做代码签名。\n安装后 SnowTale 会自动重启。\n\n现在下载并安装吗？",
                info.version,
                update::VERSION
            );
            match ask_message(hwnd, &text, MB_YESNOCANCEL | MB_ICONQUESTION) {
                result if result == IDYES.0 => {
                    with_app(|app| app.begin_download(info, true));
                }
                result if result == IDNO.0 => open_url(&info.page_url),
                _ => {}
            }
        }
        UpdateAction::Message(text, flags) => show_message(hwnd, &text, flags),
        UpdateAction::MessageOpenPage(text, flags, page) => {
            if ask_message(hwnd, &text, flags) == IDYES.0 {
                open_url(&page);
            }
        }
    }
}

impl App {
    fn new(args: Args, log_enabled: bool) -> windows::core::Result<Self> {
        let mut log = log::Log::new(log_enabled);
        update::install::cleanup_stale(&update::updates_dir());
        let today = config::today_key();
        let mut app_cfg = config::load_config();
        if args.count_given {
            app_cfg.snow_count = args.total_flakes;
        }
        let saved_stats = config::load_stats(&today);
        let base_count = if app_cfg.save_battery {
            app_cfg.snow_count.min(140)
        } else {
            app_cfg.snow_count
        };
        unsafe {
            let hinstance = windows::Win32::System::LibraryLoader::GetModuleHandleW(None::<&PCWSTR>)?
                .into();

            // Icon/VERSIONINFO embedded by build.rs (resource id 1).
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
                let flakes = ((base_count as f64) * area / total_area)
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
                let mut mcfg = app_cfg.clone();
                mcfg.snow_count = flakes;
                let surface = Surface::new_with_config(&gfx, hwnd, rect, 0x5EED + i as u64, &mcfg)?;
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

            if args.panel {
                if let Some(s) = surfaces.first_mut() {
                    s.toggle_panel();
                }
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
            let _ = WTSRegisterSessionNotification(surfaces[0].hwnd, NOTIFY_FOR_THIS_SESSION);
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

            let original_args: Vec<OsString> = std::env::args_os().skip(1).collect();
            let auto_check = !args.no_update
                && !args.after_update
                && args.auto_seconds.is_none()
                && cfg!(not(debug_assertions));
            #[cfg(debug_assertions)]
            let update_api = args
                .update_api
                .clone()
                .filter(|url| update::is_loopback_url(url));
            #[cfg(not(debug_assertions))]
            let update_api: Option<String> = None;
            #[cfg(debug_assertions)]
            if args.update_api.is_some() && update_api.is_none() {
                log.line("warning: ignoring non-loopback --update-api");
            }
            #[cfg(debug_assertions)]
            let forced_check = update_api.is_some();
            #[cfg(not(debug_assertions))]
            let forced_check = false;
            let next_update_check = if forced_check {
                Some(Instant::now())
            } else if auto_check {
                Some(Instant::now() + Duration::from_secs(5))
            } else {
                None
            };
            #[cfg(debug_assertions)]
            let update_auto_yes = args.update_yes;
            #[cfg(not(debug_assertions))]
            let update_auto_yes = false;

            let update_ui = update_progress::ProgressWindow::new();

            Ok(Self {
                log,
                surfaces,
                stats: stats::Stats::new(),
                stats_text: format!("SnowTale PoC — {total_flakes} flakes"),
                show_stats: args.show_stats,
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
                update_available: None,
                update_manual: false,
                update_user_download: false,
                update_page_url: None,
                update_busy: false,
                update_progress: None,
                update_version: None,
                update_ui,
                next_update_check,
                update_api,
                update_auto_yes,
                after_update: args.after_update,
                after_update_notified: false,
                cleanup_done: false,
                original_args,
                config: app_cfg,
                saved_stats,
                today,
                stats_dirty: false,
                last_stats_save: Instant::now(),
                paused_external: false,
                screen_locked: false,
            })
        }
    }

    fn frame(&mut self) -> bool {
        let now = Instant::now();
        let dt = (now - self.last_frame).as_secs_f32().clamp(0.0, 0.1);
        self.last_frame = now;
        self.stats.frame();
        self.tick_updates(now);

        if !self.cleanup_done && self.after_update && self.start.elapsed() >= Duration::from_secs(10) {
            self.cleanup_done = true;
            update::install::cleanup_old_current();
            self.log.line("update cleanup: removed old executable if present");
        }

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

        if self.paused_external || self.screen_locked {
            self.wait_until(now + Duration::from_millis(50));
            return true;
        }

        let today = config::today_key();
        if today != self.today {
            self.today = today.clone();
            self.saved_stats.roll_day(&today);
            self.stats_dirty = true;
        }

        self.process_hook();

        if let Some(s) = self.surfaces.first_mut() {
            s.set_panel_stats(
                self.saved_stats.flakes_today,
                self.saved_stats.snowmen_built,
                self.saved_stats.plow_trips,
            );
        }

        if self.visible {
            for surface in &mut self.surfaces {
                let stats = if self.show_stats {
                    Some(self.stats_text.as_str())
                } else {
                    None
                };
                match surface.draw(dt, stats, !self.clear_only, self.red_debug) {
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

        let mut landed = 0u32;
        let mut snowmen = 0u32;
        let mut sweeps = 0u32;
        for s in &mut self.surfaces {
            let (a, b, c) = s.take_events();
            landed += a;
            snowmen += b;
            sweeps += c;
        }
        if landed > 0 {
            self.saved_stats.add_flakes(&self.today, landed);
            self.stats_dirty = true;
        }
        for _ in 0..snowmen {
            self.saved_stats.add_snowman(&self.today);
            self.stats_dirty = true;
        }
        for _ in 0..sweeps {
            self.saved_stats.add_plow_trip(&self.today);
            self.stats_dirty = true;
        }
        if self.stats_dirty && now.duration_since(self.last_stats_save) >= Duration::from_millis(2500) {
            config::save_stats(&self.saved_stats);
            self.last_stats_save = now;
            self.stats_dirty = false;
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
        self.effective_fps = if !self.visible || self.config.save_battery {
            30.0
        } else if idle >= 300 {
            15.0
        } else if idle >= 60 {
            30.0
        } else {
            self.target_fps
        };
    }

    fn apply_config(&mut self) {
        self.config.clamp();
        for s in &mut self.surfaces {
            s.apply_config(&self.config);
        }
        config::save_config(&self.config);
        self.update_effective_fps();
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
                if s.grab_buddy(local) {
                    return true;
                }
                if s.grab_tree(local) {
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
            HOOK_PANEL_ACTIVE.store(false, Ordering::SeqCst);
            if let Ok(mut q) = HOOK_PANEL_EVENTS.lock() {
                q.clear();
            }
            return;
        }
        let panel_events: Vec<(u8, i32, i32)> = HOOK_PANEL_EVENTS
            .lock()
            .map(|mut q| std::mem::take(&mut *q))
            .unwrap_or_default();
        if !panel_events.is_empty() {
            if let Some(s) = self.surfaces.first_mut() {
                let (left, top) = (s.rect.left, s.rect.top);
                for (kind, x, y) in panel_events {
                    s.panel_mouse(kind, (x - left) as f32, (y - top) as f32);
                }
            }
            if let Some(cfg) = self.surfaces.first_mut().and_then(|s| s.take_panel_config()) {
                self.config = cfg;
                for s in &mut self.surfaces {
                    s.apply_config(&self.config);
                }
                config::save_config(&self.config);
                self.update_effective_fps();
            }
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
        let panel_rect = if self.visible {
            self.surfaces
                .first()
                .filter(|s| s.panel_is_open())
                .map(|s| s.panel_rect_screen())
        } else {
            None
        };
        if let Ok(mut guard) = HOOK_PANEL_RECT.lock() {
            *guard = panel_rect;
        }
    }

    fn tick_updates(&mut self, now: Instant) {
        if let Some(due) = self.next_update_check {
            if now >= due {
                self.next_update_check = Some(now + Duration::from_secs(24 * 60 * 60));
                if !update::is_busy() {
                    self.start_update_check(false);
                }
            }
        }

        if let Some(progress) = update::progress_percent() {
            if self.update_progress != Some(progress) {
                self.update_progress = Some(progress);
                self.tray.set_tip(&format!("正在下载更新 {progress}%…"));
                if let Some(ui) = self.update_ui.as_mut() {
                    let detail = match self.update_version.as_deref() {
                        Some(v) => format!("v{v} · {progress}%"),
                        None => format!("{progress}%"),
                    };
                    ui.set("正在下载 SnowTale 更新", &detail, Some(progress));
                }
            }
        }

        if self.after_update && !self.after_update_notified {
            self.after_update_notified = true;
            self.tray.show_balloon(
                "SnowTale 更新完成",
                &format!("已更新到 v{}", update::VERSION),
            );
        }
    }

    fn start_update_check(&mut self, manual: bool) {
        if update::is_busy() || self.update_busy {
            return;
        }
        let url = self
            .update_api
            .clone()
            .unwrap_or_else(|| update::DEFAULT_API_URL.to_string());
        self.update_manual = manual;
        self.update_busy = true;
        self.log
            .line(&format!("update check started (manual={manual})"));
        update::start_check(self.surfaces[0].hwnd, url);
    }

    fn on_update_event(&mut self) -> Option<UpdateAction> {
        self.update_busy = false;
        self.update_progress = None;
        let Some(event) = update::take_event() else {
            return None;
        };
        match event {
            update::UpdateEvent::Available(info) => {
                self.log
                    .line(&format!("update available: v{}", info.version));
                self.update_available = Some(info.clone());
                if self.update_auto_yes {
                    self.begin_download(info, false);
                    None
                } else if self.update_manual {
                    self.update_manual = false;
                    Some(UpdateAction::Prompt(info))
                } else {
                    self.tray.show_balloon(
                        "SnowTale 更新",
                        &format!(
                            "发现新版本 v{}（当前 v{}）",
                            info.version,
                            update::VERSION
                        ),
                    );
                    None
                }
            }
            update::UpdateEvent::UpToDate => {
                self.log.line("update check: up to date");
                if self.update_manual {
                    self.update_manual = false;
                    Some(UpdateAction::Message(
                        format!("已是最新版本 v{}。", update::VERSION),
                        MB_OK | MB_ICONINFORMATION,
                    ))
                } else {
                    None
                }
            }
            update::UpdateEvent::Failed(error) => {
                self.log.line(&format!("update failed: {error}"));
                self.tray.reset_tip();
                self.update_version = None;
                if let Some(ui) = self.update_ui.as_mut() {
                    ui.hide();
                }
                let page = self
                    .update_page_url
                    .clone()
                    .unwrap_or_else(|| update::RELEASES_PAGE.to_string());
                let action = failure_action(
                    self.update_manual,
                    self.update_user_download,
                    &error,
                    &page,
                );
                self.update_manual = false;
                self.update_user_download = false;
                action
            }
            update::UpdateEvent::Downloaded(info, path) => {
                self.log.line(&format!(
                    "update downloaded: v{} at {}",
                    info.version,
                    path.display()
                ));
                self.tray.reset_tip();
                self.update_version = None;
                if let Some(ui) = self.update_ui.as_mut() {
                    ui.set(
                        "正在安装更新并重启…",
                        &format!("SnowTale v{}", info.version),
                        Some(100),
                    );
                }
                self.update_available = None;
                let page = self
                    .update_page_url
                    .take()
                    .unwrap_or_else(|| update::RELEASES_PAGE.to_string());

                match update::install::install(&path) {
                    Ok(target) => {
                        let args = self.restart_args();
                        match update::install::spawn_new(&target, &args) {
                            Ok(()) => {
                                self.log.line("update installed; restarting");
                                unsafe {
                                    PostQuitMessage(0);
                                }
                                None
                            }
                            Err(error) => {
                                self.log
                                    .line(&format!("update spawn failed: {error}"));
                                if let Some(ui) = self.update_ui.as_mut() {
                                    ui.hide();
                                }
                                match update::install::rollback(&target) {
                                    Ok(()) => Some(UpdateAction::Message(
                                        format!(
                                            "无法启动新版本，已回滚到当前版本。\n{error}"
                                        ),
                                        MB_OK | MB_ICONERROR,
                                    )),
                                    Err(rollback_error) => {
                                        self.log.line(&format!(
                                            "update rollback failed: {rollback_error}"
                                        ));
                                        Some(UpdateAction::MessageOpenPage(
                                            format!(
                                                "无法启动新版本，且回滚失败。\n请手动把\n{}\n改回\n{}\n\n要打开发布页吗？",
                                                target.old_path.display(),
                                                target.exe_path.display()
                                            ),
                                            MB_YESNO | MB_ICONERROR,
                                            page,
                                        ))
                                    }
                                }
                            }
                        }
                    }
                    Err(error) => {
                        self.log
                            .line(&format!("update install failed: {error}"));
                        if let Some(ui) = self.update_ui.as_mut() {
                            ui.hide();
                        }
                        Some(UpdateAction::MessageOpenPage(
                            format!(
                                "无法自动替换程序文件：\n{error}\n\n已下载到：\n{}\n\n要打开发布页吗？",
                                path.display()
                            ),
                            MB_YESNO | MB_ICONERROR,
                            page,
                        ))
                    }
                }
            }
        }
    }

    fn begin_download(&mut self, info: update::ReleaseInfo, user_initiated: bool) {
        if self.update_busy {
            return;
        }
        self.update_user_download = user_initiated;
        self.update_page_url = Some(info.page_url.clone());
        self.log
            .line(&format!("update download started: v{}", info.version));
        self.update_busy = true;
        self.update_progress = Some(0);
        self.update_version = Some(info.version.clone());
        self.tray.set_tip("正在下载更新 0%…");
        if let Some(ui) = self.update_ui.as_mut() {
            ui.show(
                "正在下载 SnowTale 更新",
                &format!("v{} · 0%", info.version),
                Some(0),
            );
        }
        update::start_download(self.surfaces[0].hwnd, info);
    }

    fn restart_args(&self) -> Vec<OsString> {
        let mut out = Vec::new();
        let mut skip_next = false;
        for arg in &self.original_args {
            if skip_next {
                skip_next = false;
                continue;
            }
            let text = arg.to_string_lossy();
            match text.as_ref() {
                "--after-update" | "--update-yes" | "--no-update" => {}
                #[cfg(debug_assertions)]
                "--update-api" => skip_next = true,
                _ => out.push(arg.clone()),
            }
        }
        out
    }

    fn shutdown(&mut self) {
        update::cancel();
        self.log.line("shutting down");
        config::save_stats(&self.saved_stats);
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
            } else if event == NIN_BALLOONUSERCLICK {
                if let Some(info) = with_app(|app| app.update_available.clone()).flatten() {
                    handle_update_action(hwnd, UpdateAction::Prompt(info));
                }
            }
            return LRESULT(0);
        }
        m if m == update::WM_UPDATE_EVENT => {
            if let Some(action) = with_app(|app| app.on_update_event()).flatten() {
                handle_update_action(hwnd, action);
            }
            return LRESULT(0);
        }
        WM_TIMER if _wparam.0 == TRAY_ANIM_TIMER_ID => {
            with_app(|app| {
                let _ = app.frame();
            });
            return LRESULT(0);
        }
        WM_HOTKEY => {
            PostQuitMessage(0);
            return LRESULT(0);
        }
        WM_POWERBROADCAST => {
            let event = _wparam.0 as u32;
            if event == PBT_APMSUSPEND {
                with_app(|app| app.paused_external = true);
            } else if event == PBT_APMRESUMEAUTOMATIC || event == PBT_APMRESUMESUSPEND {
                with_app(|app| app.paused_external = false);
            }
            return LRESULT(1);
        }
        WM_WTSSESSION_CHANGE => {
            let event = _wparam.0 as u32;
            if event == WTS_SESSION_LOCK {
                with_app(|app| app.screen_locked = true);
            } else if event == WTS_SESSION_UNLOCK {
                with_app(|app| app.screen_locked = false);
            }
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
        let panel_rect = HOOK_PANEL_RECT.lock().ok().and_then(|r| *r);
        match msg {
            WM_LBUTTONDOWN => {
                if let Some((l, t, r, b)) = panel_rect {
                    let x = info.pt.x;
                    let y = info.pt.y;
                    if x >= l && x <= r && y >= t && y <= b {
                        if let Ok(mut q) = HOOK_PANEL_EVENTS.lock() {
                            q.push((1, x, y));
                        }
                        HOOK_PANEL_ACTIVE.store(true, Ordering::SeqCst);
                        return LRESULT(1);
                    } else {
                        if let Ok(mut q) = HOOK_PANEL_EVENTS.lock() {
                            q.push((3, x, y));
                        }
                    }
                }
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
            WM_MOUSEMOVE => {
                if HOOK_PANEL_ACTIVE.load(Ordering::SeqCst) && panel_rect.is_some() {
                    if let Ok(mut q) = HOOK_PANEL_EVENTS.lock() {
                        q.push((0, info.pt.x, info.pt.y));
                    }
                }
            }
            WM_LBUTTONUP => {
                if HOOK_PANEL_ACTIVE.swap(false, Ordering::SeqCst) {
                    if let Ok(mut q) = HOOK_PANEL_EVENTS.lock() {
                        q.push((2, info.pt.x, info.pt.y));
                    }
                    return LRESULT(1);
                }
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

const RUN_KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const RUN_NAME: PCWSTR = w!("SnowTale");

fn autostart_enabled() -> bool {
    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, RUN_KEY, None, KEY_QUERY_VALUE, &mut hkey).0 != 0 {
            return false;
        }
        let mut ty = windows::Win32::System::Registry::REG_VALUE_TYPE(0);
        let mut len = 0u32;
        let ok = RegQueryValueExW(
            hkey,
            RUN_NAME,
            None,
            Some(&mut ty),
            None,
            Some(&mut len),
        )
        .0 == 0;
        let _ = RegCloseKey(hkey);
        ok && len > 0
    }
}

fn set_autostart(on: bool) {
    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            RUN_KEY,
            None,
            KEY_QUERY_VALUE | KEY_SET_VALUE,
            &mut hkey,
        )
        .0 != 0
        {
            return;
        }
        if on {
            let exe = config::exe_path_for_autostart();
            let quoted = format!("\"{}\"", exe.display());
            let wide: Vec<u16> = quoted.encode_utf16().chain(std::iter::once(0)).collect();
            let bytes = std::slice::from_raw_parts(
                wide.as_ptr() as *const u8,
                wide.len() * 2,
            );
            let _ = RegSetValueExW(hkey, RUN_NAME, None, REG_SZ, Some(bytes));
        } else {
            let _ = RegDeleteValueW(hkey, RUN_NAME);
        }
        let _ = RegCloseKey(hkey);
    }
}

unsafe fn add_check_item(menu: windows::Win32::UI::WindowsAndMessaging::HMENU, id: usize, checked: bool, text: PCWSTR) {
    let flags = MF_STRING | if checked { MF_CHECKED } else { MF_UNCHECKED };
    let _ = AppendMenuW(menu, flags, id, text);
}

unsafe fn build_tray_menu() -> windows::Win32::UI::WindowsAndMessaging::HMENU {
    let Ok(menu) = CreatePopupMenu() else {
        return windows::Win32::UI::WindowsAndMessaging::HMENU::default();
    };
    let (available, busy, progress, target_version, cfg, stats) = with_app(|app| {
        (
            app.update_available.clone(),
            app.update_busy,
            app.update_progress,
            app.update_version.clone(),
            app.config.clone(),
            app.saved_stats.clone(),
        )
    })
    .unwrap_or((
        None,
        false,
        None,
        None,
        Config::default(),
        DailyStats::default(),
    ));

    let version_label: Vec<u16> = format!(
        "SnowTale v{}   今日落雪 {} · 雪人 {} · 铲雪 {}",
        update::VERSION, stats.flakes_today, stats.snowmen_built, stats.plow_trips
    )
    .encode_utf16()
    .chain(std::iter::once(0))
    .collect();
    let _ = AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, PCWSTR(version_label.as_ptr()));
    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
    let _ = AppendMenuW(menu, MF_STRING, 1, w!("暂停 / 继续"));
    let _ = AppendMenuW(menu, MF_STRING, 5, w!("设置面板"));
    let _ = AppendMenuW(menu, MF_STRING, 10, w!("立即铲雪"));
    let _ = AppendMenuW(menu, MF_STRING, 11, w!("摇落积雪"));
    let _ = AppendMenuW(menu, MF_STRING, 12, w!("堆个雪人"));
    let _ = AppendMenuW(menu, MF_STRING, 13, w!("增加一棵圣诞树"));
    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
    add_check_item(menu, 20, cfg.snow_on_windows, w!("窗口顶部积雪"));
    add_check_item(menu, 21, cfg.auto_clear, w!("自动铲雪车"));
    add_check_item(menu, 22, cfg.snowballs_enabled, w!("雪球与雪人"));
    add_check_item(menu, 23, cfg.buddies_enabled, w!("桌面伙伴"));
    add_check_item(menu, 24, cfg.garlands_enabled, w!("圣诞彩灯"));
    add_check_item(menu, 25, cfg.trees_enabled, w!("圣诞树"));
    add_check_item(menu, 26, cfg.santa_enabled, w!("圣诞老人"));
    add_check_item(menu, 27, cfg.show_over_fullscreen, w!("全屏应用上方显示"));
    add_check_item(menu, 28, cfg.save_battery, w!("省电模式 (30fps)"));
    add_check_item(menu, 29, autostart_enabled(), w!("开机自启"));
    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
    let _ = AppendMenuW(menu, MF_STRING, 30, w!("打开设置文件夹"));
    if busy {
        let status = if let Some(p) = progress {
            match &target_version {
                Some(v) => format!("正在下载更新 v{v} · {p}%…"),
                None => format!("正在下载更新 {p}%…"),
            }
        } else {
            "正在检查更新…".to_string()
        };
        let label: Vec<u16> = status
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let _ = AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, PCWSTR(label.as_ptr()));
    } else {
        let _ = AppendMenuW(menu, MF_STRING, 3, w!("检查更新"));
        if let Some(info) = &available {
            let label: Vec<u16> = format!("下载并安装更新 v{}", info.version)
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            let _ = AppendMenuW(menu, MF_STRING, 4, PCWSTR(label.as_ptr()));
        }
    }
    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
    let _ = AppendMenuW(menu, MF_STRING, 2, w!("退出 SnowTale"));
    menu
}

unsafe fn show_tray_menu(hwnd: HWND) {
    if TRAY_MENU_OPEN.swap(true, Ordering::SeqCst) {
        return;
    }
    let menu = build_tray_menu();
    if menu.0.is_null() {
        TRAY_MENU_OPEN.store(false, Ordering::SeqCst);
        return;
    }
    let _ = SetForegroundWindow(hwnd);
    let _ = SetTimer(Some(hwnd), TRAY_ANIM_TIMER_ID, 15, None);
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
    let _ = KillTimer(Some(hwnd), TRAY_ANIM_TIMER_ID);
    let _ = DestroyMenu(menu);
    let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
    TRAY_MENU_OPEN.store(false, Ordering::SeqCst);
    handle_tray_command(hwnd, cmd.0 as usize);
}

unsafe fn handle_tray_command(hwnd: HWND, cmd: usize) {
    match cmd {

        1 => {
            with_app(|app| app.toggle_visible());
        }
        2 => unsafe { PostQuitMessage(0) },
        3 => {
            with_app(|app| app.start_update_check(true));
        }
        4 => {
            if let Some(info) = with_app(|app| app.update_available.clone()).flatten() {
                handle_update_action(hwnd, UpdateAction::Prompt(info));
            }
        }
        5 => {
            with_app(|app| {
                if let Some(s) = app.surfaces.first_mut() {
                    s.toggle_panel();
                }
            });
        }
        10 => {
            with_app(|app| {
                if let Some(s) = app.surfaces.first_mut() {
                    s.trigger_cleanup();
                }
            });
        }
        11 => {
            with_app(|app| {
                if let Some(s) = app.surfaces.first_mut() {
                    s.shake_all_snow();
                }
            });
        }
        12 => {
            with_app(|app| {
                if let Some(s) = app.surfaces.first_mut() {
                    s.spawn_snowman_now();
                }
            });
        }
        13 => {
            with_app(|app| {
                app.config.trees_enabled = true;
                app.apply_config();
                if let Some(s) = app.surfaces.first_mut() {
                    s.spawn_extra_tree();
                }
            });
        }
        20 => {
            with_app(|app| {
                app.config.snow_on_windows = !app.config.snow_on_windows;
                app.apply_config();
            });
        }
        21 => {
            with_app(|app| {
                app.config.auto_clear = !app.config.auto_clear;
                app.apply_config();
            });
        }
        22 => {
            with_app(|app| {
                app.config.snowballs_enabled = !app.config.snowballs_enabled;
                app.apply_config();
            });
        }
        23 => {
            with_app(|app| {
                app.config.buddies_enabled = !app.config.buddies_enabled;
                app.apply_config();
            });
        }
        24 => {
            with_app(|app| {
                app.config.garlands_enabled = !app.config.garlands_enabled;
                app.apply_config();
            });
        }
        25 => {
            with_app(|app| {
                app.config.trees_enabled = !app.config.trees_enabled;
                app.apply_config();
            });
        }
        26 => {
            with_app(|app| {
                app.config.santa_enabled = !app.config.santa_enabled;
                app.apply_config();
            });
        }
        27 => {
            with_app(|app| {
                app.config.show_over_fullscreen = !app.config.show_over_fullscreen;
                app.apply_config();
            });
        }
        28 => {
            with_app(|app| {
                app.config.save_battery = !app.config.save_battery;
                app.apply_config();
            });
        }
        29 => {
            set_autostart(!autostart_enabled());
        }
        30 => {
            open_folder(&config::app_data_dir());
        }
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
    let args = Args::parse();
    let log_enabled = cfg!(debug_assertions) || args.log;
    if args.version {
        let mut log = log::Log::new(log_enabled);
        log.line(&format!(
            "SnowTale for Windows version={}",
            env!("SNOWTALE_VERSION")
        ));
        return;
    }

    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }

    let wait = if args.after_update {
        Duration::from_secs(15)
    } else {
        Duration::ZERO
    };
    let Some(_instance) = single_instance::acquire(single_instance::APP_MUTEX, wait) else {
        if args.after_update {
            unsafe {
                let _ = MessageBoxW(
                    None,
                    w!("旧版 SnowTale 仍在运行，新版本已就位，将在下次启动时生效。"),
                    w!("SnowTale"),
                    MB_OK | MB_ICONERROR,
                );
            }
        }
        return;
    };

    let app = match App::new(args, log_enabled) {
        Ok(app) => app,
        Err(e) => {
            let mut log = log::Log::new(log_enabled);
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

#[cfg(test)]
mod review_tests {
    use super::*;

    #[test]
    fn reentrant_borrow_returns_none_instead_of_panicking() {
        let cell = RefCell::new(Some(1));
        let outer = with_borrow_mut(&cell, |value| {
            *value += 1;
            let inner = with_borrow_mut(&cell, |value| *value += 1);
            assert!(inner.is_none(), "re-entrant borrow must be refused");
            *value
        });
        assert_eq!(outer, Some(2));
        assert_eq!(*cell.borrow(), Some(2));
    }

    #[test]
    fn user_initiated_failure_alerts_with_release_page() {
        let action = failure_action(false, true, "boom", "https://example.invalid/releases")
            .expect("user-initiated failure must alert");
        match action {
            UpdateAction::MessageOpenPage(text, _, page) => {
                assert!(text.contains("boom"));
                assert_eq!(page, "https://example.invalid/releases");
            }
            _ => panic!("wrong action"),
        }
    }

    #[test]
    fn background_failure_is_silent() {
        assert!(failure_action(false, false, "boom", "https://example.invalid").is_none());
    }
}
