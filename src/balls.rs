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
    dead: bool,
}

pub struct Balls {
    pub list: Vec<Ball>,
    active: Option<u32>,
    next_id: u32,
    prev_cursor: (f32, f32),
    start_r: f32,
    max_r: f32,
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
            if b.falling {
                continue;
            }
            if let Host::Window(h) = b.host {
                if shaken.contains(&h) {
                    drop_ball(b, 0.0);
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
        self.mark_snowmen();
        self.list.retain(|b| !b.dead);
    }

    fn step_falling(&mut self, tracker: &WindowTracker, dt: f32, height: f32) {
        let n = self.list.len();
        for i in 0..n {
            if !self.list[i].falling {
                continue;
            }
            {
                let b = &mut self.list[i];
                b.vy += GRAVITY * dt;
                b.x += b.vx * dt;
                b.y += b.vy * dt;
            }
            let (x, y, r) = {
                let b = &self.list[i];
                (b.x, b.y, b.r)
            };
            if y - r > height {
                self.list[i].dead = true;
                continue;
            }

            // Land on top of a resting ball -> stack.
            let mut onto: Option<(u32, f32, f32, f32, Host)> = None;
            for j in 0..n {
                if j == i {
                    continue;
                }
                let o = &self.list[j];
                if o.falling || o.dead {
                    continue;
                }
                if (x - o.x).abs() > (o.r + r) * 0.85 {
                    continue;
                }
                let top = o.y - o.r;
                if y + r >= top - 1.0 && y + r <= top + 12.0 {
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
                b.stack_dx = (x - ox).clamp(-or * 0.5, or * 0.5);
                b.x = ox + b.stack_dx;
                b.y = oy - or - r + 2.0;
                b.host = host;
                continue;
            }

            // Land on a snow surface.
            if let Some((idx, top)) = tracker.surface_at(x, y) {
                if y + r >= top {
                    let host = tracker.host_for_index(idx);
                    let b = &mut self.list[i];
                    b.falling = false;
                    b.vx = 0.0;
                    b.vy = 0.0;
                    b.below = None;
                    b.y = top - r + 1.5;
                    b.host = host;
                    b.host_x = tracker.pile(host).map(|p| p.min_x).unwrap_or(0.0);
                }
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

        // Grabbing an upper ball unstacks everything above it.
        if self.list[i].below.is_some() {
            let mut todo = vec![id];
            while let Some(cur) = todo.pop() {
                let above: Vec<u32> = self
                    .list
                    .iter()
                    .filter(|b| b.below == Some(cur))
                    .map(|b| b.id)
                    .collect();
                for aid in above {
                    if let Some(j) = self.list.iter().position(|b| b.id == aid) {
                        let b = &mut self.list[j];
                        b.below = None;
                        b.falling = true;
                        b.dragging = false;
                        b.vx = 0.0;
                        b.vy = 25.0;
                    }
                    todo.push(aid);
                }
            }
            self.list[i].below = None;
        }

        let b = &mut self.list[i];
        b.dragging = true;
        b.falling = false;
        b.drag_off = (b.x - pos.0, b.y - pos.1);
        b.drag_prev = pos;
        b.drag_last = std::time::Instant::now();
        b.drag_vel = (0.0, 0.0);
        self.active = None;
        true
    }

    pub fn drag_to(&mut self, pos: (f32, f32)) {
        for b in &mut self.list {
            if !b.dragging {
                continue;
            }
            let now = std::time::Instant::now();
            let dt = now.duration_since(b.drag_last).as_secs_f32().max(0.001);
            b.drag_vel = (
                (pos.0 - b.drag_prev.0) / dt,
                (pos.1 - b.drag_prev.1) / dt,
            );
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
            b.vx = (b.drag_vel.0 * 0.5).clamp(-600.0, 600.0);
            b.vy = (b.drag_vel.1 * 0.5).clamp(-400.0, 400.0);
            any = true;
        }
        any
    }

    pub fn grow(&mut self, id: u32, collected: f32) {
        if let Some(b) = self.list.iter_mut().find(|b| b.id == id) {
            b.r = grow_radius(b.r, collected, self.max_r);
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
        if self.list[ai].falling || self.list[ai].below.is_some() || self.list[ai].dragging {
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
            b.vx = (dx_cursor * 20.0).clamp(-220.0, 220.0) + dir * 45.0;
            b.vy = 8.0;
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
            if b.falling || b.below.is_some() || b.host != host {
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
        });
        self.active = Some(id);
        let _ = consume;

        if self.list.len() > MAX_BALLS {
            // Drop the oldest ball that is not part of a stack.
            if let Some(pos) = self
                .list
                .iter()
                .position(|b| b.below.is_none() && !b.falling)
            {
                self.list.remove(pos);
            }
        }
    }

    fn mark_snowmen(&mut self) {
        for b in &mut self.list {
            b.decor = 0;
        }
        let index: HashMap<u32, usize> =
            self.list.iter().enumerate().map(|(i, b)| (b.id, i)).collect();
        for i in 0..self.list.len() {
            if self.list[i].below.is_some() || self.list[i].falling {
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
                    self.list[j].decor = 1;
                }
            }
        }
    }
}

fn drop_ball(b: &mut Ball, vx: f32) {
    b.falling = true;
    b.below = None;
    b.vx = vx;
    b.vy = 20.0;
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
