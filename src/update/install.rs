//! Replace the running executable and relaunch it.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

const RENAME_ATTEMPTS: usize = 10;
const RENAME_DELAY: Duration = Duration::from_millis(50);
const STALE_AGE: Duration = Duration::from_secs(7 * 24 * 60 * 60);

#[derive(Debug, Clone)]
pub struct InstallTarget {
    pub exe_path: PathBuf,
    /// Where the old executable lived before the update.
    pub old_exe_path: PathBuf,
    pub new_path: PathBuf,
    pub old_path: PathBuf,
}

const STABLE_ASSET_NAME: &str = "SnowTale-Windows-x64.exe";

fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_default();
    name.push(suffix);
    path.with_file_name(name)
}

/// Older releases shipped as `SnowTale-Windows-vX.Y.Z-x64.exe`; newer ones use
/// the stable `SnowTale-Windows-x64.exe`. When updating an old versioned copy,
/// move it to the stable name once so the file name no longer goes stale.
fn target_exe_path(exe_path: &Path, verified: &Path) -> PathBuf {
    let verified_name = verified.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let Some(current_name) = exe_path.file_name().and_then(|n| n.to_str()) else {
        return exe_path.to_path_buf();
    };
    let versioned = current_name.starts_with("SnowTale-Windows-v")
        && current_name.ends_with("-x64.exe");
    if verified_name == STABLE_ASSET_NAME && versioned {
        let stable = exe_path.with_file_name(STABLE_ASSET_NAME);
        if !stable.exists() {
            return stable;
        }
    }
    exe_path.to_path_buf()
}

pub fn install_at(exe_path: &Path, verified: &Path) -> Result<InstallTarget, String> {
    let target_path = target_exe_path(exe_path, verified);
    let new_path = sibling(&target_path, ".new");
    let old_path = sibling(&target_path, ".old");

    std::fs::copy(verified, &new_path)
        .map_err(|e| format!("copy {} to {}: {e}", verified.display(), new_path.display()))?;

    let _ = std::fs::remove_file(&old_path);
    if let Err(error) = rename_retry(exe_path, &old_path) {
        let _ = std::fs::remove_file(&new_path);
        return Err(format!(
            "cannot rename {} to {}: {error}",
            exe_path.display(),
            old_path.display()
        ));
    }

    if let Err(error) = std::fs::rename(&new_path, &target_path) {
        let restore = std::fs::rename(&old_path, exe_path);
        let _ = std::fs::remove_file(&new_path);
        return Err(match restore {
            Ok(()) => format!("cannot move new exe into place: {error}; old exe restored"),
            Err(restore_error) => format!(
                "cannot move new exe into place: {error}; restoring old exe also failed: {restore_error}"
            ),
        });
    }

    Ok(InstallTarget {
        exe_path: target_path,
        old_exe_path: exe_path.to_path_buf(),
        new_path,
        old_path,
    })
}

pub fn install(verified: &Path) -> Result<InstallTarget, String> {
    let exe = std::env::current_exe().map_err(|e| format!("current_exe: {e}"))?;
    install_at(&exe, verified)
}

pub fn rollback(target: &InstallTarget) -> Result<(), String> {
    if !target.old_path.exists() {
        return Err(format!(
            "no rollback copy at {}",
            target.old_path.display()
        ));
    }
    let _ = std::fs::remove_file(&target.exe_path);
    std::fs::rename(&target.old_path, &target.old_exe_path)
        .map_err(|e| format!("rollback {}: {e}", target.old_path.display()))
}

pub fn spawn_new(target: &InstallTarget, args: &[OsString]) -> Result<(), String> {
    let dir = target
        .exe_path
        .parent()
        .unwrap_or_else(|| Path::new("."));
    let mut command = std::process::Command::new(&target.exe_path);
    command.args(args);
    command.arg("--after-update");
    command.current_dir(dir);
    command
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("spawn {}: {e}", target.exe_path.display()))
}

pub fn cleanup_old_current() {
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::fs::remove_file(sibling(&exe, ".old"));
    }
}

