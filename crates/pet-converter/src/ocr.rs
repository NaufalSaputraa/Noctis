use std::fs;
use std::path::{Path, PathBuf};

use windows::core::HSTRING;
use windows::Graphics::Imaging::BitmapDecoder;
use windows::Media::Ocr::OcrEngine;
use windows::Storage::{FileAccessMode, StorageFile};

use crate::{is_unc_path, unique_output_path, ConverterError};

/// Lazy-initialized Windows 11 Native Offline OCR (`Windows.Media.Ocr.OcrEngine`).
/// Only constructed when the user explicitly triggers `Read Text (OCR)` — **0 MB idle RAM**.
pub fn recognize_image_text_lazy(image_path: &Path) -> Result<String, ConverterError> {
    if is_unc_path(image_path) {
        return Err(ConverterError::UncPathRejected(
            image_path.display().to_string(),
        ));
    }
    let abs = image_path
        .canonicalize()
        .unwrap_or_else(|_| image_path.to_path_buf());
    let path_str = abs.to_string_lossy().to_string();
    // Strip extended-length `\\?\` prefix if canonicalize added it (WinRT StorageFile prefers standard path).
    let clean_path = path_str
        .strip_prefix(r"\\?\")
        .unwrap_or(&path_str)
        .to_string();

    let engine = OcrEngine::TryCreateFromUserProfileLanguages()
        .map_err(|e| ConverterError::Io(format!("Windows OCR engine unavailable: {e}")))?;

    let hpath = HSTRING::from(clean_path);
    let file = StorageFile::GetFileFromPathAsync(&hpath)
        .and_then(|op| op.get())
        .map_err(|e| ConverterError::Io(format!("StorageFile open failed: {e}")))?;
    let stream = file
        .OpenAsync(FileAccessMode::Read)
        .and_then(|op| op.get())
        .map_err(|e| ConverterError::Io(format!("OpenAsync failed: {e}")))?;
    let decoder = BitmapDecoder::CreateAsync(&stream)
        .and_then(|op| op.get())
        .map_err(|e| ConverterError::Image(format!("BitmapDecoder failed: {e}")))?;
    let bitmap = decoder
        .GetSoftwareBitmapAsync()
        .and_then(|op| op.get())
        .map_err(|e| ConverterError::Image(format!("GetSoftwareBitmapAsync failed: {e}")))?;
    let result = engine
        .RecognizeAsync(&bitmap)
        .and_then(|op| op.get())
        .map_err(|e| ConverterError::Io(format!("OcrEngine::RecognizeAsync failed: {e}")))?;

    let text = result
        .Text()
        .map(|h| h.to_string())
        .unwrap_or_default();
    Ok(text.trim().to_string())
}

/// Saves recognized OCR text to a non-destructive `<stem>_ocr.txt` sidecar beside the image.
pub fn save_ocr_text_sidecar(image_path: &Path, text: &str) -> Result<PathBuf, ConverterError> {
    let out = unique_output_path(image_path, "ocr", "txt")?;
    fs::write(&out, text.as_bytes()).map_err(|e| ConverterError::Io(e.to_string()))?;
    Ok(out)
}
