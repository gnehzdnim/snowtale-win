//! Top-level window tracking: real window bounds, z-order, and the snow piles
//! that accumulate on each window's top edge.
//!
//! Coordinates here are local to the overlay surface (0..width, 0..height).

use std::collections::HashMap;
use std::time::{Duration, Instant};

use windows::core::BOOL;
use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{
    DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetForegroundWindow, GetWindowLongPtrW, GetWindowRect,
    GetWindowThreadProcessId, IsIconic, IsWindowVisible, IsZoomed, GWL_EXSTYLE,
    WS_EX_TOOLWINDOW,
};

use crate::snow::Rng;

pub const COL_W: f32 = 6.0;
/// Sentinel window index for the ground (bottom edge / taskbar top).
pub const GROUND_INDEX: usize = usize::MAX;
const TAPER_PX: f32 = 26.0;
const POLL_INTERVAL: Duration = Duration::from_millis(45);
const SHAKE_SPEED: f32 = 340.0;

#[derive(Clone, Copy)]
pub struct Landing {
    pub window: usize,
    pub x: f32,
    pub amount: f32,
}

/// Identifies which snow surface something rests on.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Host {
    Ground,
    Window(isize),
}

pub struct PollResult {
    pub clumps: Vec<Clump>,
    /// HWNDs whose piles were shaken/dropped this poll (balls on them fall).
    pub shaken: Vec<isize>,
}

pub struct Clump {
    pub x: f32,
    pub y: f32,
    pub vx: f32,
    pub vy: f32,
    pub r: f32,
    pub alive: bool,
}

pub struct Pile {
    pub min_x: f32,
    pub top_y: f32,
    pub width: f32,
    pub max_h: f32,
    pub heights: Vec<f32>,
    pub caps: Vec<f32>,
    pub visible: Vec<bool>,
}

impl Pile {
    pub(crate) fn new(min_x: f32, top_y: f32, width: f32, max_h: f32) -> Self {
        let n = ((width / COL_W).ceil() as usize).max(1);
        Self {
            min_x,
            top_y,
            width,
            max_h,
            heights: vec![0.0; n],
            caps: Self::caps_for(n, max_h),
            visible: vec![true; n],
        }
    }

    fn caps_for(n: usize, max_h: f32) -> Vec<f32> {
        (0..n)
            .map(|i| {
                let d = (i.min(n - 1 - i) as f32) * COL_W;
                let t = (d / TAPER_PX).min(1.0);
                max_h * (t * t * (3.0 - 2.0 * t))
            })
            .collect()
    }

    pub fn height_at(&self, x: f32) -> f32 {
        if self.heights.is_empty() {
            return 0.0;
        }
        let col = (((x - self.min_x) / COL_W) as isize).clamp(0, self.heights.len() as isize - 1);
        self.heights[col as usize]
    }

    pub(crate) fn column_of(&self, x: f32) -> Option<usize> {
        if x < self.min_x || x >= self.min_x + self.width {
            return None;
        }
        let col = (((x - self.min_x) / COL_W) as isize).clamp(0, self.heights.len() as isize - 1);
        Some(col as usize)
    }

    fn add(&mut self, x: f32, amount: f32) {
        let Some(col) = self.column_of(x) else {
            return;
        };
        let n = self.heights.len();
        for (offset, weight) in [(-1isize, 0.3f32), (0, 1.0), (1, 0.3)] {
            let c = col as isize + offset;
            if c < 0 || c >= n as isize {
                continue;
            }
            let c = c as usize;
            self.heights[c] = (self.heights[c] + amount * weight).min(self.caps[c]);
        }
    }

    fn resize(&mut self, min_x: f32, top_y: f32, width: f32) {
        let new_n = ((width / COL_W).ceil() as usize).max(1);
        if new_n != self.heights.len() {
            let old_n = self.heights.len().max(1) as f32;
            let mut heights = vec![0.0f32; new_n];
            let mut visible = vec![true; new_n];
            for i in 0..new_n {
                let src = ((i as f32 / new_n as f32) * old_n) as usize;
                let src = src.min(self.heights.len().saturating_sub(1));
                if self.heights.len() == new_n {
                    heights[i] = self.heights[i];
                    visible[i] = self.visible[i];
                } else if self.heights.len() > src {
                    heights[i] = self.heights[src];
                }
            }
            self.heights = heights;
            self.visible = visible;
            self.caps = Self::caps_for(new_n, self.max_h);
        }
        self.min_x = min_x;
        self.top_y = top_y;
        self.width = width;
    }

