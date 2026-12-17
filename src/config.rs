//! User settings and daily stat counters, persisted under
//! `%LOCALAPPDATA%\SnowTale\settings.ini` and `stats.ini`.

use std::fs;
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    pub snow_count: usize,
    pub snow_size_scale: f32,
    pub wind_bias: f32,
    pub drift_depth: f32,
    pub snow_on_windows: bool,
    pub auto_clear: bool,
    pub snowballs_enabled: bool,
    pub buddies_enabled: bool,
    pub buddy_counts: [u8; 4],
    pub plow_style: u8,
    pub plow_speed: f32,
    pub sweep_interval: f32,
    pub garlands_enabled: bool,
    pub garland_preset: u8,
    pub garland_twinkle: f32,
    pub trees_enabled: bool,
    pub santa_enabled: bool,
    pub reindeer_interval: f32,
    pub show_over_fullscreen: bool,
    pub save_battery: bool,
    pub screensaver_idle_secs: u32,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            snow_count: 500,
            snow_size_scale: 1.0,
            wind_bias: 0.0,
            drift_depth: 24.0,
            snow_on_windows: true,
            auto_clear: true,
            snowballs_enabled: true,
            buddies_enabled: true,
            buddy_counts: [1, 1, 1, 1],
            plow_style: 0,
            plow_speed: 1.0,
            sweep_interval: 180.0,
            garlands_enabled: true,
            garland_preset: 0,
            garland_twinkle: 0.45,
            trees_enabled: true,
            santa_enabled: true,
            reindeer_interval: 180.0,
            show_over_fullscreen: true,
            save_battery: false,
            screensaver_idle_secs: 0,
        }
    }
}

impl Config {
    pub fn clamp(&mut self) {
        self.snow_count = self.snow_count.clamp(20, 2000);
        self.snow_size_scale = self.snow_size_scale.clamp(0.55, 1.65);
        self.wind_bias = self.wind_bias.clamp(-1.0, 1.0);
        self.drift_depth = self.drift_depth.clamp(10.0, 48.0);
        for c in &mut self.buddy_counts {
            *c = (*c).min(3);
        }
        self.plow_style %= 4;
        self.plow_speed = self.plow_speed.clamp(0.5, 2.2);
        self.sweep_interval = self.sweep_interval.clamp(30.0, 600.0);
        self.garland_preset %= 4;
        self.garland_twinkle = self.garland_twinkle.clamp(0.0, 1.0);
        self.reindeer_interval = self.reindeer_interval.clamp(30.0, 1800.0);
        if !matches!(self.screensaver_idle_secs, 0 | 30 | 60 | 180 | 300 | 600) {
            self.screensaver_idle_secs = 0;
        }
    }

    pub fn effective_flakes(&self, base: usize) -> usize {
        let n = if self.snow_count == 0 { base } else { self.snow_count };
        if self.save_battery {
            n.min(140)
        } else {
            n
        }
    }

    pub fn to_ini(&self) -> String {
        let mut s = String::new();
        macro_rules! line {
            ($k:expr, $v:expr) => {
                s.push_str(&format!("{}={}\n", $k, $v));
            };
        }
        line!("snow_count", self.snow_count);
        line!("snow_size_scale", self.snow_size_scale);
        line!("wind_bias", self.wind_bias);
        line!("drift_depth", self.drift_depth);
        line!("snow_on_windows", self.snow_on_windows);
        line!("auto_clear", self.auto_clear);
        line!("snowballs_enabled", self.snowballs_enabled);
        line!("buddies_enabled", self.buddies_enabled);
        line!(
            "buddy_counts",
            self.buddy_counts
                .iter()
                .map(|c| c.to_string())
                .collect::<Vec<_>>()
                .join(",")
        );
        line!("plow_style", self.plow_style);
        line!("plow_speed", self.plow_speed);
        line!("sweep_interval", self.sweep_interval);
        line!("garlands_enabled", self.garlands_enabled);
        line!("garland_preset", self.garland_preset);
        line!("garland_twinkle", self.garland_twinkle);
        line!("trees_enabled", self.trees_enabled);
        line!("santa_enabled", self.santa_enabled);
        line!("reindeer_interval", self.reindeer_interval);
        line!("show_over_fullscreen", self.show_over_fullscreen);
        line!("save_battery", self.save_battery);
        line!("screensaver_idle_secs", self.screensaver_idle_secs);
        s
    }

