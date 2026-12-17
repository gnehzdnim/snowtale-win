//! Snowballs: roll along snow-covered window tops by moving the cursor over the
//! snow band, collect snow and grow, push each other, fall off edges, and stack
//! into snowmen.
//!
//! Coordinates are local to the overlay surface.

use std::collections::HashMap;

use crate::windows::{Host, WindowTracker, COL_W};

const GRAVITY: f32 = 1600.0;
const MAX_BALLS: usize = 28;

#[derive(Clone, Copy)]
pub struct Consume {
    pub ball: u32,
    pub host: Host,
    pub x0: f32,
    pub x1: f32,
    pub frac: f32,
}

/// A shattered snowball turning into a mound on its host surface.
#[derive(Clone, Copy)]
pub struct Splat {
    pub host: Host,
    pub x: f32,
    pub radius: f32,
}

pub struct Ball {
    pub id: u32,
    pub x: f32,
    pub y: f32,
    pub r: f32,
    pub host: Host,
    pub falling: bool,
    pub vx: f32,
    pub vy: f32,
    pub below: Option<u32>,
    pub host_x: f32,
    pub stack_dx: f32,
    /// 0 = none, 1 = snowman head (face + hat), 2 = snowman body (buttons).
    pub decor: u8,
    pub dragging: bool,
    drag_off: (f32, f32),
    drag_prev: (f32, f32),
    drag_last: std::time::Instant,
    drag_vel: (f32, f32),
    pub dead: bool,
    pub slide_vx: f32,
    pub burst_on_land: bool,
    pub shooter: bool,
    pub shooter_idx: i16,
    pub drop_start_y: f32,
}

pub struct Balls {
    pub list: Vec<Ball>,
    active: Option<u32>,
    next_id: u32,
    prev_cursor: (f32, f32),
    start_r: f32,
    max_r: f32,
    splats: Vec<Splat>,
    snowmen_built: u32,
}

impl Balls {
    pub fn new(scale: f32) -> Self {
        Self {
            list: Vec::new(),
            active: None,
            next_id: 1,
            prev_cursor: (0.0, 0.0),
            start_r: 6.0 * scale,
            max_r: 24.0 * scale,
            splats: Vec::new(),
            snowmen_built: 0,
        }
    }

    pub fn update(
        &mut self,
        cursor: (f32, f32),
        tracker: &WindowTracker,
        dt: f32,
        height: f32,
        consume: &mut Vec<Consume>,
        shaken: &[isize],
    ) {
        let dx_cursor = cursor.0 - self.prev_cursor.0;
        self.prev_cursor = cursor;

        // A fast window drag shakes its snow off, taking any balls with it.
        for b in &mut self.list {
            if b.falling || b.dragging {
                continue;
            }
            if let Host::Window(h) = b.host {
                if shaken.contains(&h) {
                    drop_ball(b, 0.0, 0.0);
                }
            }
        }

        self.step_falling(tracker, dt, height);
        self.follow_windows(tracker);
        self.step_active(cursor, dx_cursor, tracker, consume);
        if self.active.is_none() {
            self.pick_or_create(cursor, dx_cursor, tracker, consume);
        }
        self.follow_windows(tracker);
        self.step_sliding(tracker, dt);
        self.mark_snowmen();
        self.list.retain(|b| !b.dead);
    }

    pub fn take_splats(&mut self) -> Vec<Splat> {
        std::mem::take(&mut self.splats)
    }

    pub fn drain_snowmen_built(&mut self) -> u32 {
        std::mem::take(&mut self.snowmen_built)
    }

    fn stack_above(&self, id: u32) -> Vec<u32> {
        let mut out = Vec::new();
        let mut cur = id;
        while let Some(next) = self.list.iter().find(|b| b.below == Some(cur)) {
            out.push(next.id);
            cur = next.id;
            if out.len() > 8 {
                break;
            }
        }
        out
    }

    fn stack_count_from_base(&self, id: u32) -> usize {
        1 + self.stack_above(id).len()
    }

    fn shatter(&mut self, i: usize, host: Host) {
        let b = &mut self.list[i];
        if b.dead {
            return;
        }
        let x = b.x;
        let r = b.r;
        b.dead = true;
        b.decor = 0;
        self.splats.push(Splat {
            host,
            x,
            radius: r.max(6.0),
        });
        // Any upper balls of the stack poof with it.
        let above = if let Some(id) = Some(b.id) {
            id
        } else {
            return;
        };
        for aid in self.stack_above(above) {
            if let Some(j) = self.list.iter().position(|o| o.id == aid) {
                self.list[j].dead = true;
                self.list[j].decor = 0;
            }
        }
    }

