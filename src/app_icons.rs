//! Ultra-light bounded Windows app icon cache (`MAX_CACHED_ICONS = 32` x `16x16` BGRA = max 32 KiB).
//!
//! - Extracts icons strictly on-demand for visible top-5 hover card apps only.
//! - Premultiplies RGB by alpha so Direct2D `D2D1_ALPHA_MODE_PREMULTIPLIED` renders clean edges.
//! - Handles both 32-bit ARGB icons and legacy mask-only icons (`hbmMask`).
//! - Guarantees immediate `DestroyIcon` / `DeleteObject` / `DeleteDC` cleanup on every exit path.

use std::collections::HashMap;
use std::marker::PhantomData;
use std::time::{Duration, Instant};
use windows::core::PWSTR;
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, DeleteDC, DeleteObject, GetDIBits, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS, HDC,
};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_FORMAT,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Shell::{SHGetFileInfoW, SHFILEINFOW, SHGFI_ICON, SHGFI_SMALLICON};
use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, ICONINFO};

#[link(name = "ole32")]
extern "system" {
    fn CoInitializeEx(pv_reserved: *mut std::ffi::c_void, dw_co_init: u32) -> i32;
    fn CoUninitialize();
}

const COINIT_APARTMENTTHREADED: u32 = 0x2;
const COINIT_DISABLE_OLE1DDE: u32 = 0x4;

/// RAII STA COM initializer for threads calling Shell APIs (`SHGetFileInfoW`).
/// Only balances with `CoUninitialize` when `CoInitializeEx` returned `S_OK` (0) or `S_FALSE` (1).
/// Strictly `!Send + !Sync` (`PhantomData<*const ()>`) because COM apartments are thread-affine.
pub struct ComStaGuard {
    should_uninit: bool,
    _not_send_sync: PhantomData<*const ()>,
}

impl ComStaGuard {
    pub fn init() -> Self {
        let hr = unsafe {
            CoInitializeEx(
                std::ptr::null_mut(),
                COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE,
            )
        };
        Self {
            should_uninit: hr == 0 || hr == 1,
            _not_send_sync: PhantomData,
        }
    }
}

impl Drop for ComStaGuard {
    fn drop(&mut self) {
        if self.should_uninit {
            unsafe {
                CoUninitialize();
            }
        }
    }
}

pub const ICON_PX: usize = 16;
pub const ICON_BYTES: usize = ICON_PX * ICON_PX * 4;
const MAX_CACHED_ICONS: usize = 32;
const NEGATIVE_CACHE_TTL: Duration = Duration::from_secs(60);

struct CachedIcon {
    bgra_premul: Vec<u8>,
    last_used: u64,
}

enum IconEntry {
    Icon(CachedIcon),
    Missing { failed_at: Instant, last_used: u64 },
}

impl IconEntry {
    fn last_used(&self) -> u64 {
        match self {
            Self::Icon(c) => c.last_used,
            Self::Missing { last_used, .. } => *last_used,
        }
    }
}

/// LRU-bounded cache storing at most 32 premultiplied `16x16` BGRA icons (~32 KiB hard ceiling),
/// with a 60-second TTL on negative (`Missing`) entries so transient lock failures recover.
pub struct AppIconCache {
    entries: HashMap<String, IconEntry>,
    clock: u64,
}

impl Default for AppIconCache {
    fn default() -> Self {
        Self::new()
    }
}

impl AppIconCache {
    pub fn new() -> Self {
        Self {
            entries: HashMap::with_capacity(MAX_CACHED_ICONS),
            clock: 0,
        }
    }

    /// Warms the cache for `exe_path` if missing or expired (negative entry past 60 s TTL).
    pub fn warm(&mut self, exe_path: &str) {
        let _ = self.get_or_extract(exe_path);
    }

    /// Zero-allocation read-only lookup for already-warmed icon pixels (borrows directly).
    pub fn get_cached(&self, exe_path: &str) -> Option<&[u8]> {
        let key = exe_path.to_ascii_lowercase();
        match self.entries.get(&key) {
            Some(IconEntry::Icon(c)) => Some(&c.bgra_premul),
            _ => None,
        }
    }

