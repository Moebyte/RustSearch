//! Native Windows Shell Icon Extractor (`SHGetFileInfoW` -> 32x32 PNG data URL) with in-memory cache.
//! Caches by extension for regular files, and by full path for `.exe`/`.lnk`/`.ico`/`.url`.

use std::collections::HashMap;
use std::path::Path;

use base64::Engine as _;
use parking_lot::Mutex;
use windows::core::PCWSTR;
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
};
use windows::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL, FILE_FLAGS_AND_ATTRIBUTES,
};
use windows::Win32::UI::Shell::{
    SHGetFileInfoW, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON, SHGFI_USEFILEATTRIBUTES,
};
use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, DrawIconEx, DI_NORMAL, HICON};

pub struct IconCache {
    cache: Mutex<HashMap<String, Option<String>>>,
}

impl IconCache {
    pub fn new() -> Self {
        Self {
            cache: Mutex::new(HashMap::with_capacity(256)),
        }
    }

    pub fn get_data_url(&self, path: &str, is_dir: bool) -> Option<String> {
        let key = cache_key(path, is_dir);
        if let Some(cached) = self.cache.lock().get(&key) {
            return cached.clone();
        }

        let extracted = extract_shell_icon_png(path, is_dir);
        let mut guard = self.cache.lock();
        if guard.len() > 800 {
            guard.clear();
        }
        guard.insert(key, extracted.clone());
        extracted
    }
}

fn cache_key(path: &str, is_dir: bool) -> String {
    if is_dir {
        return "__dir__".to_string();
    }
    let ext = Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();
    if matches!(ext.as_str(), "exe" | "lnk" | "ico" | "url" | "appref-ms") {
        format!("path:{}", path.to_lowercase())
    } else if ext.is_empty() {
        "__file__".to_string()
    } else {
        format!("ext:.{ext}")
    }
}

fn extract_shell_icon_png(path: &str, is_dir: bool) -> Option<String> {
    let ext = Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();
    let per_file = !is_dir && matches!(ext.as_str(), "exe" | "lnk" | "ico" | "url" | "appref-ms");

    let (query_path, flags, attrs) = if per_file {
        (path.to_string(), SHGFI_ICON | SHGFI_LARGEICON, FILE_FLAGS_AND_ATTRIBUTES(0))
    } else if is_dir {
        (
            "folder".to_string(),
            SHGFI_ICON | SHGFI_LARGEICON | SHGFI_USEFILEATTRIBUTES,
            FILE_ATTRIBUTE_DIRECTORY,
        )
    } else {
        let dummy = if ext.is_empty() {
            "file".to_string()
        } else {
            format!("file.{ext}")
        };
        (
            dummy,
            SHGFI_ICON | SHGFI_LARGEICON | SHGFI_USEFILEATTRIBUTES,
            FILE_ATTRIBUTE_NORMAL,
        )
    };

    let wide: Vec<u16> = query_path.encode_utf16().chain(std::iter::once(0)).collect();
    let mut sfi = SHFILEINFOW::default();

    let ok = unsafe {
        SHGetFileInfoW(
            PCWSTR(wide.as_ptr()),
            attrs,
            Some(&mut sfi),
            std::mem::size_of::<SHFILEINFOW>() as u32,
            flags,
        )
    };
    if ok == 0 || sfi.hIcon.is_invalid() {
        return None;
    }

    let png_data = hicon_to_png_data_url(sfi.hIcon);
    unsafe {
        let _ = DestroyIcon(sfi.hIcon);
    }
    png_data
}

fn hicon_to_png_data_url(hicon: HICON) -> Option<String> {
    const SIZE: i32 = 32;

    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: SIZE,
            biHeight: -SIZE, // top-down DIB
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };

    let mut bits_ptr: *mut std::ffi::c_void = std::ptr::null_mut();
    let mut rgba = vec![0u8; (SIZE * SIZE * 4) as usize];

    unsafe {
        let hdc = CreateCompatibleDC(None);
        if hdc.is_invalid() {
            return None;
        }
        let Ok(hbmp) = CreateDIBSection(hdc, &bmi, DIB_RGB_COLORS, &mut bits_ptr, None, 0) else {
            let _ = DeleteDC(hdc);
            return None;
        };
        if bits_ptr.is_null() {
            let _ = DeleteObject(hbmp);
            let _ = DeleteDC(hdc);
            return None;
        }

        let old = SelectObject(hdc, hbmp);
        std::ptr::write_bytes(bits_ptr as *mut u8, 0, rgba.len());
        let _ = DrawIconEx(hdc, 0, 0, hicon, SIZE, SIZE, 0, None, DI_NORMAL);

        let src = std::slice::from_raw_parts(bits_ptr as *const u8, rgba.len());
        let mut any_alpha = false;
        for chunk in src.chunks_exact(4) {
            if chunk[3] != 0 {
                any_alpha = true;
                break;
            }
        }
        for (dst, s) in rgba.chunks_exact_mut(4).zip(src.chunks_exact(4)) {
            dst[0] = s[2]; // R
            dst[1] = s[1]; // G
            dst[2] = s[0]; // B
            dst[3] = if any_alpha {
                s[3]
            } else if s[0] != 0 || s[1] != 0 || s[2] != 0 {
                255
            } else {
                0
            };
        }

        SelectObject(hdc, old);
        let _ = DeleteObject(hbmp);
        let _ = DeleteDC(hdc);
    }

    let mut png_bytes = Vec::with_capacity(1024);
    {
        let mut encoder = png::Encoder::new(&mut png_bytes, SIZE as u32, SIZE as u32);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().ok()?;
        writer.write_image_data(&rgba).ok()?;
    }

    let b64 = base64::engine::general_purpose::STANDARD.encode(&png_bytes);
    Some(format!("data:image/png;base64,{b64}"))
}