    fn shake(&mut self, rng: &mut Rng, vx: f32, vy: f32, out: &mut Vec<Clump>) {
        let mut mass = 0.0f32;
        for (i, h) in self.heights.iter_mut().enumerate() {
            if *h <= 0.3 {
                *h = 0.0;
                continue;
            }
            let clumps = ((*h / 2.2).ceil() as usize).min(4);
            for _ in 0..clumps {
                out.push(Clump {
                    x: self.min_x + i as f32 * COL_W + rng.unit() * COL_W,
                    y: self.top_y - *h + rng.unit() * 2.0,
                    vx: vx * 0.7 + rng.range(-90.0, 90.0),
                    vy: vy.max(0.0) * 0.25 + rng.range(10.0, 110.0),
                    r: rng.range(0.8, 2.4),
                    alive: true,
                });
            }
            mass += *h;
            *h = 0.0;
        }
        let _ = mass;
    }
}

pub struct TrackedWindow {
    pub hwnd: HWND,
    pub rect: RECT,
    pub z: usize,
    pub collect: bool,
    pub pile: Option<Pile>,
}

pub struct WindowTracker {
    pub windows: Vec<TrackedWindow>,
    ground: Pile,
    last_poll: Instant,
    rng: Rng,
    max_h: f32,
    origin: (i32, i32),
    size: (i32, i32),
}

impl WindowTracker {
    pub fn new(max_h: f32) -> Self {
        Self {
            windows: Vec::new(),
            ground: Pile::new(0.0, 1080.0, 1920.0, max_h * 1.4),
            last_poll: Instant::now(),
            rng: Rng::new(0xC0FFEE),
            max_h,
            origin: (0, 0),
            size: (0, 0),
        }
    }

    pub fn ground(&self) -> &Pile {
        &self.ground
    }

