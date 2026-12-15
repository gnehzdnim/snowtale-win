//! System tray icon: generated snowflake icon + show/hide + quit.

use std::mem::size_of;

use windows::core::{BOOL, Result};
use windows::Win32::Graphics::Gdi::{
    CreateBitmap, CreateDIBSection, DeleteObject, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS,
    HBITMAP, HGDIOBJ,
};
use windows::Win32::Graphics::Gdi::BI_RGB;
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO, NIM_ADD, NIM_DELETE,
    NIM_MODIFY, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateIconIndirect, DestroyIcon, HICON, ICONINFO, IDI_APPLICATION, LoadIconW, WM_APP,
};

pub const TRAY_CALLBACK: u32 = WM_APP + 1;

fn tip_text() -> String {
    format!("SnowTale v{} — 暂停/继续、退出", env!("SNOWTALE_VERSION"))
}

pub struct Tray {
    hwnd: windows::Win32::Foundation::HWND,
    icon: HICON,
    owned: bool,
    added: bool,
}

impl Tray {
    pub fn new(hwnd: windows::Win32::Foundation::HWND, resource_icon: HICON) -> Self {
        let (icon, owned) = if resource_icon.0.is_null() {
            match unsafe { make_snowflake_icon(32) } {
                Ok(icon) => (icon, true),
                Err(_) => (
                    unsafe { LoadIconW(None, IDI_APPLICATION).unwrap_or_default() },
                    false,
                ),
            }
        } else {
            (resource_icon, false)
        };
        let mut data = NOTIFYICONDATAW::default();
        data.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
        data.hWnd = hwnd;
        data.uID = 1;
        data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        data.uCallbackMessage = TRAY_CALLBACK;
        data.hIcon = icon;
        copy_wide(&mut data.szTip, &tip_text());
        let added = unsafe { Shell_NotifyIconW(NIM_ADD, &data).as_bool() };
        Self {
            hwnd,
            icon,
            owned,
            added,
        }
    }

    /// Replace the hover tooltip (used for download progress).
    pub fn set_tip(&self, text: &str) {
        if !self.added {
            return;
        }
        let mut data = self.base_data();
        data.uFlags = NIF_TIP;
        copy_wide(&mut data.szTip, text);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &data);
        }
    }

    pub fn reset_tip(&self) {
        self.set_tip(&tip_text());
    }

    /// Show a balloon notification from the tray icon.
    pub fn show_balloon(&self, title: &str, text: &str) {
        if !self.added {
            return;
        }
        let mut data = self.base_data();
        data.uFlags = NIF_INFO;
        data.dwInfoFlags = NIIF_INFO;
        copy_wide(&mut data.szInfoTitle, title);
        copy_wide(&mut data.szInfo, text);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &data);
        }
    }

    fn base_data(&self) -> NOTIFYICONDATAW {
        let mut data = NOTIFYICONDATAW::default();
        data.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
        data.hWnd = self.hwnd;
        data.uID = 1;
        data
    }

    pub fn remove(&mut self) {
        if self.added {
            let mut data = NOTIFYICONDATAW::default();
            data.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
            data.hWnd = self.hwnd;
            data.uID = 1;
            unsafe {
                let _ = Shell_NotifyIconW(NIM_DELETE, &data);
            }
            self.added = false;
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        self.remove();
        if self.owned {
            unsafe {
                let _ = DestroyIcon(self.icon);
            }
        }
    }
}

/// Copy a UTF-16 string into a fixed-size NOTIFYICONDATAW field, NUL-terminated.
fn copy_wide(dst: &mut [u16], src: &str) {
    let mut i = 0;
    for unit in src.encode_utf16() {
        if i + 1 >= dst.len() {
            break;
        }
        dst[i] = unit;
        i += 1;
    }
    dst[i] = 0;
}

/// Draw a simple six-armed snowflake into a 32bpp icon.
unsafe fn make_snowflake_icon(size: u32) -> Result<HICON> {
    let mut bmi = BITMAPINFO::default();
    bmi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    bmi.bmiHeader.biWidth = size as i32;
    bmi.bmiHeader.biHeight = -(size as i32); // top-down
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    bmi.bmiHeader.biCompression = BI_RGB.0;

    let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
    let color = CreateDIBSection(None, &bmi, DIB_RGB_COLORS, &mut bits, None, 0)?;
    if bits.is_null() {
        let _ = DeleteObject(HGDIOBJ(color.0));
        return Err(windows::core::Error::from_thread());
    }

    let s = size as f32;
    let c = (s - 1.0) * 0.5;
    let arm_len = s * 0.42;
    let arm_w = (s * 0.045).max(1.0);
    let core_r = s * 0.12;
    let pixels = std::slice::from_raw_parts_mut(bits as *mut u8, (size * size * 4) as usize);

    for y in 0..size {
        for x in 0..size {
            let px = x as f32 - c;
            let py = y as f32 - c;
            let mut cover: f32 = 0.0;

            // Six arms.
            for k in 0..6 {
                let ang = k as f32 * std::f32::consts::FRAC_PI_3 + std::f32::consts::FRAC_PI_2;
                let (ca, sa) = (ang.cos(), ang.sin());
                let t = (px * ca + py * sa).clamp(0.0, arm_len);
                let dx = px - ca * t;
                let dy = py - sa * t;
                let d = (dx * dx + dy * dy).sqrt();
                cover = cover.max(((arm_w + 0.7 - d) / 1.4).clamp(0.0, 1.0));
            }
            // Center hub.
            let d = (px * px + py * py).sqrt();
            cover = cover.max(((core_r + 0.7 - d) / 1.4).clamp(0.0, 1.0));

            if cover <= 0.0 {
                continue;
            }
            let a = (cover * 255.0) as u8;
            let i = ((y * size + x) * 4) as usize;
            pixels[i] = 255; // B (slightly icy white)
            pixels[i + 1] = 245; // G
            pixels[i + 2] = 235; // R
            pixels[i + 3] = a; // A
        }
    }

    // 1bpp AND mask (all zero = use the alpha channel).
    let stride = ((size as usize + 15) / 16) * 2;
    let mask_bits = vec![0u8; stride * size as usize];
    let mask: HBITMAP = CreateBitmap(
        size as i32,
        size as i32,
        1,
        1,
        Some(mask_bits.as_ptr() as *const core::ffi::c_void),
    );

    let info = ICONINFO {
        fIcon: BOOL(1),
        xHotspot: 0,
        yHotspot: 0,
        hbmMask: mask,
        hbmColor: color,
    };
    let icon = CreateIconIndirect(&info)?;

    let _ = DeleteObject(HGDIOBJ(color.0));
    let _ = DeleteObject(HGDIOBJ(mask.0));

    Ok(icon)
}