    fn step_falling(&mut self, tracker: &WindowTracker, dt: f32, height: f32) {
        let n = self.list.len();
        for i in 0..n {
            if !self.list[i].falling || self.list[i].dead {
                continue;
            }
            {
                let b = &mut self.list[i];
                b.vy += GRAVITY * dt;
                b.x += b.vx * dt;
                b.y += b.vy * dt;
            }
            let (x, y, r, prev_y, vy, burst, shooter, drop_start) = {
                let b = &self.list[i];
                (
                    b.x,
                    b.y,
                    b.r,
                    b.y - b.vy * dt,
                    b.vy,
                    b.burst_on_land,
                    b.shooter,
                    b.drop_start_y,
                )
            };
            if y - r > height {
                self.list[i].dead = true;
                continue;
            }

            // Land on top of a resting ball -> stack (up to 3 high).
            if vy > 0.0 && !burst && !shooter {
                let prev_bottom = prev_y + r;
                let mut onto: Option<(u32, f32, f32, f32, Host)> = None;
                for j in 0..n {
                    if j == i {
                        continue;
                    }
                    let o = &self.list[j];
                    if o.falling || o.dead || o.below.is_some() {
                        continue;
                    }
                    if self.stack_count_from_base(o.id) >= 3 {
                        continue;
                    }
                    let top = o.y - o.r;
                    if (x - o.x).abs() > o.r * 0.9 + r * 0.3 {
                        continue;
                    }
                    if prev_bottom <= top + 2.0 && y + r >= top && y + r <= top + 18.0 {
                        onto = Some((o.id, o.x, o.y, o.r, o.host));
                        break;
                    }
                }
                if let Some((id, ox, oy, or, host)) = onto {
                    let b = &mut self.list[i];
                    b.falling = false;
                    b.below = Some(id);
                    b.vx = 0.0;
                    b.vy = 0.0;
                    b.slide_vx = 0.0;
                    b.stack_dx = (x - ox).clamp(-or * 0.5, or * 0.5);
                    b.x = ox + b.stack_dx;
                    b.y = oy - or - r + 2.0;
                    b.host = host;
                    continue;
                }
            }

            // Land on a snow surface.
            let prev_bottom = prev_y + r;
            if vy > 0.0 {
                if let Some((idx, top)) = tracker.surface_at(x, prev_bottom) {
                    if y + r >= top {
                        let host = tracker.host_for_index(idx);
                        let fall_dist = drop_start - (top - r);
                        let hard = burst
                            || shooter
                            || matches!(host, Host::Ground)
                            || fall_dist > 95.0
                            || vy > 430.0;
                        if hard {
                            self.shatter(i, host);
                        } else {
                            let b = &mut self.list[i];
                            b.falling = false;
                            b.vy = 0.0;
                            b.slide_vx = (b.vx * 0.42).clamp(-170.0, 170.0);
                            b.vx = 0.0;
                            b.below = None;
                            b.y = top - r + 1.5;
                            b.host = host;
                            b.host_x = tracker.pile(host).map(|p| p.min_x).unwrap_or(0.0);
                        }
                    }
                }
            }
        }
    }

    fn step_sliding(&mut self, tracker: &WindowTracker, dt: f32) {
        for i in 0..self.list.len() {
            let b = &self.list[i];
            if b.falling || b.dragging || b.below.is_some() || b.dead {
                continue;
            }
            if b.slide_vx.abs() <= 2.0 {
                if self.list[i].slide_vx != 0.0 {
                    self.list[i].slide_vx = 0.0;
                }
                continue;
            }
            let host = b.host;
            let mut x = b.x + b.slide_vx * dt;
            let mut slide = b.slide_vx * (1.0 - 6.5 * dt).max(0.0);
            if let Some(p) = tracker.pile(host) {
                if matches!(host, Host::Window(_)) && (x < p.min_x || x > p.min_x + p.width) {
                    let b = &mut self.list[i];
                    x = x.clamp(p.min_x - 2.0, p.min_x + p.width + 2.0);
                    b.x = x;
                    b.slide_vx = 0.0;
                    b.falling = true;
                    b.vx = slide;
                    b.vy = 5.0;
                    b.drop_start_y = b.y;
                    continue;
                }
                let top = p.top_y - p.height_at(x);
                let b = &mut self.list[i];
                b.x = x;
                b.y = top - b.r + 1.5;
                b.slide_vx = slide;
            } else {
                self.list[i].slide_vx = 0.0;
                slide = 0.0;
                let _ = slide;
            }
        }
    }

