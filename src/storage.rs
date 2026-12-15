//! Atomic, durable file persistence with `.bak` recovery for all JSON state files.
//!
//! Uses Win32 `MoveFileExW` (`MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH`) with short
//! retry backoff to survive transient antivirus / indexer sharing locks on Windows.

use serde::de::DeserializeOwned;
use serde::Serialize;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Storage::FileSystem::{
    MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MOVE_FILE_FLAGS,
};

const RETRY_COUNT: usize = 3;
const RETRY_BACKOFF: Duration = Duration::from_millis(25);

static TMP_SEQ: AtomicU64 = AtomicU64::new(1);

/// Appends `suffix` directly onto the file name (e.g. `days.json` -> `days.json.bak`).
fn append_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut os = OsString::from(path.as_os_str());
    os.push(suffix);
    PathBuf::from(os)
}

/// Path of the backup copy kept beside `path` (`<path>.bak`).
pub fn backup_path(path: &Path) -> PathBuf {
    append_suffix(path, ".bak")
}

/// Path where a corrupt primary file is quarantined when recovered (`<path>.corrupt`).
pub fn corrupt_path(path: &Path) -> PathBuf {
    append_suffix(path, ".corrupt")
}

/// Session IDs are embedded into `sessions/<id>.json`; accept only non-empty ASCII `[A-Za-z0-9_-]`.
pub fn is_valid_session_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn win32_err_to_io(err: windows::core::Error) -> io::Error {
    let hr = err.code().0 as u32;
    // Standard FACILITY_WIN32 HRESULT (0x8007xxxx) carries the raw Win32 error in the low 16 bits.
    if (hr & 0xFFFF_0000) == 0x8007_0000 {
        io::Error::from_raw_os_error((hr & 0xFFFF) as i32)
    } else {
        io::Error::other(err.to_string())
    }
}

fn move_file_replace_with_retry(src: &Path, dst: &Path, write_through: bool) -> io::Result<()> {
    let src_w = HSTRING::from(src.as_os_str());
    let dst_w = HSTRING::from(dst.as_os_str());
    let flags = if write_through {
        MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH
    } else {
        MOVEFILE_REPLACE_EXISTING
    };
    let flags: MOVE_FILE_FLAGS = flags;

    let mut last_err = None;
    for attempt in 0..=RETRY_COUNT {
        let res = unsafe { MoveFileExW(PCWSTR(src_w.as_ptr()), PCWSTR(dst_w.as_ptr()), flags) };
        match res {
            Ok(()) => return Ok(()),
            Err(e) => {
                last_err = Some(win32_err_to_io(e));
                if attempt < RETRY_COUNT {
                    std::thread::sleep(RETRY_BACKOFF);
                }
            }
        }
    }
    Err(last_err.unwrap_or_else(|| io::Error::other("MoveFileExW failed")))
}

/// Atomically and durably writes `bytes` to `path`:
/// 1. Write to `<path>.tmp.<pid>.<seq>`, `sync_all()`, and close handle.
/// 2. Best-effort copy existing non-empty `path` to `<path>.bak`.
/// 3. Atomically replace `path` via `MoveFileExW` (`MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH`)
///    with retry backoff.
pub fn atomic_write_bytes(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }

    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = append_suffix(path, &format!(".tmp.{}.{}", std::process::id(), seq));

    {
        let mut f = File::create(&tmp)?;
        if let Err(e) = f.write_all(bytes).and_then(|()| f.sync_all()) {
            drop(f);
            let _ = fs::remove_file(&tmp);
            return Err(e);
        }
    }

    if fs::metadata(path).map(|m| m.len() > 0).unwrap_or(false) {
        let bak = backup_path(path);
        let _ = fs::copy(path, &bak);
    }

    if let Err(e) = move_file_replace_with_retry(&tmp, path, true) {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(())
}

/// Atomically writes compact JSON to `path`.
pub fn atomic_write_json<T: Serialize>(path: &Path, value: &T) -> io::Result<()> {
    let bytes = serde_json::to_vec(value)
        .map_err(|e| io::Error::new(ErrorKind::InvalidData, e))?;
    atomic_write_bytes(path, &bytes)
}

/// Atomically writes pretty-printed JSON to `path`.
pub fn atomic_write_json_pretty<T: Serialize>(path: &Path, value: &T) -> io::Result<()> {
    let bytes = serde_json::to_vec_pretty(value)
        .map_err(|e| io::Error::new(ErrorKind::InvalidData, e))?;
    atomic_write_bytes(path, &bytes)
}

fn read_string_with_retry(path: &Path) -> io::Result<String> {
    let mut last_err = None;
    for attempt in 0..=RETRY_COUNT {
        match fs::read_to_string(path) {
            Ok(s) => return Ok(s),
            Err(e) if e.kind() == ErrorKind::NotFound => return Err(e),
            Err(e) => {
                last_err = Some(e);
                if attempt < RETRY_COUNT {
                    std::thread::sleep(RETRY_BACKOFF);
                }
            }
        }
    }
    Err(last_err.unwrap_or_else(|| io::Error::other("read failed")))
}

