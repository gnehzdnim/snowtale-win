//! SHA-256 via the Windows CNG API (`bcrypt.dll`).

use std::fs::File;
use std::io::Read;
use std::path::Path;

use windows::core::PCWSTR;
use windows::Win32::Security::Cryptography::{
    BCryptCloseAlgorithmProvider, BCryptCreateHash, BCryptDestroyHash, BCryptFinishHash,
    BCryptHashData, BCryptOpenAlgorithmProvider, BCRYPT_ALG_HANDLE, BCRYPT_HASH_HANDLE,
    BCRYPT_OPEN_ALGORITHM_PROVIDER_FLAGS, BCRYPT_SHA256_ALGORITHM,
};

pub struct Sha256 {
    alg: BCRYPT_ALG_HANDLE,
    hash: BCRYPT_HASH_HANDLE,
}

impl Sha256 {
    pub fn new() -> Result<Self, String> {
        let mut alg = BCRYPT_ALG_HANDLE::default();
        let status = unsafe {
            BCryptOpenAlgorithmProvider(
                &mut alg,
                BCRYPT_SHA256_ALGORITHM,
                PCWSTR::null(),
                BCRYPT_OPEN_ALGORITHM_PROVIDER_FLAGS(0),
            )
        };
        if status.is_err() {
            return Err(format!("BCryptOpenAlgorithmProvider: 0x{:08X}", status.0));
        }

        let mut hash = BCRYPT_HASH_HANDLE::default();
        let status = unsafe { BCryptCreateHash(alg, &mut hash, None, None, 0) };
        if status.is_err() {
            unsafe {
                let _ = BCryptCloseAlgorithmProvider(alg, 0);
            }
            return Err(format!("BCryptCreateHash: 0x{:08X}", status.0));
        }

        Ok(Self { alg, hash })
    }

    pub fn update(&mut self, data: &[u8]) -> Result<(), String> {
        let status = unsafe { BCryptHashData(self.hash, data, 0) };
        if status.is_err() {
            return Err(format!("BCryptHashData: 0x{:08X}", status.0));
        }
        Ok(())
    }

    pub fn finish_hex(self) -> Result<String, String> {
        let mut out = [0u8; 32];
        let status = unsafe { BCryptFinishHash(self.hash, &mut out, 0) };
        if status.is_err() {
            return Err(format!("BCryptFinishHash: 0x{:08X}", status.0));
        }
        Ok(hex(&out))
    }
}

impl Drop for Sha256 {
    fn drop(&mut self) {
        unsafe {
            if !self.hash.0.is_null() {
                let _ = BCryptDestroyHash(self.hash);
            }
            if !self.alg.0.is_null() {
                let _ = BCryptCloseAlgorithmProvider(self.alg, 0);
            }
        }
    }
}

pub fn sha256_hex(data: &[u8]) -> Result<String, String> {
    let mut hasher = Sha256::new()?;
    hasher.update(data)?;
    hasher.finish_hex()
}

pub fn verify_file(path: &Path, expected_size: u64, expected_hex: &str) -> Result<(), String> {
    let metadata = std::fs::metadata(path)
        .map_err(|e| format!("cannot stat {}: {e}", path.display()))?;
    if metadata.len() != expected_size {
        return Err(format!(
            "size mismatch for {}: expected {expected_size}, got {}",
            path.display(),
            metadata.len()
        ));
    }

    let expected = expected_hex
        .strip_prefix("sha256:")
        .or_else(|| expected_hex.strip_prefix("SHA256:"))
        .unwrap_or(expected_hex);

    let mut file =
        File::open(path).map_err(|e| format!("cannot open {}: {e}", path.display()))?;
    let mut hasher = Sha256::new()?;
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|e| format!("read {}: {e}", path.display()))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n])?;
    }
    let actual = hasher.finish_hex()?;
    if actual.eq_ignore_ascii_case(expected) {
        Ok(())
    } else {
        Err(format!(
            "hash mismatch for {}: expected {expected}, got {actual}",
            path.display()
        ))
    }
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT: AtomicU64 = AtomicU64::new(0);

    fn temp_file(bytes: &[u8]) -> std::path::PathBuf {
        let n = NEXT.fetch_add(1, Ordering::SeqCst);
        let path = std::env::temp_dir().join(format!(
            "snowtale-sha-test-{}-{n}.bin",
            std::process::id()
        ));
        let mut f = std::fs::File::create(&path).unwrap();
        f.write_all(bytes).unwrap();
        path
    }

    #[test]
    fn hashes_empty_input() {
        assert_eq!(
            sha256_hex(b"").unwrap(),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }

    #[test]
    fn hashes_abc() {
        assert_eq!(
            sha256_hex(b"abc").unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn incremental_matches_one_shot() {
        let data = b"the quick brown fox jumps over the lazy dog";
        let one = sha256_hex(data).unwrap();
        let mut h = Sha256::new().unwrap();
        h.update(&data[..10]).unwrap();
        h.update(&data[10..25]).unwrap();
        h.update(&data[25..]).unwrap();
        assert_eq!(h.finish_hex().unwrap(), one);
    }

    #[test]
    fn verify_file_accepts_matching() {
        let path = temp_file(b"abc");
        let ok = verify_file(
            &path,
            3,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
        );
        let _ = std::fs::remove_file(&path);
        assert!(ok.is_ok(), "{ok:?}");
    }

    #[test]
    fn verify_file_rejects_size() {
        let path = temp_file(b"abc");
        let err = verify_file(
            &path,
            4,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
        );
        let _ = std::fs::remove_file(&path);
        assert!(err.is_err());
    }

    #[test]
    fn verify_file_hash_mismatch() {
        let path = temp_file(b"abc");
        let err = verify_file(&path, 3, &"0".repeat(64));
        let _ = std::fs::remove_file(&path);
        assert!(err.is_err());
    }
}
