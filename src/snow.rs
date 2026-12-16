//! Snowflake simulation: three depth layers, wind sway, wrap-around.

use crate::windows::{Landing, WindowTracker, GROUND_INDEX};

const TAU: f32 = std::f32::consts::TAU;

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
    /// Half-size of the sprite in pixels (soft edge extends a bit beyond).
    pub radius: f32,
    pub speed: f32,
    pub opacity: f32,
    phase: f32,
    sway: f32,
    sway_freq: f32,
    layer: u8,
    /// Cell in the 4x4 snowflake sprite sheet.
    pub sprite: u8,
}

pub struct SnowField {
    pub width: f32,
    pub height: f32,
    flakes: Vec<Flake>,
    wind: f32,
    scale: f32,
    rng: Rng,
    time: f32,
}

impl SnowField {
    pub fn new(width: f32, height: f32, count: usize, seed: u64) -> Self {
        let mut rng = Rng::new(seed);
        let scale = (height / 1080.0).clamp(0.6, 2.5);
        let mut flakes = Vec::with_capacity(count);
        let far = (count as f32 * 0.55) as usize;
        let mid = (count as f32 * 0.30) as usize;
        for i in 0..count {
            let layer = if i < far {
                0
            } else if i < far + mid {
                1
            } else {
                2
            };
            flakes.push(Self::make_flake(&mut rng, layer, width, height, scale, true));
        }
        Self {
            width,
            height,
            flakes,
            wind: 9.0 * scale,
            scale,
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

    fn make_flake(
        rng: &mut Rng,
        layer: u8,
        width: f32,
        height: f32,
        scale: f32,
        anywhere: bool,
    ) -> Flake {
        let (radius, speed, opacity, sway, sway_freq) = match layer {
            0 => (
                rng.range(0.6, 1.5) * scale,
                rng.range(18.0, 42.0) * scale,
                rng.range(0.22, 0.5),
                rng.range(5.0, 14.0) * scale,
                rng.range(0.4, 1.0),
            ),
            1 => (
                rng.range(1.5, 3.1) * scale,
                rng.range(42.0, 78.0) * scale,
                rng.range(0.42, 0.72),
                rng.range(10.0, 24.0) * scale,
                rng.range(0.5, 1.3),
            ),
            _ => (
                rng.range(3.1, 6.2) * scale,
                rng.range(78.0, 145.0) * scale,
                rng.range(0.68, 0.98),
                rng.range(16.0, 38.0) * scale,
                rng.range(0.6, 1.6),
            ),
        };
        Flake {
            x: rng.unit() * width,
            y: if anywhere {
                rng.unit() * height
            } else {
                -radius - rng.unit() * 40.0
            },
            radius,
            speed,
            opacity,
            phase: rng.unit() * TAU,
            sway,
            sway_freq,
            layer,
            sprite: (rng.unit() * 16.0) as u8 & 15,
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
        for f in &mut self.flakes {
            f.phase += f.sway_freq * dt;
            f.x += (self.wind + f.phase.sin() * f.sway) * dt;
            f.y += f.speed * dt;

            // Far/mid flakes settle on window tops; the near layer falls in
            // front of everything and only lands on the ground.
            if let Some(t) = tracker {
                let hit = if f.layer < 2 {
                    t.surface_at(f.x, f.y)
                } else {
                    t.ground_at(f.x, f.y).map(|top| (GROUND_INDEX, top))
                };
                if let Some((window, top)) = hit {
                    if f.y + f.radius >= top {
                        // The default flake count is 500 (half of the original
                        // 1000), so each landing deposits twice as much snow to
                        // keep pile growth at the same pace.
                        landings.push(Landing {
                            window,
                            x: f.x,
                            amount: (0.18 + f.radius * 0.06) * 2.0,
                        });
                        *f = Self::make_flake(
                            &mut self.rng,
                            f.layer,
                            self.width,
                            self.height,
                            self.scale,
                            false,
                        );
                        continue;
                    }
                }
            }

            if f.y - f.radius > self.height {
                *f = Self::make_flake(
                    &mut self.rng,
                    f.layer,
                    self.width,
                    self.height,
                    self.scale,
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
