//! Minimal file logger (the release build has no console).

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::time::Instant;

pub struct Log {
    file: Option<File>,
    start: Instant,
}

impl Log {
    pub fn new() -> Self {
        let path = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join("snowtale.log")))
            .unwrap_or_else(|| std::path::PathBuf::from("snowtale.log"));
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .ok();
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