    pub fn poll(
        &mut self,
        origin: (i32, i32),
        size: (i32, i32),
        now: Instant,
    ) -> PollResult {
        // While the user drags something, follow the foreground window every
        // frame (one DWM query); everything else polls at ~20 Hz.
        let dragging = unsafe {
            windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(
                windows::Win32::UI::Input::KeyboardAndMouse::VK_LBUTTON.0 as i32,
            )
        } < 0;
        if dragging {
            let dt = now.duration_since(self.last_poll).as_secs_f32().max(0.001);
            let fg = unsafe { GetForegroundWindow() };
            if !fg.0.is_null() {
                let mut clumps = Vec::new();
                let mut shaken = Vec::new();
                if self.update_one(fg, dt, &mut clumps, &mut shaken) {
                    self.last_poll = now;
                    return PollResult { clumps, shaken };
                }
            }
            if now.duration_since(self.last_poll) < Duration::from_millis(100) {
                return PollResult {
                    clumps: Vec::new(),
                    shaken: Vec::new(),
                };
            }
        } else if now.duration_since(self.last_poll) < POLL_INTERVAL {
            return PollResult {
                clumps: Vec::new(),
                shaken: Vec::new(),
            };
        }
        let dt = now.duration_since(self.last_poll).as_secs_f32().max(0.001);
        self.last_poll = now;
        self.origin = origin;
        self.size = size;
        self.ground
            .resize(0.0, size.1 as f32, size.0 as f32);

        let mut ctx = EnumCtx {
            pid: std::process::id(),
            origin,
            size,
            out: Vec::new(),
        };
        unsafe {
            let _ = EnumWindows(Some(enum_proc), LPARAM(&mut ctx as *mut _ as isize));
        }

        let mut old: HashMap<isize, (RECT, Option<Pile>)> = self
            .windows
            .drain(..)
            .map(|w| (w.hwnd.0 as isize, (w.rect, w.pile)))
            .collect();

        let mut clumps = Vec::new();
        let mut shaken = Vec::new();
        let mut windows = Vec::with_capacity(ctx.out.len());
        for (z, raw) in ctx.out.into_iter().enumerate() {
            let width = (raw.rect.right - raw.rect.left) as f32;
            let mut pile = None;
            let previous = old.remove(&(raw.hwnd.0 as isize));
            if raw.collect {
                match previous {
                    Some((old_rect, Some(mut p))) => {
                        let dx = (raw.rect.left - old_rect.left) as f32;
                        let dy = (raw.rect.top - old_rect.top) as f32;
                        let vx = dx / dt;
                        let vy = dy / dt;
                        p.resize(
                            raw.rect.left as f32,
                            raw.rect.top as f32,
                            width,
                        );
                        if vx.abs() + vy.abs() > SHAKE_SPEED {
                            p.shake(&mut self.rng, vx, vy, &mut clumps);
                            shaken.push(raw.hwnd.0 as isize);
                        }
                        pile = Some(p);
                    }
                    _ => {
                        pile = Some(Pile::new(
                            raw.rect.left as f32,
                            raw.rect.top as f32,
                            width,
                            self.max_h,
                        ));
                    }
                }
            } else if let Some((_, Some(mut p))) = previous {
                // Window stopped collecting snow (e.g. maximized): shake it off.
                p.shake(&mut self.rng, 0.0, 60.0, &mut clumps);
                shaken.push(raw.hwnd.0 as isize);
            }
            windows.push(TrackedWindow {
                hwnd: raw.hwnd,
                rect: raw.rect,
                z,
                collect: raw.collect,
                pile,
            });
        }

        // Windows that disappeared drop their snow.
        for (hwnd, (_, pile)) in old.drain() {
            if let Some(mut p) = pile {
                p.shake(&mut self.rng, 0.0, 40.0, &mut clumps);
                shaken.push(hwnd);
            }
        }

        compute_visibility(&mut windows, self.size);
        self.windows = windows;
        PollResult { clumps, shaken }
    }

    /// Cheap per-frame refresh of a single (dragged) window.
    fn update_one(
        &mut self,
        hwnd: HWND,
        dt: f32,
        clumps: &mut Vec<Clump>,
        shaken: &mut Vec<isize>,
    ) -> bool {
        let Some(i) = self.windows.iter().position(|w| w.hwnd == hwnd) else {
            return false;
        };
        let Some(mut rect) = window_frame(hwnd) else {
            return false;
        };
        rect.left -= self.origin.0;
        rect.top -= self.origin.1;
        rect.right -= self.origin.0;
        rect.bottom -= self.origin.1;

        let old = self.windows[i].rect;
        self.windows[i].rect = rect;
        let width = (rect.right - rect.left) as f32;
        if let Some(p) = &mut self.windows[i].pile {
            let vx = (rect.left - old.left) as f32 / dt;
            let vy = (rect.top - old.top) as f32 / dt;
            p.resize(rect.left as f32, rect.top as f32, width);
            if vx.abs() + vy.abs() > SHAKE_SPEED {
                p.shake(&mut self.rng, vx, vy, clumps);
                shaken.push(hwnd.0 as isize);
            }
        }
        true
    }

    pub fn land(&mut self, idx: usize, x: f32, amount: f32) {
        if idx == GROUND_INDEX {
            self.ground.add(x, amount);
            return;
        }
        if let Some(w) = self.windows.get_mut(idx) {
            if let Some(p) = &mut w.pile {
                p.add(x, amount);
            }
        }
    }

    /// Next snow surface below (or at) `y` at column `x`.
    pub fn surface_at(&self, x: f32, y: f32) -> Option<(usize, f32)> {
        let mut best: Option<(usize, f32)> = None;
        for (i, w) in self.windows.iter().enumerate() {
            let Some(p) = &w.pile else { continue };
            let Some(col) = p.column_of(x) else { continue };
            if !p.visible.get(col).copied().unwrap_or(true) {
                continue;
            }
            let top = p.top_y - p.heights[col];
            if top >= y - 1.0 && best.map_or(true, |(_, bt)| top < bt) {
                best = Some((i, top));
            }
        }
        if let Some(col) = self.ground.column_of(x) {
            let top = self.ground.top_y - self.ground.heights[col];
            if top >= y - 1.0 && best.map_or(true, |(_, bt)| top < bt) {
                best = Some((GROUND_INDEX, top));
            }
        }
        best
    }

