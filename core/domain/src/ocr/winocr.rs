//! Windows' own OCR (`Windows.Media.Ocr`), in the languages of the user's
//! Windows profile that have OCR installed. It gives words with boxes and
//! lines, but no confidence.

use windows::Graphics::Imaging::{BitmapAlphaMode, BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Security::Cryptography::CryptographicBuffer;
use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize};

use super::RawWord;
use crate::{Error, ErrorKind, Result};

/// The largest side Windows OCR reads.
pub(super) const MAX_SIDE: u32 = 10_000;

fn engine_error(error: &windows::core::Error) -> Error {
    Error::new(ErrorKind::Engine, format!("Windows OCR failed: {}", error.message()))
}

/// The words on a BGRA (premultiplied) image, in pixels, with Windows' line numbers.
pub(super) fn recognize(bgra: &[u8], width: u32, height: u32) -> Result<Vec<RawWord>> {
    if width > MAX_SIDE || height > MAX_SIDE {
        return Err(Error::new(ErrorKind::InvalidArgument, "The page image is too large for Windows OCR."));
    }
    // WinRT on this thread: a worker thread of the shell or the CLI. An
    // apartment already entered is fine, so the result is not checked.
    // SAFETY: plain initialisation call; it is balanced by the thread's end.
    let _ = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
    let engine = OcrEngine::TryCreateFromUserProfileLanguages().map_err(|_| {
        Error::new(ErrorKind::Engine, "Windows OCR has no language installed for this user's Windows languages.")
    })?;
    let buffer = CryptographicBuffer::CreateFromByteArray(bgra).map_err(|e| engine_error(&e))?;
    let bitmap = SoftwareBitmap::CreateCopyWithAlphaFromBuffer(
        &buffer,
        BitmapPixelFormat::Bgra8,
        width as i32,
        height as i32,
        BitmapAlphaMode::Premultiplied,
    )
    .map_err(|e| engine_error(&e))?;
    let result = engine.RecognizeAsync(&bitmap).and_then(|op| op.join()).map_err(|e| engine_error(&e))?;
    let mut words = Vec::new();
    for (line, ocr_line) in result.Lines().map_err(|e| engine_error(&e))?.into_iter().enumerate() {
        for word in ocr_line.Words().map_err(|e| engine_error(&e))? {
            let text = word.Text().map_err(|e| engine_error(&e))?.to_string_lossy();
            let rect = word.BoundingRect().map_err(|e| engine_error(&e))?;
            if text.trim().is_empty() {
                continue;
            }
            words.push(RawWord {
                text: text.trim().to_owned(),
                left: rect.X,
                top: rect.Y,
                right: rect.X + rect.Width,
                bottom: rect.Y + rect.Height,
                confidence: -1.0,
                line: (0, 0, line as u32),
            });
        }
    }
    Ok(words)
}
