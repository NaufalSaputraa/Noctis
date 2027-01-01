use std::ptr;

use windows::core::Result;
use windows::Win32::Foundation::ERROR_NOT_ENOUGH_MEMORY;
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ,
};

/// Persistent 32-bit top-down `DIBSection` bound to a dedicated memory DC.
/// Reallocates only when dimensions change and always restores the previous GDI object
/// before deleting the bitmap and DC so steady-state GDI handle delta stays at 0.
pub struct PersistentDib {
    hdc: HDC,
    bitmap: HBITMAP,
    old_obj: HGDIOBJ,
    bits: *mut u8,
    width: u32,
    height: u32,
}

impl PersistentDib {
    pub fn new(width: u32, height: u32) -> Result<Self> {
        let mut dib = Self {
            hdc: HDC::default(),
            bitmap: HBITMAP::default(),
            old_obj: HGDIOBJ::default(),
            bits: ptr::null_mut(),
            width: 0,
            height: 0,
        };
        dib.ensure_size(width, height)?;
        Ok(dib)
    }

    pub fn hdc(&self) -> HDC {
        self.hdc
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    /// Ensures the backing DIB matches `(width, height)`.
    /// Returns `Ok(false)` without allocating or touching GDI when the size is unchanged.
    pub fn ensure_size(&mut self, width: u32, height: u32) -> Result<bool> {
        if width == 0 || height == 0 {
            return Err(windows::core::Error::from(ERROR_NOT_ENOUGH_MEMORY));
        }
        if self.width == width && self.height == height && !self.bitmap.is_invalid() {
            return Ok(false);
        }

        // Release the previous bitmap and DC cleanly before creating new resources.
        self.release();

        unsafe {
            let hdc = CreateCompatibleDC(HDC::default());
            if hdc.is_invalid() {
                return Err(windows::core::Error::from_win32());
            }

            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width as i32,
                    biHeight: -(height as i32), // top-down DIB
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };

            let mut bits: *mut core::ffi::c_void = ptr::null_mut();
            let bitmap = match CreateDIBSection(hdc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0) {
                Ok(bmp) if !bmp.is_invalid() && !bits.is_null() => bmp,
                Ok(bmp) => {
                    if !bmp.is_invalid() {
                        let _ = DeleteObject(bmp);
                    }
                    let _ = DeleteDC(hdc);
                    return Err(windows::core::Error::from(ERROR_NOT_ENOUGH_MEMORY));
                }
                Err(err) => {
                    let _ = DeleteDC(hdc);
                    return Err(err);
                }
            };

            let old_obj = SelectObject(hdc, bitmap);
            if old_obj.is_invalid() {
                let _ = DeleteObject(bitmap);
                let _ = DeleteDC(hdc);
                return Err(windows::core::Error::from_win32());
            }

            self.hdc = hdc;
            self.bitmap = bitmap;
            self.old_obj = old_obj;
            self.bits = bits.cast::<u8>();
            self.width = width;
            self.height = height;
        }

        Ok(true)
    }

    /// Copies premultiplied 32-bit BGRA pixels directly into the mapped DIB buffer.
    pub fn write_bgra(&mut self, bgra: &[u8]) {
        // Never panic on a size mismatch: callers may have ignored an
        // ensure_size failure (GDI exhaustion), and panic=abort would
        // kill the daemon for a purely visual glitch.
        let expected = (self.width as usize)
            .checked_mul(self.height as usize)
            .and_then(|px| px.checked_mul(4))
            .unwrap_or(0);
        if bgra.len() != expected || self.bits.is_null() || expected == 0 {
            return;
        }
        unsafe {
            ptr::copy_nonoverlapping(bgra.as_ptr(), self.bits, expected);
        }
    }

    fn release(&mut self) {
        unsafe {
            if !self.hdc.is_invalid() {
                if !self.old_obj.is_invalid() {
                    let _ = SelectObject(self.hdc, self.old_obj);
                    self.old_obj = HGDIOBJ::default();
                }
                if !self.bitmap.is_invalid() {
                    let _ = DeleteObject(self.bitmap);
                    self.bitmap = HBITMAP::default();
                }
                let _ = DeleteDC(self.hdc);
                self.hdc = HDC::default();
            }
        }
        self.bits = ptr::null_mut();
        self.width = 0;
        self.height = 0;
    }
}

impl Drop for PersistentDib {
    fn drop(&mut self) {
        self.release();
    }
}