    /// Ground surface only (for near-layer flakes that ignore windows).
    pub fn ground_at(&self, x: f32, y: f32) -> Option<f32> {
        let col = self.ground.column_of(x)?;
        let top = self.ground.top_y - self.ground.heights[col];
        (top >= y - 1.0).then_some(top)
    }

    pub fn host_for_index(&self, idx: usize) -> Host {
        if idx == GROUND_INDEX {
            Host::Ground
        } else {
            Host::Window(self.windows[idx].hwnd.0 as isize)
        }
    }

    /// Front-most tracked window containing a point (local coordinates).
    pub fn window_at(&self, x: f32, y: f32) -> Option<usize> {
        self.windows.iter().position(|w| {
            x >= w.rect.left as f32
                && x < w.rect.right as f32
                && y >= w.rect.top as f32
                && y < w.rect.bottom as f32
        })
    }

    pub fn pile(&self, host: Host) -> Option<&Pile> {
        match host {
            Host::Ground => Some(&self.ground),
            Host::Window(h) => self
                .windows
                .iter()
                .find(|w| w.hwnd.0 as isize == h)
                .and_then(|w| w.pile.as_ref()),
        }
    }

    pub fn pile_mut(&mut self, host: Host) -> Option<&mut Pile> {
        match host {
            Host::Ground => Some(&mut self.ground),
            Host::Window(h) => self
                .windows
                .iter_mut()
                .find(|w| w.hwnd.0 as isize == h)
                .and_then(|w| w.pile.as_mut()),
        }
    }

    /// Surface under the mouse's snow band (front-most first, then ground).
    /// The window band reaches ~34px below the top edge so the whole title bar
    /// counts, and stops at a window's body so piles behind it are not picked.
    pub fn hover_surface(&self, x: f32, y: f32) -> Option<(usize, f32)> {
        for (i, w) in self.windows.iter().enumerate() {
            if let Some(p) = &w.pile {
                if let Some(col) = p.column_of(x) {
                    if p.visible.get(col).copied().unwrap_or(true) {
                        let top = p.top_y - p.heights[col];
                        if y >= top - 24.0 && y <= p.top_y + 34.0 {
                            return Some((i, top));
                        }
                    }
                }
            }
            let inside = x >= w.rect.left as f32
                && x < w.rect.right as f32
                && y >= w.rect.top as f32
                && y < w.rect.bottom as f32;
            if inside {
                return None;
            }
        }
        let col = self.ground.column_of(x)?;
        let top = self.ground.top_y - self.ground.heights[col];
        (y >= top - 24.0 && y <= self.ground.top_y + 8.0).then_some((GROUND_INDEX, top))
    }

    /// Remove snow along a ball's path; returns the total height collected.
    pub fn consume(&mut self, host: Host, x0: f32, x1: f32, frac: f32) -> f32 {
        let Some(p) = self.pile_mut(host) else {
            return 0.0;
        };
        let start = x0.max(p.min_x);
        let end = x1.min(p.min_x + p.width);
        if end <= start {
            return 0.0;
        }
        let c0 = ((start - p.min_x) / COL_W) as usize;
        let c1 = (((end - p.min_x) / COL_W) as usize).min(p.heights.len().saturating_sub(1));
        let mut collected = 0.0;
        for c in c0..=c1 {
            if !p.visible.get(c).copied().unwrap_or(true) {
                continue;
            }
            let take = p.heights[c] * frac;
            p.heights[c] -= take;
            collected += take;
        }
        collected
    }

    pub fn snow_mass(&self) -> f32 {
        let ground: f32 = self.ground.heights.iter().sum();
        ground
            + self
                .windows
                .iter()
                .filter_map(|w| w.pile.as_ref())
                .flat_map(|p| p.heights.iter())
                .sum::<f32>()
    }
}

