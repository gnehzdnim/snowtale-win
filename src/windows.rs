//! Top-level window tracking: real window bounds, z-order, and the snow piles
//! that accumulate on each window's top edge.
//!
//! Coordinates here are local to the overlay surface (0..width, 0..height).

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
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
const POLL_INTERVAL: Duration = Duration::from_millis(45);
const SHAKE_SPEED: f32 = 340.0;

static NEXT_PILE_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Copy)]
pub struct Landing {
    pub window: usize,
    pub x: f32,
    pub y: f32,
    pub amount: f32,
    pub sparkle: bool,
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
    /// Stable identity for render-side geometry caching.
    pub id: u64,
    /// Incremented whenever the height map changes; render rebuilds when it moves.
    pub rev: u64,
    pub min_x: f32,
    pub top_y: f32,
    pub width: f32,
    pub max_h: f32,
    pub heights: Vec<f32>,
    pub caps: Vec<f32>,
    pub visible: Vec<bool>,
    /// Ground snow is allowed to grow past max_h into rolling snow dunes.
    pub allow_mound_growth: bool,
}

impl Pile {
    pub(crate) fn new(min_x: f32, top_y: f32, width: f32, max_h: f32) -> Self {
        let n = ((width / COL_W).ceil() as usize).max(1);
        Self {
            id: NEXT_PILE_ID.fetch_add(1, Ordering::Relaxed),
            rev: 0,
            min_x,
            top_y,
            width,
            max_h,
            heights: vec![0.0; n],
            caps: Self::caps_for(n, max_h),
            visible: vec![true; n],
            allow_mound_growth: false,
        }
    }

    fn touch(&mut self) {
        self.rev = self.rev.wrapping_add(1);
    }

