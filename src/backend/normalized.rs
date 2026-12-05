use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use image::DynamicImage;

pub const JPEG_QUALITY: u8 = 95;

static NEXT_IMAGE_ID: AtomicU64 = AtomicU64::new(1);

pub struct NormalizedImage {
    pub id: u64,
    pub jpeg: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

impl std::fmt::Debug for NormalizedImage {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("NormalizedImage")
            .field("id", &self.id)
            .field("width", &self.width)
            .field("height", &self.height)
            .finish_non_exhaustive()
    }
}

impl NormalizedImage {
    pub fn decode(&self) -> Option<image::RgbImage> {
        image::load_from_memory_with_format(&self.jpeg, image::ImageFormat::Jpeg)
            .ok()
            .map(|image| image.to_rgb8())
    }
}

pub fn normalize(image: &DynamicImage) -> Result<NormalizedImage, String> {
    let rgb = image.to_rgb8();
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, JPEG_QUALITY)
        .encode_image(&rgb)
        .map_err(|error| format!("Could not encode the image: {error}"))?;
    Ok(NormalizedImage {
        id: NEXT_IMAGE_ID.fetch_add(1, Ordering::Relaxed),
        jpeg,
        width: rgb.width(),
        height: rgb.height(),
    })
}

pub fn normalize_fetched(image: DynamicImage) -> Result<NormalizedImage, String> {
    normalize(&trim_letterbox(image))
}

pub fn normalize_bytes(bytes: &[u8]) -> Result<NormalizedImage, String> {
    let image = image::load_from_memory(bytes)
        .map_err(|error| format!("Could not read the image: {error}"))?;
    normalize(&image)
}

pub fn load_file(path: &Path) -> Result<NormalizedImage, String> {
    let bytes = std::fs::read(path).map_err(|error| format!("{}: {error}", path.display()))?;
    normalize_bytes(&bytes)
}

pub fn trim_letterbox(image: DynamicImage) -> DynamicImage {
    let rgb = image.to_rgb8();
    let (width, height) = rgb.dimensions();
    let row_is_black = |y: u32| {
        (0..width).all(|x| {
            let pixel = rgb.get_pixel(x, y);
            pixel.0.iter().all(|&channel| channel < 24)
        })
    };
    let top = (0..height).take_while(|&y| row_is_black(y)).count() as u32;
    let bottom = (0..height).rev().take_while(|&y| row_is_black(y)).count() as u32;
    let remaining = height.saturating_sub(top + bottom);
    if (top == 0 && bottom == 0) || remaining < height / 2 {
        return image;
    }
    image.crop_imm(0, top, width, remaining)
}