    /// Returns cached premultiplied `16x16` BGRA pixels for `exe_path`, extracting on cache miss
    /// or once a negative cache entry's 60-second TTL has elapsed.
    pub fn get_or_extract(&mut self, exe_path: &str) -> Option<&[u8]> {
        let key = exe_path.to_ascii_lowercase();
        let hit_state = match self.entries.get(&key) {
            Some(IconEntry::Icon(_)) => Some(true),
            Some(IconEntry::Missing { failed_at, .. }) => {
                if failed_at.elapsed() < NEGATIVE_CACHE_TTL {
                    Some(false)
                } else {
                    None // expired negative entry -> retry extraction
                }
            }
            None => None,
        };
        if let Some(has_icon) = hit_state {
            self.clock = self.clock.wrapping_add(1);
            let tick = self.clock;
            match self.entries.get_mut(&key) {
                Some(IconEntry::Icon(entry)) if has_icon => {
                    entry.last_used = tick;
                    return Some(&entry.bgra_premul);
                }
                Some(IconEntry::Missing { last_used, .. }) => {
                    *last_used = tick;
                    return None;
                }
                _ => return None,
            }
        }

        let extracted = extract_small_icon_bgra_premul(exe_path);
        self.insert_raw(&key, extracted);
        match self.entries.get(&key) {
            Some(IconEntry::Icon(c)) => Some(&c.bgra_premul),
            _ => None,
        }
    }

    fn insert_raw(&mut self, key: &str, pixels: Option<Vec<u8>>) {
        self.clock = self.clock.wrapping_add(1);
        let tick = self.clock;
        if self.entries.len() >= MAX_CACHED_ICONS && !self.entries.contains_key(key) {
            let victim = self
                .entries
                .iter()
                .min_by_key(|(_, v)| v.last_used())
                .map(|(k, _)| k.clone());
            if let Some(vk) = victim {
                self.entries.remove(&vk);
            }
        }
        let val = match pixels {
            Some(p) => IconEntry::Icon(CachedIcon {
                bgra_premul: p,
                last_used: tick,
            }),
            None => IconEntry::Missing {
                failed_at: Instant::now(),
                last_used: tick,
            },
        };
        self.entries.insert(key.to_string(), val);
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.entries.len()
    }
}

/// Resolves a process PID's full executable path (`PROCESS_QUERY_LIMITED_INFORMATION`).
pub fn resolve_process_exe_path(pid: u32) -> Option<String> {
    if pid <= 4 {
        return None;
    }
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()? };
    let mut buf = [0u16; 512];
    let mut len = buf.len() as u32;
    let ok = unsafe {
        QueryFullProcessImageNameW(handle, PROCESS_NAME_FORMAT(0), PWSTR(buf.as_mut_ptr()), &mut len)
    };
    unsafe {
        let _ = CloseHandle(handle);
    }
    ok.ok()?;
    let slice = &buf[..(len as usize).min(buf.len())];
    let path = String::from_utf16_lossy(slice);
    (!path.is_empty()).then_some(path)
}

/// Converts raw top-down BGRA pixels into premultiplied BGRA.
/// When all alpha bytes are 0 and a 1-bit `mask_bgra` DIB is supplied (black = opaque, white = transparent),
/// reconstructs alpha from the mask first so legacy Windows icons render crisply.
pub(crate) fn premultiply_icon_pixels(
    color_bgra: &mut [u8],
    mask_bgra: Option<&[u8]>,
) {
    let any_alpha = color_bgra.as_chunks::<4>().0.iter().any(|px| px[3] != 0);
    if !any_alpha {
        if let Some(mask) = mask_bgra {
            for (cpx, mpx) in color_bgra
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(mask.as_chunks::<4>().0.iter())
            {
                // In AND mask images, 0 (black) means drawn/opaque, 255 (white) means transparent.
                cpx[3] = if mpx[0] > 127 && mpx[1] > 127 && mpx[2] > 127 {
                    0
                } else {
                    255
                };
            }
        } else {
            for cpx in color_bgra.as_chunks_mut::<4>().0 {
                cpx[3] = 255;
            }
        }
    }
    for px in color_bgra.as_chunks_mut::<4>().0 {
        let a = px[3] as u32;
        if a == 0 {
            px[0] = 0;
            px[1] = 0;
            px[2] = 0;
        } else if a < 255 {
            px[0] = ((px[0] as u32 * a + 127) / 255) as u8;
            px[1] = ((px[1] as u32 * a + 127) / 255) as u8;
            px[2] = ((px[2] as u32 * a + 127) / 255) as u8;
        }
    }
}

