//! Minimal file logger.
//!
//! Debug builds always log next to the exe. Release builds are silent by
//! default; `--log` writes to `%LOCALAPPDATA%\SnowTale\snowtale.log` instead.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::time::Instant;

pub struct Log {
    file: Option<File>,
    start: Instant,
}

impl Log {
    pub fn new(enabled: bool) -> Self {
        let file = if enabled {
            let path = log_path();
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            OpenOptions::new().create(true).append(true).open(path).ok()
        } else {
            None
        };
        let mut log = Self {
            file,
            start: Instant::now(),
        };
        log.line("---- SnowTale Windows PoC started ----");
        log
    }

    pub fn line(&mut self, msg: &str) {
        let stamp = self.start.elapsed().as_secs_f32();
        let text = format!("[{stamp:9.3}] {msg}");
        println!("{text}");
        if let Some(f) = &mut self.file {
            let _ = writeln!(f, "{text}");
            let _ = f.flush();
        }
    }
}

fn log_path() -> PathBuf {
    if cfg!(debug_assertions) {
        std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join("snowtale.log")))
            .unwrap_or_else(|| PathBuf::from("snowtale.log"))
    } else {
        std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
            .join("SnowTale")
            .join("snowtale.log")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disabled_log_has_no_file() {
        let log = Log::new(false);
        assert!(log.file.is_none());
    }
}