    fn caps_for(n: usize, max_h: f32) -> Vec<f32> {
        (0..n)
            .map(|i| {
                let edge_dist = (i.min(n - 1 - i) as f32 + 0.5) * COL_W;
                let t = (edge_dist / (max_h * 2.2)).min(1.0);
                max_h * t.sqrt()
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

    /// Deposit snow in a soft 7-column bell around x. Occluded columns receive
    /// nothing; the ground may keep growing its caps into rounded dunes.
    fn add(&mut self, x: f32, amount: f32) {
        let Some(col) = self.column_of(x) else {
            return;
        };
        let n = self.heights.len();
        let mut changed = false;
        let spread = [
            (0isize, 1.0f32),
            (-1, 0.75),
            (1, 0.75),
            (-2, 0.45),
            (2, 0.45),
            (-3, 0.2),
            (3, 0.2),
        ];
        for (offset, weight) in spread {
            let c = col as isize + offset;
            if c < 0 || c >= n as isize {
                continue;
            }
            let c = c as usize;
            if !self.visible.get(c).copied().unwrap_or(true) {
                continue;
            }
            let mut next_h = self.heights[c] + amount * weight;
            if self.allow_mound_growth && next_h >= self.caps[c] * 0.94 {
                let wave = 0.72 + 0.28 * (c as f32 * 0.045).sin();
                let mound_ceiling = self.max_h * (1.75 + 0.55 * wave);
                let edge_dist = (c.min(n - 1 - c) as f32 + 0.5) * COL_W;
                let edge_t = (edge_dist / (mound_ceiling * 1.8)).min(1.0);
                let max_cap = mound_ceiling * edge_t.sqrt();
                if self.caps[c] < max_cap {
                    self.caps[c] = (self.caps[c] + amount * weight * 0.35).min(max_cap);
                    changed = true;
                }
            }
            next_h = next_h.min(self.caps[c]);
            if (next_h - self.heights[c]).abs() > f32::EPSILON {
                self.heights[c] = next_h;
                changed = true;
            }
        }
        if changed {
            self.touch();
        }
    }

    pub fn clear(&mut self) {
        if self.heights.iter().any(|h| *h > 0.0) {
            for h in &mut self.heights {
                *h = 0.0;
            }
            self.touch();
        }
    }

    pub fn set_max_h(&mut self, max_h: f32) {
        if (max_h - self.max_h).abs() <= 0.2 {
            return;
        }
        self.max_h = max_h;
        let n = self.heights.len();
        self.caps = Self::caps_for(n, max_h);
        let mut changed = false;
        for i in 0..n {
            if self.heights[i] > self.caps[i] {
                self.heights[i] = self.caps[i];
                changed = true;
            }
        }
        if changed {
            self.touch();
        }
    }

    /// Add a rounded mound of snow where a snowball shattered.
    pub(crate) fn splat(&mut self, x: f32, radius: f32) {
        let Some(col) = self.column_of(x) else {
            return;
        };
        let snow = std::f32::consts::PI * radius * radius * 0.7 / COL_W;
        let half = ((radius * 1.4 / COL_W).ceil() as isize).max(2);
        let mut sum = 0.0f32;
        for o in -half..=half {
            sum += 1.0 - (o.abs() as f32) / (half as f32 + 1.0);
        }
        if sum <= 0.0 {
            return;
        }
        for o in -half..=half {
            let c = col as isize + o;
            if c < 0 || c >= self.heights.len() as isize {
                continue;
            }
            let c = c as usize;
            if !self.visible.get(c).copied().unwrap_or(true) {
                continue;
            }
            let w = (1.0 - (o.abs() as f32) / (half as f32 + 1.0)) / sum;
            self.heights[c] = (self.heights[c] + snow * w).min(self.caps[c]);
        }
        self.touch();
    }

    /// Let any slope steeper than 1px per column slump sideways. Returns true
    /// while the pile is still settling.
    pub fn relax(&mut self) -> bool {
        let n = self.heights.len();
        if n < 2 {
            return false;
        }
        let mut moved = false;
        for i in 0..n - 1 {
            if !self.visible[i] || !self.visible[i + 1] {
                continue;
            }
            let d = self.heights[i] - self.heights[i + 1];
            if d.abs() > 1.0 {
                let m = (d.abs() - 1.0) * 0.3 * d.signum();
                let a = (self.heights[i] - m).clamp(0.0, self.caps[i]);
                let b = (self.heights[i + 1] + m).clamp(0.0, self.caps[i + 1]);
                if (a - self.heights[i]).abs() > 0.02 || (b - self.heights[i + 1]).abs() > 0.02 {
                    moved = true;
                }
                self.heights[i] = a;
                self.heights[i + 1] = b;
            }
        }
        if moved {
            self.touch();
        }
        moved
    }

    fn resize(&mut self, min_x: f32, top_y: f32, width: f32) {
        let new_n = ((width / COL_W).ceil() as usize).max(1);
        let mut changed = false;
        if new_n != self.heights.len() {
            let old_n = self.heights.len();
            let mut heights = vec![0.0f32; new_n];
            let mut visible = vec![true; new_n];
            if old_n > 0 {
                for i in 0..new_n {
                    let src = ((i as f32 / new_n as f32) * old_n as f32) as usize;
                    let src = src.min(old_n - 1);
                    heights[i] = self.heights[src];
                    visible[i] = self.visible.get(src).copied().unwrap_or(true);
                }
            }
            self.heights = heights;
            self.visible = visible;
            self.caps = Self::caps_for(new_n, self.max_h);
            changed = true;
        }
        if (self.min_x - min_x).abs() > f32::EPSILON
            || (self.top_y - top_y).abs() > f32::EPSILON
            || (self.width - width).abs() > f32::EPSILON
        {
            self.min_x = min_x;
            self.top_y = top_y;
            self.width = width;
            changed = true;
        }
        if changed {
            self.touch();
        }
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
        self.touch();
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
    pub snow_on_windows: bool,
    pub fullscreen_app: bool,
}

impl WindowTracker {
    pub fn new(max_h: f32) -> Self {
        let mut ground = Pile::new(0.0, 1080.0, 1920.0, max_h * 1.4);
        ground.allow_mound_growth = true;
        Self {
            windows: Vec::new(),
            ground,
            last_poll: Instant::now(),
            rng: Rng::new(0xC0FFEE),
            max_h,
            origin: (0, 0),
            size: (0, 0),
            snow_on_windows: true,
            fullscreen_app: false,
        }
    }

    pub fn set_snow_on_windows(&mut self, on: bool) {
        self.snow_on_windows = on;
    }

    pub fn set_max_heights(&mut self, window_max: f32, ground_max: f32) {
        self.max_h = window_max;
        for w in &mut self.windows {
            if let Some(p) = &mut w.pile {
                p.set_max_h(window_max);
            }
        }
        self.ground.set_max_h(ground_max);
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
        if !self.snow_on_windows {
            for raw in &mut ctx.out {
                raw.collect = false;
            }
        }
        self.fullscreen_app = foreground_is_fullscreen(origin, size);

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
        for w in &mut windows {
            if let Some(p) = &mut w.pile {
                p.relax();
            }
        }
        self.ground.relax();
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
        let height = rect.bottom - rect.top;
        let (is_tool, zoomed) = unsafe {
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
            (
                ex & (WS_EX_TOOLWINDOW.0 as u32) != 0,
                IsZoomed(hwnd).as_bool(),
            )
        };
        let collect = self.snow_on_windows
            && classify_tracked_window(
                is_tool,
                zoomed,
                rect.top,
                width as i32,
                height,
                self.size,
            )
            .unwrap_or(false);
        self.windows[i].collect = collect;
        if !collect {
            // Dragged to maximize/fullscreen: stop collecting and fling the pile off.
            if let Some(mut p) = self.windows[i].pile.take() {
                p.shake(&mut self.rng, 0.0, 60.0, clumps);
                shaken.push(hwnd.0 as isize);
            }
        } else if let Some(p) = &mut self.windows[i].pile {
            let vx = (rect.left - old.left) as f32 / dt;
            let vy = (rect.top - old.top) as f32 / dt;
            p.resize(rect.left as f32, rect.top as f32, width);
            if vx.abs() + vy.abs() > SHAKE_SPEED {
                p.shake(&mut self.rng, vx, vy, clumps);
                shaken.push(hwnd.0 as isize);
            }
            p.relax();
        }
        // Keep occlusion fresh for the other windows while the drag skips poll().
        compute_visibility(&mut self.windows, self.size);
        true
    }

    pub fn ground_fullness(&self) -> f32 {
        let g = &self.ground;
        let mut sum = 0.0;
        let mut n = 0;
        for c in 0..g.heights.len() {
            if g.visible.get(c).copied().unwrap_or(true) && g.caps[c] > 1.0 {
                sum += g.heights[c] / g.caps[c];
                n += 1;
            }
        }
        if n > 0 {
            sum / n as f32
        } else {
            0.0
        }
    }

    pub fn clear_all_snow(&mut self) {
        self.ground.clear();
        for w in &mut self.windows {
            if let Some(p) = &mut w.pile {
                p.clear();
            }
        }
    }

    pub fn clear_host(&mut self, host: Host) {
        match host {
            Host::Ground => self.ground.clear(),
            Host::Window(_) => {
                if let Some(p) = self.pile_mut(host) {
                    p.clear();
                }
            }
        }
    }

    pub fn shake_all(&mut self, rng: &mut Rng) -> Vec<Clump> {
        let mut out = Vec::new();
        for w in &mut self.windows {
            if let Some(p) = &mut w.pile {
                let vx = rng.range(-260.0, 260.0);
                let vy = rng.range(260.0, 440.0);
                p.shake(rng, vx, vy, &mut out);
            }
        }
        let vx = rng.range(-220.0, 220.0);
        let vy = rng.range(280.0, 460.0);
        self.ground.shake(rng, vx, vy, &mut out);
        out
    }

    /// Remove and return the snow columns between two sweep edges as
    /// `(column_x, pile_top_y, height)` triples.
    pub fn sweep(&mut self, host: Host, x0: f32, x1: f32) -> Vec<(f32, f32, f32)> {
        let Some(p) = self.pile_mut(host) else {
            return Vec::new();
        };
        let lo = x0.min(x1).max(p.min_x);
        let hi = x0.max(x1).min(p.min_x + p.width);
        if hi <= lo {
            return Vec::new();
        }
        let c0 = ((lo - p.min_x) / COL_W) as usize;
        let c1 = (((hi - p.min_x) / COL_W) as usize).min(p.heights.len().saturating_sub(1));
        let mut out = Vec::new();
        for c in c0..=c1 {
            if !p.visible.get(c).copied().unwrap_or(true) {
                continue;
            }
            let h = p.heights[c];
            if h > 0.4 {
                p.heights[c] = 0.0;
                out.push((
                    p.min_x + (c as f32 + 0.5) * COL_W,
                    p.top_y,
                    h,
                ));
            }
        }
        if !out.is_empty() {
            p.touch();
        }
        out
    }

    pub fn splat(&mut self, host: Host, x: f32, radius: f32) {
        match host {
            Host::Ground => self.ground.splat(x, radius),
            Host::Window(_) => {
                if let Some(p) = self.pile_mut(host) {
                    p.splat(x, radius);
                }
            }
        }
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

    /// Whether a normal (collecting) window body covers this point. Only the
    /// front-most tracked window at the point counts: a collecting window hidden
    /// behind a fullscreen/maximized backdrop does not hide falling snow.
    pub fn hides_flakes(&self, x: f32, y: f32) -> bool {
        for w in &self.windows {
            if x >= w.rect.left as f32
                && x < w.rect.right as f32
                && y >= w.rect.top as f32
                && y < w.rect.bottom as f32
            {
                return w.collect && w.pile.is_some();
            }
        }
        false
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
        if collected > 0.0 {
            p.touch();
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
            let mut changed = false;
            for (c, &vis) in mask.iter().enumerate() {
                if p.visible.get(c).copied().unwrap_or(true) != vis {
                    changed = true;
                }
                if !vis && p.heights[c] != 0.0 {
                    p.heights[c] = 0.0;
                    changed = true;
                }
            }
            p.visible = mask;
            if changed {
                p.touch();
            }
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
    let is_tool = ex & (WS_EX_TOOLWINDOW.0 as u32) != 0;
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
    if is_shell_class(&class) {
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
    let Some(collect) = classify_tracked_window(is_tool, zoomed, local.top, w, h, ctx.size)
    else {
        return BOOL(1);
    };

    ctx.out.push(RawWin {
        hwnd,
        rect: local,
        collect,
    });
    BOOL(1)
}

/// Decide whether a visible top-level window should be tracked. Returns
/// `Some(collect)` for a tracked window, or `None` to ignore it entirely.
/// Large fullscreen tool windows (common for F11 video/browser fullscreen) are
/// tracked as non-collecting backdrops so they occlude window piles behind them
/// while snow still falls over them.
fn classify_tracked_window(
    is_tool: bool,
    zoomed: bool,
    local_top: i32,
    w: i32,
    h: i32,
    surface: (i32, i32),
) -> Option<bool> {
    let covers_screen = w as f32 >= surface.0 as f32 * 0.97
        && h as f32 >= surface.1 as f32 * 0.97;
    if is_tool && !covers_screen {
        return None;
    }
    let collect = !is_tool && !zoomed && !covers_screen && local_top >= 0 && w >= 80;
    Some(collect)
}

/// True for a native fullscreen foreground app (F11 video/browser, game)
/// rather than a merely maximized window.
fn is_native_fullscreen(zoomed: bool, w: i32, h: i32, surface_w: i32, surface_h: i32) -> bool {
    if surface_w <= 0 || surface_h <= 0 {
        return false;
    }
    let covers = w as f32 >= surface_w as f32 * 0.97
        && h as f32 >= surface_h as f32 * 0.97;
    covers && (!zoomed || h as f32 > surface_h as f32 * 1.02)
}

fn is_shell_class(class: &str) -> bool {
    matches!(
        class,
        "Shell_TrayWnd"
            | "Shell_SecondaryTrayWnd"
            | "Progman"
            | "WorkerW"
            | "Windows.UI.Input.InputSite.WindowClass"
            | "XamlExplorerHostIslandWindow"
    )
}

fn foreground_is_fullscreen(origin: (i32, i32), size: (i32, i32)) -> bool {
    if size.0 < 800 || size.1 < 600 {
        return false;
    }
    let fg = unsafe { GetForegroundWindow() };
    if fg.0.is_null() {
        return false;
    }
    let mut pid = 0u32;
    unsafe {
        let _ = GetWindowThreadProcessId(fg, Some(&mut pid));
    }
    if pid == std::process::id() {
        return false;
    }
    let mut class_buf = [0u16; 64];
    let len = unsafe { GetClassNameW(fg, &mut class_buf) }.max(0) as usize;
    let class = String::from_utf16_lossy(&class_buf[..len.min(class_buf.len())]);
    if is_shell_class(&class) {
        return false;
    }
    let Some(rect) = window_frame(fg) else {
        return false;
    };
    let sx0 = origin.0;
    let sy0 = origin.1;
    let sx1 = sx0 + size.0;
    let sy1 = sy0 + size.1;
    if !rects_overlap(rect.left, rect.top, rect.right, rect.bottom, sx0, sy0, sx1, sy1) {
        return false;
    }
    let w = rect.right - rect.left;
    let h = rect.bottom - rect.top;
    let zoomed = unsafe { IsZoomed(fg).as_bool() };
    is_native_fullscreen(zoomed, w, h, size.0, size.1)
}

fn rects_overlap(
    ax0: i32,
    ay0: i32,
    ax1: i32,
    ay1: i32,
    bx0: i32,
    by0: i32,
    bx1: i32,
    by1: i32,
) -> bool {
    ax0 < bx1 && bx0 < ax1 && ay0 < by1 && by0 < ay1
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(hwnd: isize, rect: RECT, pile: Option<Pile>) -> TrackedWindow {
        TrackedWindow {
            hwnd: HWND(hwnd as *mut std::ffi::c_void),
            rect,
            z: 0,
            collect: true,
            pile,
        }
    }

    fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        RECT {
            left,
            top,
            right,
            bottom,
        }
    }

    #[test]
    fn pile_caps_follow_rounded_sqrt_taper() {
        let p = Pile::new(0.0, 100.0, 600.0, 30.0);
        let n = p.heights.len();
        let max_h = 30.0f32;
        let edge_dist = 0.5 * COL_W;
        let expected_edge = max_h * (edge_dist / (max_h * 2.2)).sqrt();
        assert!((p.caps[0] - expected_edge).abs() < 0.01, "edge cap={}", p.caps[0]);
        assert!((p.caps[n - 1] - expected_edge).abs() < 0.01);
        let center = n / 2;
        assert!((p.caps[center] - max_h).abs() < 0.01, "center cap={}", p.caps[center]);
        // Symmetric and non-decreasing towards the middle.
        for i in 0..n / 2 {
            assert!((p.caps[i] - p.caps[n - 1 - i]).abs() < 0.01);
            assert!(p.caps[i] <= p.caps[i + 1] + 0.001);
        }
    }

    #[test]
    fn pile_add_spreads_across_seven_columns() {
        let mut p = Pile::new(0.0, 100.0, 120.0, 50.0);
        p.add(60.0, 2.0);
        let col = p.column_of(60.0).unwrap();
        let expected = [0.2f32, 0.45, 0.75, 1.0, 0.75, 0.45, 0.2];
        for (o, offset) in (-3isize..=3).enumerate() {
            let i = (col as isize + offset) as usize;
            assert!(
                (p.heights[i] - 2.0 * expected[o]).abs() < 0.001,
                "col offset {offset}: got {}, want {}",
                p.heights[i],
                2.0 * expected[o]
            );
        }
        assert_eq!(p.heights[col - 4], 0.0);
        assert_eq!(p.heights[col + 4], 0.0);
    }

    #[test]
    fn pile_add_skips_occluded_columns() {
        let mut p = Pile::new(0.0, 100.0, 120.0, 50.0);
        let col = p.column_of(60.0).unwrap();
        for c in (col - 3)..=(col + 3) {
            p.visible[c] = false;
        }
        p.add(60.0, 5.0);
        assert!(p.heights.iter().all(|h| *h == 0.0));
    }

    #[test]
    fn pile_relax_slumps_steep_steps_and_conserves_mass() {
        let mut p = Pile::new(0.0, 100.0, 600.0, 50.0);
        let col = p.heights.len() / 2;
        // Fill around the peak so the caps don't limit the slump.
        p.heights[col] = 30.0;
        let total_before: f32 = p.heights.iter().sum();
        assert!(p.relax(), "steep step should move");
        assert!(p.heights[col] < 30.0);
        assert!(p.heights[col - 1] > 0.0);
        assert!(p.heights[col + 1] > 0.0);
        let total_after: f32 = p.heights.iter().sum();
        assert!((total_after - total_before).abs() < 0.05, "mass changed: {total_before} -> {total_after}");
    }

    #[test]
    fn pile_relax_leaves_gentle_slopes_alone() {
        let mut p = Pile::new(0.0, 100.0, 300.0, 50.0);
        for (i, h) in p.heights.iter_mut().enumerate() {
            *h = (i as f32).min(10.0);
        }
        let before = p.heights.clone();
        // Adjacent differences are exactly the 1.0 threshold, which must not slump.
        assert!(!p.relax());
        assert_eq!(before, p.heights);
    }

    #[test]
    fn occluded_columns_are_hidden_and_cleared() {
        let mut back = Pile::new(0.0, 100.0, 400.0, 50.0);
        back.heights.iter_mut().for_each(|h| *h = 10.0);
        let mut front_pile = Pile::new(100.0, 50.0, 100.0, 50.0);
        front_pile.heights.iter_mut().for_each(|h| *h = 5.0);
        let mut windows = vec![
            window(1, rect(100, 50, 200, 150), Some(front_pile)),
            window(2, rect(0, 100, 400, 300), Some(back)),
        ];
        compute_visibility(&mut windows, (800, 600));
        let back = windows[1].pile.as_ref().unwrap();
        for c in 0..back.heights.len() {
            let x = back.min_x + (c as f32 + 0.5) * COL_W;
            if x >= 100.0 && x < 200.0 {
                assert!(!back.visible[c], "column {c} should be hidden");
                assert_eq!(back.heights[c], 0.0, "column {c} should be cleared");
            } else {
                assert!(back.visible[c], "column {c} should stay visible");
                assert_eq!(back.heights[c], 10.0);
            }
        }
    }

    #[test]
    fn pile_revision_tracks_geometry_changes() {
        let mut p = Pile::new(0.0, 100.0, 300.0, 50.0);
        let rev0 = p.rev;
        p.add(150.0, 1.0);
        let rev1 = p.rev;
        assert_ne!(rev0, rev1);
        p.resize(0.0, 100.0, 300.0);
        assert_eq!(p.rev, rev1, "unchanged resize must not invalidate cache");
        p.resize(10.0, 100.0, 300.0);
        assert_ne!(p.rev, rev1, "moved pile must invalidate cache");
        let rev2 = p.rev;
        p.add(150.0, 30.0);
        let rev3 = p.rev;
        assert_ne!(rev2, rev3);
        assert!(p.relax());
        assert_ne!(p.rev, rev3, "relax must invalidate cache");
    }

    #[test]
    fn mound_growth_raises_ground_caps_only_when_enabled() {
        let mut flat = Pile::new(0.0, 100.0, 300.0, 20.0);
        let mut mound = Pile::new(0.0, 100.0, 300.0, 20.0);
        mound.allow_mound_growth = true;
        let col = flat.heights.len() / 2;
        let x = flat.min_x + (col as f32 + 0.5) * COL_W;
        for _ in 0..400 {
            flat.add(x, 0.5);
            mound.add(x, 0.5);
        }
        assert!(flat.heights[col] <= 20.01);
        assert!(mound.heights[col] > 20.5, "mound height {}", mound.heights[col]);
        assert!(mound.heights[col] <= 20.0 * 2.4);
    }

    #[test]
    fn covered_window_does_not_hide_flakes() {
        let mut tracker = WindowTracker::new(20.0);
        // Backdrop window in front (fullscreen/maximized) covers the normal window behind it.
        let mut front = window(10, rect(0, 0, 800, 600), None);
        front.collect = false;
        let back = window(
            11,
            rect(0, 300, 400, 500),
            Some(Pile::new(0.0, 300.0, 400.0, 50.0)),
        );
        tracker.windows.push(front);
        tracker.windows.push(back);
        assert!(
            !tracker.hides_flakes(150.0, 350.0),
            "a window hidden behind a fullscreen backdrop must not swallow flakes"
        );
    }

    #[test]
    fn frontmost_collecting_window_still_hides_flakes() {
        let mut tracker = WindowTracker::new(20.0);
        let front = window(
            10,
            rect(0, 300, 400, 500),
            Some(Pile::new(0.0, 300.0, 400.0, 50.0)),
        );
        let mut back = window(11, rect(0, 0, 800, 600), None);
        back.collect = false;
        tracker.windows.push(front);
        tracker.windows.push(back);
        assert!(tracker.hides_flakes(150.0, 350.0));
    }
}

#[cfg(test)]
mod classify_tests {
    use super::*;

    #[test]
    fn fullscreen_toolwindow_is_tracked_as_backdrop() {
        // F11-style fullscreen apps often carry WS_EX_TOOLWINDOW; they must still
        // occlude snow piles behind them, just without collecting snow themselves.
        assert_eq!(
            classify_tracked_window(true, false, 0, 1920, 1080, (1920, 1040)),
            Some(false)
        );
    }

    #[test]
    fn small_toolwindow_is_ignored() {
        assert_eq!(
            classify_tracked_window(true, false, 100, 300, 200, (1920, 1040)),
            None
        );
    }

    #[test]
    fn normal_windows_follow_existing_rules() {
        assert_eq!(
            classify_tracked_window(false, false, 100, 800, 600, (1920, 1040)),
            Some(true)
        );
        assert_eq!(
            classify_tracked_window(false, true, 0, 1920, 1040, (1920, 1040)),
            Some(false)
        );
        assert_eq!(
            classify_tracked_window(false, false, 0, 1920, 1040, (1920, 1040)),
            Some(false)
        );
        assert_eq!(
            classify_tracked_window(false, false, -5, 800, 600, (1920, 1040)),
            Some(false)
        );
    }

    #[test]
    fn native_fullscreen_excludes_maximized_work_area() {
        // Maximized window exactly covers the work area.
        assert!(!is_native_fullscreen(true, 1920, 1040, 1920, 1040));
        // F11 / borderless fullscreen extends past the work area (over the taskbar).
        assert!(is_native_fullscreen(false, 1920, 1040, 1920, 1040));
        assert!(is_native_fullscreen(true, 1920, 1080, 1920, 1040));
        assert!(!is_native_fullscreen(false, 1200, 800, 1920, 1040));
    }

    #[test]
    fn set_max_h_clamps_existing_snow() {
        let mut p = Pile::new(0.0, 100.0, 300.0, 50.0);
        p.heights[25] = 40.0;
        p.set_max_h(20.0);
        assert!(p.max_h == 20.0);
        assert!(p.heights.iter().all(|h| *h <= 20.0 + 0.001));
    }

    #[test]
    fn desktop_and_shell_windows_are_not_fullscreen_apps() {
        assert!(is_shell_class("Progman"));
        assert!(is_shell_class("WorkerW"));
        assert!(is_shell_class("Shell_TrayWnd"));
        assert!(!is_shell_class("Chrome_WidgetWin_1"));
    }

    #[test]
    fn fullscreen_window_on_another_monitor_does_not_overlap() {
        // Primary screen fullscreen window vs secondary overlay at x=2880.
        assert!(!rects_overlap(0, 0, 2880, 1800, 2880, 340, 4800, 1420));
        assert!(rects_overlap(0, 0, 2880, 1800, 0, 0, 2880, 1704));
        assert!(rects_overlap(2900, 100, 4000, 900, 2880, 0, 4800, 1080));
    }
}