fn extract_small_icon_bgra_premul(exe_path: &str) -> Option<Vec<u8>> {
    let wide: Vec<u16> = exe_path.encode_utf16().chain(std::iter::once(0)).collect();
    let mut shfi = SHFILEINFOW::default();
    let ret = unsafe {
        SHGetFileInfoW(
            windows::core::PCWSTR(wide.as_ptr()),
            windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES(0),
            Some(&mut shfi),
            std::mem::size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_SMALLICON,
        )
    };
    if ret == 0 || shfi.hIcon.is_invalid() {
        return None;
    }
    let hicon = shfi.hIcon;

    let mut info = ICONINFO::default();
    let got_info = unsafe { GetIconInfo(hicon, &mut info) }.is_ok();
    let result = if got_info {
        let hdc = unsafe { CreateCompatibleDC(HDC::default()) };
        if hdc.is_invalid() {
            None
        } else {
            let mut bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: ICON_PX as i32,
                    biHeight: -(ICON_PX as i32), // top-down
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                bmiColors: [Default::default()],
            };

            // Legacy monochrome icons store 16x32 AND+XOR stacked in hbmMask; return None so the
            // renderer uses its crisp vector glyph instead of drawing a raw AND mask.
            if info.hbmColor.is_invalid() || info.hbmColor.0.is_null() {
                unsafe {
                    let _ = DeleteDC(hdc);
                }
                None
            } else {
                let mut pixels = vec![0u8; ICON_BYTES];
                let scan = unsafe {
                    GetDIBits(
                        hdc,
                        info.hbmColor,
                        0,
                        ICON_PX as u32,
                        Some(pixels.as_mut_ptr().cast()),
                        &mut bmi,
                        DIB_RGB_COLORS,
                    )
                };
                let mask_buf = if !info.hbmMask.is_invalid()
                    && pixels.as_chunks::<4>().0.iter().all(|px| px[3] == 0)
                {
                    let mut m = vec![0u8; ICON_BYTES];
                    let mscan = unsafe {
                        GetDIBits(
                            hdc,
                            info.hbmMask,
                            0,
                            ICON_PX as u32,
                            Some(m.as_mut_ptr().cast()),
                            &mut bmi,
                            DIB_RGB_COLORS,
                        )
                    };
                    (mscan > 0).then_some(m)
                } else {
                    None
                };

                unsafe {
                    let _ = DeleteDC(hdc);
                }
                if scan > 0 {
                    premultiply_icon_pixels(&mut pixels, mask_buf.as_deref());
                    Some(pixels)
                } else {
                    None
                }
            }
        }
    } else {
        None
    };

    unsafe {
        if !info.hbmColor.is_invalid() && !info.hbmColor.0.is_null() {
            let _ = DeleteObject(info.hbmColor);
        }
        if !info.hbmMask.is_invalid() && !info.hbmMask.0.is_null() {
            let _ = DeleteObject(info.hbmMask);
        }
        let _ = DestroyIcon(hicon);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn premultiply_bgra_and_mask_fallback() {
        // 32-bit semi-transparent pixel
        let mut argb = [200u8, 100, 50, 128, 255, 255, 255, 0];
        premultiply_icon_pixels(&mut argb, None);
        assert_eq!(argb[3], 128);
        assert!((argb[0] as i32 - 100).abs() <= 1);
        assert_eq!(&argb[4..8], &[0, 0, 0, 0]);

        // Legacy mask-only icon (all alpha 0): pixel 0 opaque (mask=0), pixel 1 transparent (mask=255)
        let mut color = [10u8, 20, 30, 0, 40, 50, 60, 0];
        let mask = [0u8, 0, 0, 0, 255, 255, 255, 0];
        premultiply_icon_pixels(&mut color, Some(&mask));
        assert_eq!(&color[0..4], &[10, 20, 30, 255]);
        assert_eq!(&color[4..8], &[0, 0, 0, 0]);
    }

    #[test]
    fn icon_cache_enforces_32_entry_lru_cap() {
        let mut cache = AppIconCache::new();
        for i in 0..40 {
            let k = format!("c:\\app\\p{i}.exe");
            cache.insert_raw(&k, Some(vec![0u8; ICON_BYTES]));
        }
        assert_eq!(cache.len(), MAX_CACHED_ICONS);
        assert!(!cache.entries.contains_key("c:\\app\\p0.exe"));
        assert!(cache.entries.contains_key("c:\\app\\p39.exe"));
    }

    #[test]
    fn negative_icon_cache_entries_respect_ttl_and_com_guard_is_safe() {
        let _guard = ComStaGuard::init();
        let mut cache = AppIconCache::new();
        let key = "c:\\nonexistent\\missing_app.exe";
        // Fresh negative entry is cached.
        assert!(cache.get_or_extract(key).is_none());
        assert!(matches!(
            cache.entries.get(key),
            Some(IconEntry::Missing { .. })
        ));
        // Backdate failed_at past 60 s TTL and verify retry runs cleanly.
        if let Some(IconEntry::Missing { failed_at, .. }) = cache.entries.get_mut(key) {
            *failed_at = Instant::now()
                .checked_sub(NEGATIVE_CACHE_TTL + Duration::from_secs(5))
                .unwrap_or_else(Instant::now);
        }
        assert!(cache.get_or_extract(key).is_none());
        if let Some(IconEntry::Missing { failed_at, .. }) = cache.entries.get(key) {
            assert!(failed_at.elapsed() < Duration::from_secs(5));
        } else {
            panic!("expected refreshed Missing entry");
        }
    }
}