    /// Resting balls ride along when their window moves and sit on the snow surface.
    fn follow_windows(&mut self, tracker: &WindowTracker) {
        let infos: Vec<(u32, Option<f32>, Option<f32>, Option<f32>)> = self
            .list
            .iter()
            .map(|b| {
                let pile = tracker.pile(b.host);
                (
                    b.id,
                    pile.map(|p| p.min_x),
                    pile.map(|p| p.top_y - p.height_at(b.x)),
                    Some(b.r),
                )
            })
            .collect();

        let index: HashMap<u32, usize> =
            self.list.iter().enumerate().map(|(i, b)| (b.id, i)).collect();

        for (id, min_x, top, _) in infos {
            let Some(&i) = index.get(&id) else { continue };
            let (falling, dragging, below, stack_dx, br, host_x0, mut x, mut y, mut host) = {
                let b = &self.list[i];
                (
                    b.falling,
                    b.dragging,
                    b.below,
                    b.stack_dx,
                    b.r,
                    b.host_x,
                    b.x,
                    b.y,
                    b.host,
                )
            };
            if falling || dragging {
                continue;
            }
            let mut host_x = host_x0;
            if let Some(dx_base) = min_x {
                x += dx_base - host_x;
                host_x = dx_base;
            }
            if let Some(top) = top {
                match below {
                    None => y = top - br + 1.5,
                    Some(below) => {
                        if let Some(&j) = index.get(&below) {
                            let o = &self.list[j];
                            x = o.x + stack_dx;
                            y = o.y - o.r - br + 2.0;
                            host = o.host;
                        }
                    }
                }
            }
            let b = &mut self.list[i];
            b.x = x;
            b.y = y;
            b.host = host;
            b.host_x = host_x;
        }
    }

    pub fn is_dragging(&self) -> bool {
        self.list.iter().any(|b| b.dragging)
    }

    pub fn cancel_drag(&mut self) {
        self.active = None;
        for b in &mut self.list {
            b.dragging = false;
        }
    }

    /// Grab the topmost visible ball under the cursor. Returns true when the
    /// click was consumed by a ball.
    pub fn grab(&mut self, pos: (f32, f32)) -> bool {
        if self.is_dragging() {
            return false;
        }
        let mut best: Option<usize> = None;
        for i in 0..self.list.len() {
            let b = &self.list[i];
            if b.falling || b.dead {
                continue;
            }
            let dx = pos.0 - b.x;
            let dy = pos.1 - b.y;
            if dx * dx + dy * dy <= (b.r + 2.0) * (b.r + 2.0) {
                if best.map_or(true, |j| b.y < self.list[j].y) {
                    best = Some(i);
                }
            }
        }
        let Some(i) = best else { return false };
        let id = self.list[i].id;

        if self.list[i].below.is_none() && !self.stack_above(id).is_empty() {
            // Grabbing the base of a snowman moves the whole stack together.
            let mut ids = vec![id];
            ids.extend(self.stack_above(id));
            let now = std::time::Instant::now();
            for sid in ids {
                if let Some(b) = self.list.iter_mut().find(|b| b.id == sid) {
                    b.dragging = true;
                    b.falling = false;
                    b.active_reset();
                    b.drag_off = (b.x - pos.0, b.y - pos.1);
                    b.drag_prev = pos;
                    b.drag_last = now;
                    b.drag_vel = (0.0, 0.0);
                    b.slide_vx = 0.0;
                }
            }
            self.active = None;
            return true;
        }

        // Grabbing an upper ball unstacks everything above it.
        if self.list[i].below.is_some() {
            let above = self.stack_above(id);
            for aid in above {
                if let Some(j) = self.list.iter().position(|b| b.id == aid) {
                    let b = &mut self.list[j];
                    b.below = None;
                    b.falling = true;
                    b.dragging = false;
                    b.vx = 0.0;
                    b.vy = 25.0;
                    b.drop_start_y = b.y;
                }
            }
            for j in 0..self.list.len() {
                if self.list[j].below == Some(id) || self.list[j].id == id {
                    self.list[j].below = None;
                    self.list[j].decor = 0;
                }
            }
        }

        let now = std::time::Instant::now();
        let b = &mut self.list[i];
        b.dragging = true;
        b.falling = false;
        b.slide_vx = 0.0;
        b.drag_off = (b.x - pos.0, b.y - pos.1);
        b.drag_prev = pos;
        b.drag_last = now;
        b.drag_vel = (0.0, 0.0);
        self.active = None;
        true
    }

