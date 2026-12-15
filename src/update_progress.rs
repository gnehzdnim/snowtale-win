//! Small always-on-top progress card shown while a self-update downloads.

use std::cell::RefCell;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontW, CreateSolidBrush, DeleteObject, DrawTextW, EndPaint, FillRect,
    GetStockObject, InvalidateRect, SelectObject, SetBkMode, SetTextColor, CLEARTYPE_QUALITY,
    CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_GUI_FONT, DT_END_ELLIPSIS, DT_LEFT,
    DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, FW_SEMIBOLD, HFONT, HGDIOBJ, OUT_DEFAULT_PRECIS,
    PAINTSTRUCT, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect, GetSystemMetrics, LoadCursorW,
    RegisterClassW, SetWindowPos, ShowWindow, CS_HREDRAW, CS_VREDRAW, HWND_TOPMOST, IDC_ARROW,
    SM_CXSCREEN, SM_CYSCREEN, SPI_GETWORKAREA, SWP_NOACTIVATE, SWP_SHOWWINDOW, SW_HIDE,
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW, WNDCLASSW, WM_ERASEBKGND,
    WM_NCHITTEST, WM_PAINT, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

const CLASS_NAME: PCWSTR = w!("SnowTaleUpdateProgress");

struct State {
    title: String,
    detail: String,
    percent: Option<u32>,
}

thread_local! {
    static STATE: RefCell<State> = const {
        RefCell::new(State {
            title: String::new(),
            detail: String::new(),
            percent: None,
        })
    };
}

/// Progress card for update downloads. Owned by the UI thread; drops destroys
/// the native window.
pub struct ProgressWindow {
    hwnd: HWND,
    visible: bool,
}

impl ProgressWindow {
    pub fn new() -> Option<Self> {
        unsafe {
            let hinstance: HINSTANCE = GetModuleHandleW(None).ok()?.into();
            let wc = WNDCLASSW {
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(progress_wndproc),
                hInstance: hinstance,
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                lpszClassName: CLASS_NAME,
                ..Default::default()
            };
            let _ = RegisterClassW(&wc);
            let hwnd = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                CLASS_NAME,
                w!("SnowTale 更新"),
                WS_POPUP,
                0,
                0,
                360,
                108,
                None,
                None,
                Some(hinstance),
                None,
            )
            .ok()?;
            Some(Self {
                hwnd,
                visible: false,
            })
        }
    }

    /// Update the text/bar and make sure the card is on screen (topmost,
    /// centered on the primary work area the first time it is shown).
    pub fn show(&mut self, title: &str, detail: &str, percent: Option<u32>) {
        set_state(title, detail, percent);
        unsafe {
            if !self.visible {
                let dpi = GetDpiForWindow(self.hwnd).max(96);
                let scale = dpi as f32 / 96.0;
                let w = (360.0 * scale).round() as i32;
                let h = (108.0 * scale).round() as i32;
                let mut work = RECT::default();
                let ok = SystemParametersInfoW(
                    SPI_GETWORKAREA,
                    0,
                    Some(&mut work as *mut _ as *mut _),
                    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
                )
                .is_ok();
                if !ok || work.right <= work.left || work.bottom <= work.top {
                    work = RECT {
                        left: 0,
                        top: 0,
                        right: GetSystemMetrics(SM_CXSCREEN),
                        bottom: GetSystemMetrics(SM_CYSCREEN),
                    };
                }
                let x = work.left + ((work.right - work.left) - w) / 2;
                let y = work.top + ((work.bottom - work.top) - h) / 2;
                let _ = SetWindowPos(
                    self.hwnd,
                    Some(HWND_TOPMOST),
                    x,
                    y,
                    w,
                    h,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
                self.visible = true;
            }
            let _ = InvalidateRect(Some(self.hwnd), None, false);
        }
    }

    /// Update the card without changing its position or visibility.
    pub fn set(&mut self, title: &str, detail: &str, percent: Option<u32>) {
        set_state(title, detail, percent);
        if self.visible {
            unsafe {
                let _ = InvalidateRect(Some(self.hwnd), None, false);
            }
        }
    }

    pub fn hide(&mut self) {
        if self.visible {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
            self.visible = false;
        }
    }
}

