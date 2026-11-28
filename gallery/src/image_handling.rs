use std::path::Path;

use image::{imageops::FilterType, ImageError, ImageReader};
use slint::{Image, Rgba8Pixel, SharedPixelBuffer};

/// Decodes an image from `path` and resizes it to fill `width x height` (center-cropped),
/// returning a thread-safe `SharedPixelBuffer<Rgba8Pixel>` ready to be turned into a
/// `slint::Image` on the UI thread.
pub fn decode_thumbnail_buffer(
    path: &Path,
    width: u32,
    height: u32,
) -> Result<SharedPixelBuffer<Rgba8Pixel>, ImageError> {
    let img = ImageReader::open(path)?.with_guessed_format()?.decode()?;
    let resized = img.resize_to_fill(width, height, FilterType::Triangle);
    let rgba = resized.to_rgba8();
    Ok(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
        rgba.as_raw(),
        rgba.width(),
        rgba.height(),
    ))
}

/// Convenience wrapper for loading a thumbnail directly on the UI thread.
pub fn load_thumbnail(path: &Path, width: u32, height: u32) -> Result<Image, ImageError> {
    let buffer = decode_thumbnail_buffer(path, width, height)?;
    Ok(Image::from_rgba8(buffer))
}