    pub fn drag_to(&mut self, pos: (f32, f32)) {
        let now = std::time::Instant::now();
        for b in &mut self.list {
            if !b.dragging {
                continue;
            }
            let dt = now.duration_since(b.drag_last).as_secs_f32().max(0.001);
            let vx = (pos.0 - b.drag_prev.0) / dt;
            let vy = (pos.1 - b.drag_prev.1) / dt;
            let blend = 1.0 - 0.7f32.powf(dt * 60.0);
            b.drag_vel.0 += (vx - b.drag_vel.0) * blend;
            b.drag_vel.1 += (vy - b.drag_vel.1) * blend;
            b.drag_prev = pos;
            b.drag_last = now;
            b.x = pos.0 + b.drag_off.0;
            b.y = pos.1 + b.drag_off.1;
        }
    }

    /// Release any dragged ball, throwing it with the drag velocity.
    pub fn release(&mut self, _pos: (f32, f32)) -> bool {
        let mut any = false;
        for b in &mut self.list {
            if !b.dragging {
                continue;
            }
            b.dragging = false;
            b.falling = true;
            b.below = None;
            b.slide_vx = 0.0;
            b.vx = (b.drag_vel.0 * 0.5).clamp(-600.0, 600.0);
            b.vy = (b.drag_vel.1 * 0.5).clamp(-400.0, 400.0);
            b.drop_start_y = b.y;
            any = true;
        }
        any
    }

    pub fn grow(&mut self, id: u32, collected: f32) {
        if let Some(b) = self.list.iter_mut().find(|b| b.id == id) {
            b.r = grow_radius(b.r, collected, self.max_r);
        }
    }

    /// Spawn a snowball thrown by a buddy or fired from the snowball cannon.
    pub fn spawn_projectile(&mut self, x: f32, y: f32, r: f32, vx: f32, vy: f32, shooter: bool, shooter_idx: i16) {
        let id = self.next_id;
        self.next_id += 1;
        self.list.push(Ball {
            id,
            x,
            y,
            r,
            host: Host::Ground,
            falling: true,
            vx,
            vy,
            below: None,
            host_x: 0.0,
            stack_dx: 0.0,
            decor: 0,
            dragging: false,
            drag_off: (0.0, 0.0),
            drag_prev: (0.0, 0.0),
            drag_last: std::time::Instant::now(),
            drag_vel: (0.0, 0.0),
            dead: false,
            slide_vx: 0.0,
            burst_on_land: true,
            shooter,
            shooter_idx,
            drop_start_y: y,
        });
        self.trim_balls();
    }

    /// A buddy builds a three-ball snowman directly on a surface.
    pub fn spawn_snowman(
        &mut self,
        tracker: &WindowTracker,
        host: Host,
        x: f32,
        radii: [f32; 3],
    ) {
        let Some(pile) = tracker.pile(host) else {
            return;
        };
        let mut y = pile.top_y - pile.height_at(x);
        let mut below = None;
        let mut prev: Option<(f32, f32)> = None;
        for r in radii {
            let cy = match prev {
                None => y - r + 1.5,
                Some((py, pr)) => py - pr - r + 2.0,
            };
            let id = self.next_id;
            self.next_id += 1;
            self.list.push(Ball {
                id,
                x,
                y: cy,
                r,
                host,
                falling: false,
                vx: 0.0,
                vy: 0.0,
                below,
                host_x: pile.min_x,
                stack_dx: 0.0,
                decor: 0,
                dragging: false,
                drag_off: (0.0, 0.0),
                drag_prev: (0.0, 0.0),
                drag_last: std::time::Instant::now(),
                drag_vel: (0.0, 0.0),
                dead: false,
                slide_vx: 0.0,
                burst_on_land: false,
                shooter: false,
                shooter_idx: -1,
                drop_start_y: cy,
            });
            below = Some(id);
            prev = Some((cy, r));
        }
        y = 0.0;
        let _ = y;
        self.mark_snowmen();
    }

    pub fn remove(&mut self, id: u32) {
        for b in &mut self.list {
            if b.id == id {
                b.dead = true;
            }
        }
    }