impl Drop for ProgressWindow {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

fn set_state(title: &str, detail: &str, percent: Option<u32>) {
    let percent = percent.map(|p| p.min(100));
    STATE.with(|cell| {
        if let Ok(mut state) = cell.try_borrow_mut() {
            state.title.clear();
            state.title.push_str(title);
            state.detail.clear();
            state.detail.push_str(detail);
            state.percent = percent;
        }
    });
}

fn rgb(r: u32, g: u32, b: u32) -> COLORREF {
    COLORREF(r | (g << 8) | (b << 16))
}

unsafe extern "system" fn progress_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_NCHITTEST => return LRESULT(-1), // HTTRANSPARENT: let clicks pass through
        WM_ERASEBKGND => return LRESULT(1),
        WM_PAINT => {
            paint(hwnd);
            return LRESULT(0);
        }
        _ => {}
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

unsafe fn paint(hwnd: HWND) {
    let mut ps = PAINTSTRUCT::default();
    let hdc = BeginPaint(hwnd, &mut ps);
    let mut rc = RECT::default();
    let _ = GetClientRect(hwnd, &mut rc);
    let w = rc.right - rc.left;
    let h = rc.bottom - rc.top;
    let dpi = GetDpiForWindow(hwnd).max(96);
    let scale = dpi as f32 / 96.0;
    let px = |v: f32| (v * scale).round() as i32;

    let bg = CreateSolidBrush(rgb(248, 250, 252));
    let border = CreateSolidBrush(rgb(203, 213, 225));
    let track = CreateSolidBrush(rgb(226, 232, 240));
    let fill = CreateSolidBrush(rgb(214, 54, 62));

    let _ = FillRect(hdc, &rc, bg);
    let edge = px(1.0).max(1);
    let strips = [
        RECT {
            left: 0,
            top: 0,
            right: w,
            bottom: edge,
        },
        RECT {
            left: 0,
            top: h - edge,
            right: w,
            bottom: h,
        },
        RECT {
            left: 0,
            top: 0,
            right: edge,
            bottom: h,
        },
        RECT {
            left: w - edge,
            top: 0,
            right: w,
            bottom: h,
        },
    ];
    for strip in strips {
        let _ = FillRect(hdc, &strip, border);
    }

    let (title, detail, percent) = STATE.with(|cell| {
        let state = cell.borrow();
        (state.title.clone(), state.detail.clone(), state.percent)
    });

    let title_font = CreateFontW(
        -px(16.0),
        0,
        0,
        0,
        FW_SEMIBOLD.0 as i32,
        0,
        0,
        0,
        DEFAULT_CHARSET,
        OUT_DEFAULT_PRECIS,
        CLIP_DEFAULT_PRECIS,
        CLEARTYPE_QUALITY,
        0,
        w!("Microsoft YaHei UI"),
    );
    let detail_font = CreateFontW(
        -px(13.0),
        0,
        0,
        0,
        400,
        0,
        0,
        0,
        DEFAULT_CHARSET,
        OUT_DEFAULT_PRECIS,
        CLIP_DEFAULT_PRECIS,
        CLEARTYPE_QUALITY,
        0,
        w!("Microsoft YaHei UI"),
    );

    let _ = SetBkMode(hdc, TRANSPARENT);
    let flags = DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS;
    let pad = px(22.0);

    let old_title = font_select(hdc, &title_font);
    let _ = SetTextColor(hdc, rgb(15, 23, 42));
    let mut title_rc = RECT {
        left: pad,
        top: px(14.0),
        right: w - pad,
        bottom: px(42.0),
    };
    let mut title_wide: Vec<u16> = title.encode_utf16().collect();
    let _ = DrawTextW(hdc, &mut title_wide, &mut title_rc, flags);

    let old_detail = font_select(hdc, &detail_font);
    let _ = SetTextColor(hdc, rgb(71, 85, 105));
    let mut detail_rc = RECT {
        left: pad,
        top: px(42.0),
        right: w - pad,
        bottom: px(64.0),
    };
    let mut detail_wide: Vec<u16> = detail.encode_utf16().collect();
    let _ = DrawTextW(hdc, &mut detail_wide, &mut detail_rc, flags);

    let bar_top = px(78.0);
    let bar_h = px(8.0).max(2);
    let track_rc = RECT {
        left: pad,
        top: bar_top,
        right: w - pad,
        bottom: bar_top + bar_h,
    };
    let _ = FillRect(hdc, &track_rc, track);
    let pct = percent.unwrap_or(0);
    if pct > 0 {
        let inner_w = (w - 2 * pad).max(1);
        let fill_w = ((inner_w as i64 * pct as i64) / 100) as i32;
        if fill_w > 0 {
            let fill_rc = RECT {
                left: pad,
                top: bar_top,
                right: pad + fill_w,
                bottom: bar_top + bar_h,
            };
            let _ = FillRect(hdc, &fill_rc, fill);
        }
    }

    let _ = SelectObject(hdc, old_title);
    let _ = SelectObject(hdc, old_detail);
    delete_font(title_font);
    delete_font(detail_font);
    for brush in [bg, border, track, fill] {
        let _ = DeleteObject(HGDIOBJ(brush.0));
    }
    let _ = EndPaint(hwnd, &ps);
}

unsafe fn font_select(hdc: windows::Win32::Graphics::Gdi::HDC, font: &HFONT) -> HGDIOBJ {
    if !font.0.is_null() {
        SelectObject(hdc, HGDIOBJ(font.0))
    } else {
        SelectObject(hdc, GetStockObject(DEFAULT_GUI_FONT))
    }
}

unsafe fn delete_font(font: HFONT) {
    if !font.0.is_null() {
        let _ = DeleteObject(HGDIOBJ(font.0));
    }
}