    pub fn from_ini(text: &str) -> Self {
        let mut cfg = Self::default();
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let (k, v) = (k.trim(), v.trim());
            let b = |v: &str| matches!(v, "true" | "1" | "yes" | "on");
            match k {
                "snow_count" => {
                    if let Ok(n) = v.parse() {
                        cfg.snow_count = n;
                    }
                }
                "snow_size_scale" => {
                    if let Ok(n) = v.parse() {
                        cfg.snow_size_scale = n;
                    }
                }
                "wind_bias" => {
                    if let Ok(n) = v.parse() {
                        cfg.wind_bias = n;
                    }
                }
                "drift_depth" => {
                    if let Ok(n) = v.parse() {
                        cfg.drift_depth = n;
                    }
                }
                "snow_on_windows" => cfg.snow_on_windows = b(v),
                "auto_clear" => cfg.auto_clear = b(v),
                "snowballs_enabled" => cfg.snowballs_enabled = b(v),
                "buddies_enabled" => cfg.buddies_enabled = b(v),
                "buddy_counts" => {
                    for (i, part) in v.split(',').take(4).enumerate() {
                        if let Ok(n) = part.trim().parse::<u8>() {
                            cfg.buddy_counts[i] = n;
                        }
                    }
                }
                "plow_style" => {
                    if let Ok(n) = v.parse() {
                        cfg.plow_style = n;
                    }
                }
                "plow_speed" => {
                    if let Ok(n) = v.parse() {
                        cfg.plow_speed = n;
                    }
                }
                "sweep_interval" => {
                    if let Ok(n) = v.parse() {
                        cfg.sweep_interval = n;
                    }
                }
                "garlands_enabled" => cfg.garlands_enabled = b(v),
                "garland_preset" => {
                    if let Ok(n) = v.parse() {
                        cfg.garland_preset = n;
                    }
                }
                "garland_twinkle" => {
                    if let Ok(n) = v.parse() {
                        cfg.garland_twinkle = n;
                    }
                }
                "trees_enabled" => cfg.trees_enabled = b(v),
                "santa_enabled" => cfg.santa_enabled = b(v),
                "reindeer_interval" => {
                    if let Ok(n) = v.parse() {
                        cfg.reindeer_interval = n;
                    }
                }
                "show_over_fullscreen" => cfg.show_over_fullscreen = b(v),
                "save_battery" => cfg.save_battery = b(v),
                "screensaver_idle_secs" => {
                    if let Ok(n) = v.parse() {
                        cfg.screensaver_idle_secs = n;
                    }
                }
                _ => {}
            }
        }
        cfg.clamp();
        cfg
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DailyStats {
    pub day: String,
    pub flakes_today: u32,
    pub snowmen_built: u32,
    pub plow_trips: u32,
}

impl DailyStats {
    pub fn to_ini(&self) -> String {
        format!(
            "day={}\nflakes_today={}\nsnowmen_built={}\nplow_trips={}\n",
            self.day, self.flakes_today, self.snowmen_built, self.plow_trips
        )
    }

    pub fn from_ini(text: &str) -> Self {
        let mut s = Self::default();
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let (k, v) = (k.trim(), v.trim());
            match k {
                "day" => s.day = v.to_string(),
                "flakes_today" => {
                    if let Ok(n) = v.parse() {
                        s.flakes_today = n;
                    }
                }
                "snowmen_built" => {
                    if let Ok(n) = v.parse() {
                        s.snowmen_built = n;
                    }
                }
                "plow_trips" => {
                    if let Ok(n) = v.parse() {
                        s.plow_trips = n;
                    }
                }
                _ => {}
            }
        }
        s
    }