    pub fn remove_on_host_in_range(&mut self, host: Host, x0: f32, x1: f32) -> usize {
        let mut removed = 0;
        for b in &mut self.list {
            if !b.dead && !b.falling && !b.dragging && b.host == host && b.x >= x0 && b.x <= x1 {
                b.dead = true;
                b.decor = 0;
                removed += 1;
            }
        }
        // Upper balls of a shattered stack go with their base.
        let dead_ids: Vec<u32> = self
            .list
            .iter()
            .filter(|b| b.dead)
            .filter_map(|b| b.below)
            .collect();
        for id in dead_ids {
            if let Some(b) = self.list.iter_mut().find(|b| b.id == id) {
                b.dead = true;
            }
        }
        removed
    }

    fn trim_balls(&mut self) {
        while self.list.len() > MAX_BALLS {
            if let Some(pos) = self
                .list
                .iter()
                .position(|b| !b.falling && !b.dragging && b.decor == 0)
            {
                self.list.remove(pos);
            } else {
                break;
            }
        }
    }

    fn step_active(
        &mut self,
        cursor: (f32, f32),
        dx_cursor: f32,
        tracker: &WindowTracker,
        consume: &mut Vec<Consume>,
    ) {
        let Some(active) = self.active else { return };
        let Some(ai) = self.list.iter().position(|b| b.id == active) else {
            self.active = None;
            return;
        };
        if self.list[ai].falling
            || self.list[ai].below.is_some()
            || self.list[ai].dragging
            || self.list[ai].dead
        {
            self.active = None;
            return;
        }
        let (host, bx, br) = {
            let b = &self.list[ai];
            (b.host, b.x, b.r)
        };
        let Some(p) = tracker.pile(host) else {
            self.active = None;
            return;
        };
        let top_at = p.top_y - p.height_at(bx);
        let near = (cursor.1 - top_at).abs() < (br * 2.0 + 46.0).max(56.0)
            || (cursor.1 - self.list[ai].y).abs() < br * 2.0 + 24.0;
        if !near {
            self.active = None;
            return;
        }
        if dx_cursor.abs() < 0.5 {
            return;
        }

        let min_x = p.min_x;
        let max_x = p.min_x + p.width;
        let old_x = bx;
        let target = cursor.0.clamp(min_x - 2.0, max_x + 2.0);
        let moved = target - old_x;
        if moved.abs() > 0.01 {
            let frac = (0.6 * moved.abs() / (1.6 * br)).min(0.6);
            consume.push(Consume {
                ball: active,
                host,
                x0: old_x.min(target) - br * 0.8,
                x1: old_x.max(target) + br * 0.8,
                frac,
            });
            let dir = if moved > 0.0 { 1.0 } else { -1.0 };
            self.list[ai].x = target;
            push_ahead(&mut self.list, ai, old_x, dir, (min_x, max_x));
        }

        // Rolled past the edge: drop.
        if cursor.0 < min_x + 1.0 || cursor.0 > max_x - 1.0 {
            let dir = if cursor.0 < min_x + 1.0 { -1.0 } else { 1.0 };
            let b = &mut self.list[ai];
            b.x = if dir < 0.0 { min_x - 2.0 } else { max_x + 2.0 };
            b.falling = true;
            b.below = None;
            b.slide_vx = 0.0;
            b.vx = (dx_cursor * 20.0).clamp(-220.0, 220.0) + dir * 45.0;
            b.vy = 8.0;
            b.drop_start_y = b.y;
            self.active = None;
        }
    }

