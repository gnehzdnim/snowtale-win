//! Snowflake simulation: three depth layers, wind sway, wrap-around.

use crate::windows::{Landing, WindowTracker, GROUND_INDEX};

const TAU: f32 = std::f32::consts::TAU;
/// Global scaling for how much pile height each landed flake adds.
const DEPOSIT_SCALE: f32 = 0.7;

/// A tiny deterministic xorshift RNG so the PoC has no external crates.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    pub fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    /// Uniform in [0, 1).
    pub fn unit(&mut self) -> f32 {
        (self.next_u64() >> 40) as f32 / (1u64 << 24) as f32
    }

    pub fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.unit()
    }
}

#[derive(Clone, Copy)]
pub struct Flake {
    pub x: f32,
    pub y: f32,
    /// Base size in the original's units (2.0..8.2); the renderer derives the
    /// visual diameter from this.
    pub size: f32,
    pub speed: f32,
    pub opacity: f32,
    pub phase: f32,
    sway: f32,
    sway_freq: f32,
    pub layer: u8,
    /// Cell in the 4x4 snowflake sprite sheet.
    pub sprite: u8,
    /// Crystal flake: drawn from the sprite sheet, twinkles and leaves a warm
    /// glint when it lands.
    pub sparkle: bool,
    /// Falls in front of windows (small far-layer flakes only) and lands on
    /// the ground rather than on window tops.
    pub in_front: bool,
    wind_factor: f32,
}

pub struct SnowField {
    pub width: f32,
    pub height: f32,
    flakes: Vec<Flake>,
    scale: f32,
    size_scale: f32,
    wind_bias: f32,
    fall_speed: f32,
    gust_scale: f32,
    rng: Rng,
    time: f32,
}

impl SnowField {
    pub fn new(width: f32, height: f32, count: usize, seed: u64) -> Self {
        let mut rng = Rng::new(seed);
        let scale = (height / 1080.0).clamp(0.6, 2.5);
        // Heavier snow falls faster and gusts harder, like the original's
        // intensity curve (40...950 flakes).
        let intensity = ((count as f32 - 40.0) / 910.0).clamp(0.0, 1.0);
        let fall_speed = 1.15 + intensity * 1.95;
        let gust_scale = 0.75 + intensity * 1.10;
        let mut flakes = Vec::with_capacity(count);
        let far = (count as f32 * 0.28) as usize;
        let mid = (count as f32 * 0.34) as usize;
        for i in 0..count {
            let layer = if i < far {
                0
            } else if i < far + mid {
                1
            } else {
                2
            };
            flakes.push(Self::make_flake(
                &mut rng,
                layer,
                width,
                height,
                scale,
                1.0,
                fall_speed,
                true,
            ));
        }
        Self {
            width,
            height,
            flakes,
            scale,
            size_scale: 1.0,
            wind_bias: 0.0,
            fall_speed,
            gust_scale,
            rng,
            time: 0.0,
        }
    }

    pub fn len(&self) -> usize {
        self.flakes.len()
    }

    pub fn flakes(&self) -> &[Flake] {
        &self.flakes
    }

    pub fn set_count(&mut self, count: usize) {
        if count == self.flakes.len() {
            return;
        }
        let old_fall = self.fall_speed;
        let intensity = ((count as f32 - 40.0) / 910.0).clamp(0.0, 1.0);
        self.fall_speed = 1.15 + intensity * 1.95;
        self.gust_scale = 0.75 + intensity * 1.10;
        let ratio = self.fall_speed / old_fall;
        for f in &mut self.flakes {
            f.speed *= ratio;
        }
        if count < self.flakes.len() {
            self.flakes.truncate(count);
            return;
        }
        let extra = count - self.flakes.len();
        for _ in 0..extra {
            let r = self.rng.unit();
            let layer = if r < 0.28 {
                0
            } else if r < 0.62 {
                1
            } else {
                2
            };
            let f = Self::make_flake(
                &mut self.rng,
                layer,
                self.width,
                self.height,
                self.scale,
                self.size_scale,
                self.fall_speed,
                true,
            );
            self.flakes.push(f);
        }
    }

