//! Dev-only: save what the window shows as an image, then quit.
//!
//! `CLASSPING_SNAPSHOT=/path/shot.bmp classping --sample` renders the window,
//! writes it as a BMP and exits. It lets design checks and CI compare screens
//! without screen-recording permission. BMP because it needs no image library:
//! a 54-byte header and the raw pixels.

use std::path::Path;

/// Encode RGBA pixels as a 32-bit top-down BMP.
pub fn encode_bmp(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    let pixels = width as usize * height as usize * 4;
    let file_size = 54 + pixels;
    let mut out = Vec::with_capacity(file_size);
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&(file_size as u32).to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes()); // reserved
    out.extend_from_slice(&54u32.to_le_bytes()); // pixel data offset
    out.extend_from_slice(&40u32.to_le_bytes()); // info header size
    out.extend_from_slice(&(width as i32).to_le_bytes());
    // Negative height means rows run top to bottom, as the snapshot does.
    out.extend_from_slice(&(-(height as i32)).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // planes
    out.extend_from_slice(&32u16.to_le_bytes()); // bits per pixel
    out.extend_from_slice(&[0u8; 24]); // no compression, default resolution and palette
    for px in rgba.as_chunks::<4>().0.iter().take(pixels / 4) {
        out.extend_from_slice(&[px[2], px[1], px[0], px[3]]); // BMP wants BGRA
    }
    out
}

pub fn save(window: &slint::Window, path: &Path) -> Result<(), String> {
    let shot = window.take_snapshot().map_err(|e| e.to_string())?;
    let bytes = encode_bmp(shot.width(), shot.height(), shot.as_bytes());
    std::fs::write(path, bytes).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_header_and_bgra_pixels() {
        let bmp = encode_bmp(1, 2, &[1, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(&bmp[..2], b"BM");
        assert_eq!(bmp.len(), 54 + 8);
        assert_eq!(u32::from_le_bytes(bmp[2..6].try_into().unwrap()), 62);
        assert_eq!(i32::from_le_bytes(bmp[22..26].try_into().unwrap()), -2);
        assert_eq!(&bmp[54..], &[3, 2, 1, 4, 7, 6, 5, 8]);
    }
}