pub fn cleanup_stale(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let now = SystemTime::now();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !(name.ends_with(".part") || name.ends_with(".new")) {
            continue;
        }
        let stale = entry
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|modified| now.duration_since(modified).ok())
            .is_some_and(|age| age > STALE_AGE);
        if stale {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

fn rename_retry(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut last = None;
    for attempt in 0..RENAME_ATTEMPTS {
        match std::fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(error) => {
                last = Some(error);
                if attempt + 1 < RENAME_ATTEMPTS {
                    std::thread::sleep(RENAME_DELAY);
                }
            }
        }
    }
    Err(last.unwrap())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT: AtomicU64 = AtomicU64::new(0);

    fn temp_dir() -> PathBuf {
        let n = NEXT.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "snowtale-install-{}-{n}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write(path: &Path, data: &[u8]) {
        std::fs::write(path, data).unwrap();
    }

    #[test]
    fn install_at_replaces_and_keeps_old() {
        let dir = temp_dir();
        let exe = dir.join("snowtale-win.exe");
        let verified = dir.join("verified.exe");
        write(&exe, b"old");
        write(&verified, b"new");

        let target = install_at(&exe, &verified).unwrap();
        assert_eq!(std::fs::read(&exe).unwrap(), b"new");
        assert_eq!(std::fs::read(&target.old_path).unwrap(), b"old");
        assert!(!target.new_path.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn install_at_works_in_path_with_spaces() {
        let dir = temp_dir().join("snow tale 测试");
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("snowtale-win.exe");
        let verified = dir.join("verified.exe");
        write(&exe, b"old");
        write(&verified, b"new");

        let target = install_at(&exe, &verified).unwrap();
        assert_eq!(std::fs::read(&exe).unwrap(), b"new");
        assert_eq!(std::fs::read(&target.old_path).unwrap(), b"old");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn install_at_missing_source_keeps_exe() {
        let dir = temp_dir();
        let exe = dir.join("snowtale-win.exe");
        write(&exe, b"old");
        let missing = dir.join("missing.exe");

        assert!(install_at(&exe, &missing).is_err());
        assert_eq!(std::fs::read(&exe).unwrap(), b"old");
        assert!(!dir.join("snowtale-win.exe.new").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn install_at_migrates_versioned_release_name() {
        let dir = temp_dir();
        let updates = dir.join("updates");
        std::fs::create_dir_all(&updates).unwrap();
        let old_exe = dir.join("SnowTale-Windows-v0.1.2-x64.exe");
        let verified = updates.join("SnowTale-Windows-x64.exe");
        write(&old_exe, b"old");
        write(&verified, b"new");

        let target = install_at(&old_exe, &verified).unwrap();
        let stable = dir.join("SnowTale-Windows-x64.exe");
        assert_eq!(target.exe_path, stable);
        assert_eq!(target.old_exe_path, old_exe);
        assert_eq!(std::fs::read(&stable).unwrap(), b"new");
        assert!(!old_exe.exists());
        assert_eq!(std::fs::read(&target.old_path).unwrap(), b"old");

        rollback(&target).unwrap();
        assert_eq!(std::fs::read(&old_exe).unwrap(), b"old");
        assert!(!stable.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn install_at_keeps_custom_exe_name() {
        let dir = temp_dir();
        let exe = dir.join("MySnowTale.exe");
        let verified = dir.join("SnowTale-Windows-x64.exe");
        write(&exe, b"old");
        write(&verified, b"new");

        let target = install_at(&exe, &verified).unwrap();
        assert_eq!(target.exe_path, exe);
        assert_eq!(std::fs::read(&exe).unwrap(), b"new");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rollback_restores_original() {
        let dir = temp_dir();
        let exe = dir.join("snowtale-win.exe");
        let verified = dir.join("verified.exe");
        write(&exe, b"old");
        write(&verified, b"new");

        let target = install_at(&exe, &verified).unwrap();
        rollback(&target).unwrap();
        assert_eq!(std::fs::read(&exe).unwrap(), b"old");
        assert!(!target.old_path.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