    pub fn set_size_scale(&mut self, s: f32) {
        let s = s.clamp(0.55, 1.65);
        if (s - self.size_scale).abs() < 0.001 {
            return;
        }
        let ratio = s / self.size_scale;
        self.size_scale = s;
        for f in &mut self.flakes {
            f.size *= ratio;
        }
    }

    pub fn set_wind_bias(&mut self, b: f32) {
        self.wind_bias = b.clamp(-1.0, 1.0);
    }

    #[allow(clippy::too_many_arguments)]
    fn make_flake(
        rng: &mut Rng,
        layer: u8,
        width: f32,
        height: f32,
        scale: f32,
        size_scale: f32,
        fall_speed: f32,
        anywhere: bool,
    ) -> Flake {
        let (size_range, speed_range, opacity_range, sway_range, freq_range, wind_factor) =
            match layer {
                0 => (
                    (2.0, 3.3),
                    (24.0, 40.0),
                    (0.36, 0.56),
                    (5.0, 10.0),
                    (0.4, 1.0),
                    0.5,
                ),
                1 => (
                    (3.4, 5.2),
                    (44.0, 70.0),
                    (0.65, 0.85),
                    (9.0, 16.0),
                    (0.5, 1.3),
                    0.85,
                ),
                _ => (
                    (5.2, 8.2),
                    (75.0, 115.0),
                    (0.88, 1.0),
                    (14.0, 24.0),
                    (0.6, 1.6),
                    1.15,
                ),
            };
        let size = rng.range(size_range.0, size_range.1) * scale * size_scale;
        let speed = rng.range(speed_range.0, speed_range.1) * scale * fall_speed;
        let opacity = rng.range(opacity_range.0, opacity_range.1);
        let sway = rng.range(sway_range.0, sway_range.1) * scale;
        let sway_freq = rng.range(freq_range.0, freq_range.1);
        let mid_roll = rng.unit();
        let near_roll = rng.unit();
        let sparkle = (layer == 2 && near_roll < 0.75) || (layer == 1 && mid_roll < 0.35);
        let in_front = layer == 0 && rng.unit() < 0.45;
        Flake {
            x: rng.unit() * width,
            y: if anywhere {
                rng.unit() * height
            } else {
                -size * 2.2 - rng.unit() * 40.0
            },
            size,
            speed,
            opacity,
            phase: rng.unit() * TAU,
            sway,
            sway_freq,
            layer,
            sprite: (rng.unit() * 16.0) as u8 & 15,
            sparkle,
            in_front,
            wind_factor,
        }
    }

    pub fn resize(&mut self, width: f32, height: f32) {
        if width <= 0.0 || height <= 0.0 {
            return;
        }
        self.width = width;
        self.height = height;
        for f in &mut self.flakes {
            f.x = f.x.min(width);
            f.y = f.y.min(height);
        }
    }