    fn pick_or_create(
        &mut self,
        cursor: (f32, f32),
        dx_cursor: f32,
        tracker: &WindowTracker,
        consume: &mut Vec<Consume>,
    ) {
        if dx_cursor.abs() < 0.5 || self.is_dragging() {
            return;
        }
        let Some((idx, top)) = tracker.hover_surface(cursor.0, cursor.1) else {
            return;
        };
        let host = tracker.host_for_index(idx);
        let Some(p) = tracker.pile(host) else { return };

        let mut nearest: Option<(usize, f32)> = None;
        for (i, b) in self.list.iter().enumerate() {
            if b.falling || b.below.is_some() || b.host != host || b.dead {
                continue;
            }
            let d = (b.x - cursor.0).abs();
            if d < b.r + 10.0 && nearest.map_or(true, |(_, bd)| d < bd) {
                nearest = Some((i, d));
            }
        }
        if let Some((i, _)) = nearest {
            self.active = Some(self.list[i].id);
            return;
        }

        if p.height_at(cursor.0) <= 1.5 {
            return;
        }
        let id = self.next_id;
        self.next_id += 1;
        let r = self.start_r;
        self.list.push(Ball {
            id,
            x: cursor.0,
            y: top - r + 1.5,
            r,
            host,
            falling: false,
            vx: 0.0,
            vy: 0.0,
            below: None,
            host_x: p.min_x,
            stack_dx: 0.0,
            decor: 0,
            dragging: false,
            drag_off: (0.0, 0.0),
            drag_prev: (0.0, 0.0),
            drag_last: std::time::Instant::now(),
            drag_vel: (0.0, 0.0),
            dead: false,
            slide_vx: 0.0,
            burst_on_land: false,
            shooter: false,
            shooter_idx: -1,
            drop_start_y: top - r + 1.5,
        });
        self.active = Some(id);
        let _ = consume;

        trim_balls_list(&mut self.list);
    }

    fn mark_snowmen(&mut self) {
        let old: Vec<u8> = self.list.iter().map(|b| b.decor).collect();
        for b in &mut self.list {
            b.decor = 0;
        }
        let index: HashMap<u32, usize> =
            self.list.iter().enumerate().map(|(i, b)| (b.id, i)).collect();
        for i in 0..self.list.len() {
            if self.list[i].below.is_some() || self.list[i].falling || self.list[i].dead {
                continue;
            }
            let mut chain = vec![self.list[i].id];
            loop {
                let last = *chain.last().unwrap();
                let next = self.list.iter().find(|b| b.below == Some(last)).map(|b| b.id);
                match next {
                    Some(id) => chain.push(id),
                    None => break,
                }
                if chain.len() > 8 {
                    break;
                }
            }
            if chain.len() >= 3 {
                if let Some(&j) = index.get(&chain[1]) {
                    self.list[j].decor = 2;
                }
                if let Some(&j) = index.get(&chain[2]) {
                    if old.get(j).copied() != Some(1) {
                        self.snowmen_built += 1;
                    }
                    self.list[j].decor = 1;
                }
            }
        }
    }
}

impl Ball {
    fn active_reset(&mut self) {
        self.below = None;
        self.burst_on_land = false;
        self.shooter = false;
    }
}

fn trim_balls_list(list: &mut Vec<Ball>) {
    while list.len() > MAX_BALLS {
        if let Some(pos) = list
            .iter()
            .position(|b| !b.falling && !b.dragging && b.decor == 0)
        {
            list.remove(pos);
        } else {
            break;
        }
    }
}

fn drop_ball(b: &mut Ball, vx: f32, vy: f32) {
    b.falling = true;
    b.below = None;
    b.slide_vx = 0.0;
    b.vx = vx;
    b.vy = vy.max(20.0);
    b.drop_start_y = b.y;
}

fn push_ahead(list: &mut [Ball], ai: usize, old_x: f32, dir: f32, bounds: (f32, f32)) {
    // Snapshot the candidates once, excluding the pusher itself, so a chain of
    // pushes can never loop back and make two balls flicker across the cursor.
    let mut ahead: Vec<usize> = (0..list.len())
        .filter(|&j| {
            j != ai
                && !list[j].falling
                && list[j].below.is_none()
                && !list[j].dead
                && list[j].host == list[ai].host
                && (list[j].x - old_x) * dir > 0.0
        })
        .collect();
    ahead.sort_by(|&a, &b| {
        (list[a].x - old_x)
            .abs()
            .partial_cmp(&(list[b].x - old_x).abs())
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    let mut pusher = ai;
    for j in ahead {
        let (px, pr) = (list[pusher].x, list[pusher].r);
        let need = px + dir * (pr + list[j].r);
        if (need - list[j].x) * dir <= 0.0 {
            break;
        }
        if need < bounds.0 || need > bounds.1 {
            let o = &mut list[j];
            o.x = need;
            o.falling = true;
            o.below = None;
            o.vx = dir * 140.0;
            o.vy = 25.0;
            o.drop_start_y = o.y;
            break;
        }
        list[j].x = need;
        pusher = j;
    }
}

/// Area the ball gains from the snow it picked up (mirrors the Swift version).
pub fn grow_radius(r: f32, collected: f32, max_r: f32) -> f32 {
    let area = std::f32::consts::PI * r * r + collected * COL_W * 0.8;
    (area / std::f32::consts::PI).sqrt().min(max_r)
}