/// Reads and deserializes JSON from `path` with `.bak` fallback:
/// - `NotFound` -> `Ok(None)` (fresh state, file has not been created yet).
/// - Read or parse failure -> attempts `<path>.bak`; if `.bak` succeeds after a parse error,
///   quarantines the corrupt primary to `<path>.corrupt` and returns `Ok(Some(bak_value))`.
/// - Returns `Err` only when `path` exists (or cannot be accessed) and neither `path` nor `.bak`
///   can be read and parsed — so callers never silently wipe history on transient locks or corruption.
pub fn read_json_with_fallback<T: DeserializeOwned>(path: &Path) -> io::Result<Option<T>> {
    let bak = backup_path(path);
    match read_string_with_retry(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(io_err) => {
            if let Ok(bak_raw) = read_string_with_retry(&bak) {
                if let Ok(val) = serde_json::from_str::<T>(&bak_raw) {
                    return Ok(Some(val));
                }
            }
            Err(io_err)
        }
        Ok(raw) => match serde_json::from_str::<T>(&raw) {
            Ok(val) => Ok(Some(val)),
            Err(parse_err) => {
                if let Ok(bak_raw) = read_string_with_retry(&bak) {
                    if let Ok(val) = serde_json::from_str::<T>(&bak_raw) {
                        let corrupt = corrupt_path(path);
                        let _ = move_file_replace_with_retry(path, &corrupt, false);
                        return Ok(Some(val));
                    }
                }
                Err(io::Error::new(ErrorKind::InvalidData, parse_err))
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::{Deserialize, Serialize};

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    struct Sample {
        count: u32,
        label: String,
    }

    fn temp_dir(name: &str) -> PathBuf {
        let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "strom-widget-storage-{}-{}-{}",
            name,
            std::process::id(),
            seq
        ));
        let _ = fs::create_dir_all(&dir);
        dir
    }

    #[test]
    fn missing_file_returns_none() {
        let dir = temp_dir("missing");
        let path = dir.join("nope.json");
        let res: Option<Sample> = read_json_with_fallback(&path).expect("not found is Ok(None)");
        assert!(res.is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn atomic_write_creates_backup_on_overwrite() {
        let dir = temp_dir("backup");
        let path = dir.join("state.json");
        let first = Sample {
            count: 1,
            label: "first".to_string(),
        };
        let second = Sample {
            count: 2,
            label: "second".to_string(),
        };

        atomic_write_json(&path, &first).expect("first write");
        assert!(!backup_path(&path).exists());

        atomic_write_json(&path, &second).expect("second write");
        assert!(backup_path(&path).exists());

        let loaded: Sample = read_json_with_fallback(&path)
            .expect("read")
            .expect("some");
        assert_eq!(loaded, second);

        let bak_loaded: Sample =
            serde_json::from_str(&fs::read_to_string(backup_path(&path)).unwrap()).unwrap();
        assert_eq!(bak_loaded, first);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_primary_recovers_from_bak_and_quarantines_corrupt() {
        let dir = temp_dir("recover");
        let path = dir.join("days.json");
        let good = Sample {
            count: 42,
            label: "history".to_string(),
        };
        atomic_write_json(&path, &good).expect("write good");
        atomic_write_json(&path, &good).expect("write good again to populate .bak");

        // Corrupt primary file in place.
        fs::write(&path, b"{truncated-json").expect("corrupt primary");

        let recovered: Sample = read_json_with_fallback(&path)
            .expect("recovers via .bak")
            .expect("some");
        assert_eq!(recovered, good);
        assert!(corrupt_path(&path).exists());
        assert_eq!(
            fs::read_to_string(corrupt_path(&path)).unwrap(),
            "{truncated-json"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_primary_without_bak_returns_error() {
        let dir = temp_dir("corrupt_no_bak");
        let path = dir.join("days.json");
        fs::write(&path, b"not valid json").expect("write corrupt");

        let res: io::Result<Option<Sample>> = read_json_with_fallback(&path);
        assert!(res.is_err());
        assert_eq!(res.unwrap_err().kind(), ErrorKind::InvalidData);
        // Primary is still untouched on disk.
        assert!(path.exists());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn session_id_validation() {
        assert!(is_valid_session_id("2026-11-18T13-09-04-425Z"));
        assert!(is_valid_session_id("abc_123-XYZ"));
        assert!(!is_valid_session_id(""));
        assert!(!is_valid_session_id(".."));
        assert!(!is_valid_session_id("../settings"));
        assert!(!is_valid_session_id(r"..\settings"));
        assert!(!is_valid_session_id("foo/bar"));
        assert!(!is_valid_session_id("foo.json"));
        assert!(!is_valid_session_id("with space"));
    }

    #[test]
    fn atomic_write_pretty_creates_nested_parent_directories() {
        let dir = temp_dir("nested_pretty");
        let path = dir.join("deep").join("sub").join("settings.json");
        let val = Sample {
            count: 7,
            label: "nested".to_string(),
        };
        atomic_write_json_pretty(&path, &val).expect("pretty write");
        let raw = fs::read_to_string(&path).unwrap();
        assert!(raw.contains('\n'), "pretty JSON should be multi-line");
        let loaded: Sample = read_json_with_fallback(&path).unwrap().unwrap();
        assert_eq!(loaded, val);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn empty_truncated_primary_recovers_from_bak_and_quarantines() {
        let dir = temp_dir("empty_primary");
        let path = dir.join("current.json");
        let good = Sample {
            count: 99,
            label: "power-cut-safe".to_string(),
        };
        atomic_write_json(&path, &good).expect("write 1");
        atomic_write_json(&path, &good).expect("write 2 -> .bak");
        // Simulate NTFS zero-length truncation after sudden power loss.
        fs::write(&path, b"").expect("truncate primary");

        let recovered: Sample = read_json_with_fallback(&path)
            .expect("recovers via .bak")
            .expect("some");
        assert_eq!(recovered, good);
        assert!(corrupt_path(&path).exists());
        let _ = fs::remove_dir_all(&dir);
    }
}