    pub fn roll_day(&mut self, today: &str) {
        if self.day != today {
            self.day = today.to_string();
            self.flakes_today = 0;
        }
    }

    pub fn add_flakes(&mut self, today: &str, n: u32) {
        self.roll_day(today);
        self.flakes_today = self.flakes_today.saturating_add(n);
    }

    pub fn add_snowman(&mut self, today: &str) {
        self.roll_day(today);
        self.snowmen_built = self.snowmen_built.saturating_add(1);
    }

    pub fn add_plow_trip(&mut self, today: &str) {
        self.roll_day(today);
        self.plow_trips = self.plow_trips.saturating_add(1);
    }
}

/// Current local date as `YYYY-MM-DD`.
pub fn today_key() -> String {
    let st = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    format!("{:04}-{:02}-{:02}", st.wYear, st.wMonth, st.wDay)
}

pub fn app_data_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("SnowTale")
}

pub fn settings_path() -> PathBuf {
    app_data_dir().join("settings.ini")
}

pub fn stats_path() -> PathBuf {
    app_data_dir().join("stats.ini")
}

pub fn exe_path_for_autostart() -> PathBuf {
    std::env::current_exe().unwrap_or_else(|_| PathBuf::from("SnowTale.exe"))
}

pub fn load_config() -> Config {
    fs::read_to_string(settings_path())
        .map(|t| Config::from_ini(&t))
        .unwrap_or_default()
}

pub fn save_config(cfg: &Config) {
    let path = settings_path();
    if let Some(dir) = path.parent() {
        let _ = fs::create_dir_all(dir);
    }
    let _ = fs::write(path, cfg.to_ini());
}

pub fn load_stats(today: &str) -> DailyStats {
    let mut s = fs::read_to_string(stats_path())
        .map(|t| DailyStats::from_ini(&t))
        .unwrap_or_default();
    s.roll_day(today);
    s
}

pub fn save_stats(s: &DailyStats) {
    let path = stats_path();
    if let Some(dir) = path.parent() {
        let _ = fs::create_dir_all(dir);
    }
    let _ = fs::write(path, s.to_ini());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_roundtrip_and_clamp() {
        let mut cfg = Config::default();
        cfg.snow_count = 750;
        cfg.wind_bias = -0.4;
        cfg.buddy_counts = [2, 0, 1, 3];
        cfg.plow_style = 2;
        cfg.garland_preset = 3;
        cfg.trees_enabled = false;
        let parsed = Config::from_ini(&cfg.to_ini());
        assert_eq!(parsed, cfg);
        let bad = Config::from_ini(
            "snow_count=99999\nwind_bias=5\nbuddy_counts=9,2,0,1\nplow_style=7\ngarland_preset=9\nsave_battery=true\n",
        );
        assert_eq!(bad.snow_count, 2000);
        assert_eq!(bad.wind_bias, 1.0);
        assert_eq!(bad.buddy_counts, [3, 2, 0, 1]);
        assert_eq!(bad.plow_style, 3);
        assert_eq!(bad.garland_preset, 1);
        assert_eq!(bad.effective_flakes(500), 140);
    }

    #[test]
    fn daily_stats_roll_over_and_persist() {
        let mut s = DailyStats::default();
        s.add_flakes("2026-12-17", 5);
        s.add_snowman("2026-12-17");
        s.add_plow_trip("2026-12-17");
        assert_eq!(s.flakes_today, 5);
        assert_eq!(s.snowmen_built, 1);
        let parsed = DailyStats::from_ini(&s.to_ini());
        assert_eq!(parsed, s);
        s.roll_day("2026-12-18");
        assert_eq!(s.flakes_today, 0);
        assert_eq!(s.snowmen_built, 1);
    }
}
