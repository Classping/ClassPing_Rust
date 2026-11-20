//! Portable profile photos: a small JPEG in the synced `avatarUrl` profile key.
//! Web clients also accept data URIs there. HTTPS photos already uploaded by
//! the web app are fetched in the background and shown in the desktop profile.

use std::io::Cursor;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use base64::Engine;
use image::ImageEncoder;
use slint::{Image, Rgba8Pixel, SharedPixelBuffer};

use crate::{AppWindow, Profile};

const MAX_DATA_CHARS: usize = 240_000;
const MAX_INPUT_BYTES: usize = 12 * 1024 * 1024;
type Pixels = (Vec<u8>, u32, u32);
type Download = (String, Result<Pixels, String>);

#[derive(Default)]
pub struct Controller {
    source: String,
    pending: Option<Receiver<Download>>,
    retry_at: Option<Instant>,
}

pub fn source(profile: &Profile) -> &str {
    profile
        .extra
        .get("avatarUrl")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("")
}

fn decode(bytes: &[u8]) -> Result<Pixels, String> {
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| e.to_string())?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(64 * 1024 * 1024);
    reader.limits(limits);
    let image = reader.decode().map_err(|e| e.to_string())?;
    let thumb = image.resize_to_fill(256, 256, image::imageops::FilterType::Lanczos3);
    let pixels = thumb.to_rgba8();
    Ok((pixels.into_raw(), 256, 256))
}

fn display(window: &AppWindow, pixels: Vec<u8>, width: u32, height: u32) {
    let buffer = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&pixels, width, height);
    window.set_avatar_image(Image::from_rgba8(buffer));
    window.set_has_avatar(true);
}

fn data_bytes(source: &str) -> Result<Vec<u8>, String> {
    if source.len() > MAX_DATA_CHARS || !source.starts_with("data:image/") {
        return Err("Unsupported profile photo".into());
    }
    let (mime, encoded) = source.split_once(',').ok_or("Invalid profile photo")?;
    if !matches!(
        mime,
        "data:image/jpeg;base64"
            | "data:image/png;base64"
            | "data:image/webp;base64"
            | "data:image/gif;base64"
    ) {
        return Err("Unsupported profile photo".into());
    }
    base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .map_err(|e| e.to_string())
}

pub fn sync(controller: &mut Controller, window: &AppWindow, profile: &Profile) {
    if let Some((source, result)) = controller
        .pending
        .as_ref()
        .and_then(|pending| pending.try_recv().ok())
    {
        controller.pending = None;
        if controller.source == source {
            match result {
                Ok((pixels, width, height)) => display(window, pixels, width, height),
                Err(_) => controller.retry_at = Some(Instant::now() + Duration::from_secs(60)),
            }
        }
    }
    if controller.retry_at.is_some_and(|at| at <= Instant::now()) {
        controller.source.clear();
        controller.retry_at = None;
    }
    let source = source(profile);
    if controller.source == source {
        return;
    }
    controller.source = source.to_string();
    controller.pending = None;
    controller.retry_at = None;
    window.set_has_avatar(false);
    window.set_avatar_image(Image::default());
    if source.starts_with("data:image/") {
        if let Ok(bytes) = data_bytes(source)
            && let Ok((pixels, width, height)) = decode(&bytes)
        {
            display(window, pixels, width, height);
        }
    } else if source.starts_with("https://") {
        let expected = source.to_string();
        let (send, recv) = mpsc::channel();
        controller.pending = Some(recv);
        std::thread::spawn(move || {
            let agent: ureq::Agent = ureq::Agent::config_builder()
                .timeout_global(Some(Duration::from_secs(12)))
                .build()
                .into();
            let result = agent
                .get(&expected)
                .call()
                .map_err(|e| e.to_string())
                .and_then(|mut response| {
                    response
                        .body_mut()
                        .with_config()
                        .limit(2 * 1024 * 1024)
                        .read_to_vec()
                        .map_err(|e| e.to_string())
                })
                .and_then(|bytes| decode(&bytes));
            let _ = send.send((expected, result));
        });
    }
}

pub fn pick() -> Result<Option<String>, String> {
    let Some(path) = rfd::FileDialog::new()
        .set_title("Choose a profile photo")
        .add_filter("Images", &["jpg", "jpeg", "png", "webp", "gif"])
        .pick_file()
    else {
        return Ok(None);
    };
    let size = std::fs::metadata(&path).map_err(|e| e.to_string())?.len();
    if size > MAX_INPUT_BYTES as u64 {
        return Err("That image is too large. Choose one under 12 MB.".into());
    }
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let (pixels, width, height) = decode(&bytes)?;
    let rgba = image::RgbaImage::from_raw(width, height, pixels).ok_or("Could not read that image")?;
    // JPEG has no transparency; place transparent pixels on white as the web
    // avatar picker does.
    let rgb = image::RgbImage::from_fn(width, height, |x, y| {
        let [r, g, b, a] = rgba.get_pixel(x, y).0;
        let blend =
            |channel: u8| ((u16::from(channel) * u16::from(a) + 255 * (255 - u16::from(a))) / 255) as u8;
        image::Rgb([blend(r), blend(g), blend(b)])
    });
    for quality in [82, 70, 55, 40] {
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, quality)
            .write_image(&rgb, width, height, image::ExtendedColorType::Rgb8)
            .map_err(|e| e.to_string())?;
        let url = format!(
            "data:image/jpeg;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(jpeg)
        );
        if url.len() <= MAX_DATA_CHARS {
            return Ok(Some(url));
        }
    }
    Err("That image is too large. Try a smaller one.".into())
}