    pub fn update(
        &mut self,
        dt: f32,
        tracker: Option<&WindowTracker>,
        landings: &mut Vec<Landing>,
    ) {
        self.time += dt;
        let gust = (14.0 * (self.time * 0.11).sin()
            + 9.0 * (self.time * 0.37 + 1.3).sin()
            + 6.0 * (self.time * 0.9 + 0.4).sin())
            * self.gust_scale
            * self.scale;
        for f in &mut self.flakes {
            let prev_y = f.y;
            f.phase += f.sway_freq * dt;
            let wind = (self.wind_bias * 150.0 * self.scale + gust) * f.wind_factor;
            f.x += (wind + f.phase.sin() * f.sway) * dt;
            f.y += f.speed * dt;

            if let Some(t) = tracker {
                // Probe from the previous height so a fast flake can't tunnel
                // through a window top in one frame.
                let hit = if f.in_front {
                    t.ground_at(f.x, prev_y).map(|top| (GROUND_INDEX, top))
                } else {
                    t.surface_at(f.x, prev_y)
                };
                if let Some((window, top)) = hit {
                    if f.y + f.size >= top {
                        landings.push(Landing {
                            window,
                            x: f.x,
                            y: top,
                            // Keep pile growth close to the previous pace for
                            // half the original flake count.
                            amount: (0.18 + f.size * 0.0353) * 2.0 * DEPOSIT_SCALE,
                            sparkle: f.sparkle,
                        });
                        *f = Self::make_flake(
                            &mut self.rng,
                            f.layer,
                            self.width,
                            self.height,
                            self.scale,
                            self.size_scale,
                            self.fall_speed,
                            false,
                        );
                        continue;
                    }
                }
                // Flakes that fall behind a window disappear there; only the
                // small front-layer fraction keeps falling over the desktop.
                if !f.in_front && t.hides_flakes(f.x, f.y) {
                    *f = Self::make_flake(
                        &mut self.rng,
                        f.layer,
                        self.width,
                        self.height,
                        self.scale,
                        self.size_scale,
                        self.fall_speed,
                        false,
                    );
                    continue;
                }
            }

            if f.y - f.size * 2.2 > self.height {
                *f = Self::make_flake(
                    &mut self.rng,
                    f.layer,
                    self.width,
                    self.height,
                    self.scale,
                    self.size_scale,
                    self.fall_speed,
                    false,
                );
            } else if f.x < -20.0 {
                f.x += self.width + 40.0;
            } else if f.x > self.width + 20.0 {
                f.x -= self.width + 40.0;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::windows::{Pile, TrackedWindow};
    use windows::Win32::Foundation::{HWND, RECT};

    fn tracker_with_pile() -> WindowTracker {
        let mut p = Pile::new(0.0, 300.0, 400.0, 50.0);
        for h in p.heights.iter_mut() {
            *h = 10.0;
        }
        let mut t = WindowTracker::new(30.0);
        t.windows.push(TrackedWindow {
            hwnd: HWND(1 as *mut std::ffi::c_void),
            rect: RECT {
                left: 0,
                top: 300,
                right: 400,
                bottom: 500,
            },
            z: 0,
            collect: true,
            pile: Some(p),
        });
        t
    }

    #[test]
    fn snow_layers_follow_far_mid_near_split() {
        let field = SnowField::new(1920.0, 1080.0, 1000, 42);
        let mut counts = [0usize; 3];
        for f in field.flakes() {
            counts[f.layer as usize] += 1;
        }
        assert_eq!(counts, [280, 340, 380]);
    }

    #[test]
    fn sparkle_and_front_fractions_follow_layer_rules() {
        let field = SnowField::new(1920.0, 1080.0, 1000, 7);
        let flakes = field.flakes();
        let far: Vec<&Flake> = flakes.iter().filter(|f| f.layer == 0).collect();
        let mid: Vec<&Flake> = flakes.iter().filter(|f| f.layer == 1).collect();
        let near: Vec<&Flake> = flakes.iter().filter(|f| f.layer == 2).collect();
        assert!(far.iter().all(|f| !f.sparkle), "far layer is soft grain only");
        let mid_sparkle = mid.iter().filter(|f| f.sparkle).count();
        let near_sparkle = near.iter().filter(|f| f.sparkle).count();
        assert!(mid_sparkle > 40 && mid_sparkle < 180, "mid sparkle {mid_sparkle}");
        assert!(near_sparkle > 200 && near_sparkle < 360, "near sparkle {near_sparkle}");
        assert!(flakes.iter().filter(|f| f.in_front).all(|f| f.layer == 0));
        let front_count = far.iter().filter(|f| f.in_front).count();
        assert!(front_count > 70 && front_count < 190, "front count {front_count}");
    }

    #[test]
    fn heavy_snow_falls_faster_than_light_snow() {
        let light = SnowField::new(1920.0, 1080.0, 40, 1);
        let heavy = SnowField::new(1920.0, 1080.0, 950, 1);
        let avg = |f: &SnowField| {
            f.flakes().iter().map(|x| x.speed).sum::<f32>() / f.flakes().len() as f32
        };
        assert!(
            avg(&heavy) > avg(&light) * 1.6,
            "light={} heavy={}",
            avg(&light),
            avg(&heavy)
        );
    }

    #[test]
    fn non_front_flakes_vanish_behind_window_bodies() {
        let tracker = tracker_with_pile();
        let mut field = SnowField::new(800.0, 600.0, 1, 3);
        {
            let f = &mut field.flakes[0];
            f.x = 150.0;
            f.y = 350.0;
            f.in_front = false;
            f.speed = 10.0;
            f.layer = 1;
            f.sparkle = false;
        }
        let mut landings = Vec::new();
        field.update(0.016, Some(&tracker), &mut landings);
        assert!(
            field.flakes[0].y < 0.0,
            "flake inside window should respawn above screen, y={}",
            field.flakes[0].y
        );
        assert!(landings.is_empty());
    }

    #[test]
    fn maximized_backdrop_windows_do_not_hide_flakes() {
        let mut tracker = tracker_with_pile();
        tracker.windows[0].collect = false;
        tracker.windows[0].pile = None;
        let mut field = SnowField::new(800.0, 600.0, 1, 3);
        {
            let f = &mut field.flakes[0];
            f.x = 150.0;
            f.y = 350.0;
            f.in_front = false;
            f.speed = 10.0;
            f.layer = 1;
            f.sparkle = false;
        }
        let mut landings = Vec::new();
        field.update(0.016, Some(&tracker), &mut landings);
        assert!(
            field.flakes[0].y > 350.0,
            "snow should keep falling over a maximized backdrop window"
        );
    }

    #[test]
    fn front_flakes_pass_through_windows() {
        let tracker = tracker_with_pile();
        let mut field = SnowField::new(800.0, 600.0, 1, 3);
        {
            let f = &mut field.flakes[0];
            f.x = 150.0;
            f.y = 350.0;
            f.in_front = true;
            f.speed = 10.0;
            f.layer = 0;
            f.size = 2.0;
        }
        let mut landings = Vec::new();
        field.update(0.016, Some(&tracker), &mut landings);
        assert!(field.flakes[0].y > 350.0, "front flake keeps falling through window");
        assert!(landings.is_empty());
    }

    #[test]
    fn crystal_flake_landing_emits_glint_flag_and_surface_y() {
        let tracker = tracker_with_pile();
        let mut field = SnowField::new(800.0, 600.0, 1, 3);
        {
            let f = &mut field.flakes[0];
            f.x = 150.0;
            f.y = 288.0;
            f.speed = 200.0;
            f.size = 3.0;
            f.layer = 2;
            f.sparkle = true;
            f.in_front = false;
        }
        let mut landings = Vec::new();
        field.update(0.016, Some(&tracker), &mut landings);
        assert_eq!(landings.len(), 1, "expected one landing");
        assert!(landings[0].sparkle, "crystal landing should request a glint");
        assert!((landings[0].y - 290.0).abs() < 0.1);
    }

    #[test]
    fn live_config_updates_count_and_size() {
        let mut field = SnowField::new(800.0, 600.0, 50, 5);
        assert_eq!(field.len(), 50);
        field.set_count(80);
        assert_eq!(field.len(), 80);
        field.set_count(30);
        assert_eq!(field.len(), 30);
        let before: Vec<f32> = field.flakes().iter().map(|f| f.size).collect();
        field.set_size_scale(1.5);
        for (f, b) in field.flakes().iter().zip(before) {
            assert!((f.size - b * 1.5).abs() < 0.001);
        }
        field.set_size_scale(0.55);
        assert!((field.size_scale - 0.55).abs() < 0.001);
    }

    #[test]
    fn wind_bias_pushes_flakes_sideways() {
        let mut field = SnowField::new(800.0, 600.0, 100, 9);
        field.set_wind_bias(1.0);
        // Zero out gust phase by starting at t=0: sin(0)=0, sin(1.3)>0, sin(0.4)>0 so bias dominates strongly.
        for f in &mut field.flakes {
            f.x = 400.0;
            f.sway = 0.0;
            f.phase = 0.0;
        }
        let mut landings = Vec::new();
        field.update(0.1, None, &mut landings);
        let avg_dx: f32 = field
            .flakes()
            .iter()
            .map(|f| f.x - 400.0)
            .sum::<f32>()
            / field.len() as f32;
        assert!(avg_dx > 3.0, "avg dx {avg_dx}");
    }
}