fn compute_visibility(windows: &mut [TrackedWindow], size: (i32, i32)) {
    for i in 0..windows.len() {
        let front: Vec<RECT> = windows[..i].iter().map(|w| w.rect).collect();
        let (min_x, top_y, n) = match &windows[i].pile {
            Some(p) => (p.min_x, p.top_y, p.heights.len()),
            None => continue,
        };
        let mut mask = vec![true; n];
        for (c, vis) in mask.iter_mut().enumerate() {
            let x = min_x + c as f32 * COL_W + COL_W * 0.5;
            let y = top_y - 1.0;
            if x < 0.0 || y < 0.0 || x > size.0 as f32 || y > size.1 as f32 {
                *vis = false;
                continue;
            }
            for r in &front {
                if x >= r.left as f32
                    && x < r.right as f32
                    && y >= r.top as f32
                    && y < r.bottom as f32
                {
                    *vis = false;
                    break;
                }
            }
        }
        if let Some(p) = &mut windows[i].pile {
            p.visible = mask;
        }
    }
}

/// Real visible frame without the drop shadow (falls back to the outer rect).
fn window_frame(hwnd: HWND) -> Option<RECT> {
    let mut rect = RECT::default();
    let ok = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut rect as *mut RECT as *mut _,
            std::mem::size_of::<RECT>() as u32,
        )
        .is_ok()
    };
    if ok {
        return Some(rect);
    }
    let mut fallback = RECT::default();
    unsafe { GetWindowRect(hwnd, &mut fallback).ok()? };
    Some(fallback)
}

struct RawWin {
    hwnd: HWND,
    rect: RECT,
    collect: bool,
}

struct EnumCtx {
    pid: u32,
    origin: (i32, i32),
    size: (i32, i32),
    out: Vec<RawWin>,
}

unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let ctx = &mut *(lparam.0 as *mut EnumCtx);

    let mut pid = 0u32;
    let _ = GetWindowThreadProcessId(hwnd, Some(&mut pid));
    if pid == ctx.pid {
        return BOOL(1);
    }
    if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
        return BOOL(1);
    }
    let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
    if ex & (WS_EX_TOOLWINDOW.0 as u32) != 0 {
        return BOOL(1);
    }
    let mut cloaked = 0u32;
    let _ = DwmGetWindowAttribute(
        hwnd,
        DWMWA_CLOAKED,
        &mut cloaked as *mut u32 as *mut _,
        std::mem::size_of::<u32>() as u32,
    );
    if cloaked != 0 {
        return BOOL(1);
    }

    let Some(rect) = window_frame(hwnd) else {
        return BOOL(1);
    };
    let w = rect.right - rect.left;
    let h = rect.bottom - rect.top;
    if w < 60 || h < 40 {
        return BOOL(1);
    }

    let mut class_buf = [0u16; 64];
    let len = GetClassNameW(hwnd, &mut class_buf).max(0) as usize;
    let class = String::from_utf16_lossy(&class_buf[..len.min(class_buf.len())]);
    if matches!(
        class.as_str(),
        "Shell_TrayWnd"
            | "Shell_SecondaryTrayWnd"
            | "Progman"
            | "WorkerW"
            | "Windows.UI.Input.InputSite.WindowClass"
            | "XamlExplorerHostIslandWindow"
    ) {
        return BOOL(1);
    }

    let local = RECT {
        left: rect.left - ctx.origin.0,
        top: rect.top - ctx.origin.1,
        right: rect.right - ctx.origin.0,
        bottom: rect.bottom - ctx.origin.1,
    };
    if local.right <= 0
        || local.bottom <= 0
        || local.left >= ctx.size.0
        || local.top >= ctx.size.1
    {
        return BOOL(1);
    }

    let zoomed = IsZoomed(hwnd).as_bool();
    let covers_screen = w as f32 >= ctx.size.0 as f32 * 0.97
        && h as f32 >= ctx.size.1 as f32 * 0.97;
    let collect = !zoomed && !covers_screen && local.top >= 0 && w >= 80;

    ctx.out.push(RawWin {
        hwnd,
        rect: local,
        collect,
    });
    BOOL(1)
}
