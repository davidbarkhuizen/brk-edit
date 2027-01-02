//! Images are never sent as they came. They are decoded, turned, made smaller
//! and written anew. So they have no metadata, such as a place, and every
//! server knows their format.

use std::io::Cursor;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Mutex, PoisonError};

use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::{CompressionType, FilterType as PngFilter, PngEncoder};
use image::imageops::FilterType;
use image::metadata::Orientation;
use image::{DynamicImage, ExtendedColorType, ImageDecoder, ImageEncoder, ImageReader, RgbaImage};

use crate::dialogs::{Image, ImageFormat};
use crate::tools::servers::base64;

/// The most that is decoded. That many take 160 MB.
const PIXELS: u64 = 40_000_000;

/// The most pixels of a side.
const SIDE: u32 = 2_048;

/// A PNG with more bytes becomes a JPEG, unless one can see through it. A photo
/// that was copied in a browser comes as PNG.
const LARGE_PNG: usize = 1_000_000;

/// Good enough for small text.
const QUALITY: u8 = 90;

/// Follow the name of an image.
const DAMAGED: &str = "cannot be read";
const TOO_MANY: &str = "has over 40 million pixels";

/// An image as it is sent.
pub struct Made {
    pub image: Image,
    /// Its size in bytes.
    pub bytes: u64,
    /// How wide and high it was before.
    pub was: (u32, u32),
}

/// Makes the image in a file anew, or says what is wrong with it. An animation
/// gives its first picture.
pub fn from_file(bytes: &[u8]) -> Result<Made, &'static str> {
    alone(|| {
        let reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format();
        let reader = reader.map_err(|_| DAMAGED)?;
        let is_jpeg = reader.format() == Some(image::ImageFormat::Jpeg);
        // This reads only the header.
        let mut decoder = reader.into_decoder().map_err(|_| DAMAGED)?;
        check(decoder.dimensions())?;
        // Damaged metadata say nothing about the image.
        let turn = decoder.orientation().unwrap_or(Orientation::NoTransforms);
        let mut image = DynamicImage::from_decoder(decoder).map_err(|_| DAMAGED)?;
        image.apply_orientation(turn);
        made(image, is_jpeg)
    })
}

/// The same for pixels, each with red, green, blue and how solid it is.
pub fn from_pixels(width: u32, height: u32, pixels: Vec<u8>) -> Result<Made, &'static str> {
    check((width, height))?;
    alone(|| {
        let image = RgbaImage::from_raw(width, height, pixels).ok_or(DAMAGED)?;
        made(image.into(), false)
    })
}

fn check((width, height): (u32, u32)) -> Result<(), &'static str> {
    match u64::from(width) * u64::from(height) {
        0 => Err(DAMAGED),
        1..=PIXELS => Ok(()),
        _ => Err(TOO_MANY),
    }
}

/// Works on one image at a time, for all dialogs, as each needs much memory. An
/// error in a decoder is one of the image.
fn alone(make: impl FnOnce() -> Result<Made, &'static str>) -> Result<Made, &'static str> {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
    catch_unwind(AssertUnwindSafe(make)).unwrap_or(Err(DAMAGED))
}

fn made(mut image: DynamicImage, is_jpeg: bool) -> Result<Made, &'static str> {
    let was = (image.width(), image.height());
    if was.0.max(was.1) > SIDE {
        image = image.resize(SIDE, SIDE, FilterType::CatmullRom);
    }
    let (width, height) = (image.width(), image.height());
    let (format, bytes) = written(image, is_jpeg).map_err(|_| DAMAGED)?;
    let image = Image {
        format,
        width,
        height,
        base64: base64(&bytes).into(),
    };
    let bytes = bytes.len() as u64;
    Ok(Made { image, bytes, was })
}

fn written(image: DynamicImage, is_jpeg: bool) -> image::ImageResult<(ImageFormat, Vec<u8>)> {
    let (width, height) = (image.width(), image.height());
    let mut bytes = Vec::new();
    let png =
        |bytes| PngEncoder::new_with_quality(bytes, CompressionType::Default, PngFilter::Adaptive);
    if image.color().has_alpha() {
        let image = image.to_rgba8();
        if image.pixels().any(|pixel| pixel[3] < u8::MAX) {
            let color = ExtendedColorType::Rgba8;
            png(&mut bytes).write_image(&image, width, height, color)?;
            return Ok((ImageFormat::Png, bytes));
        }
    }
    let image = image.into_rgb8();
    let color = ExtendedColorType::Rgb8;
    if !is_jpeg {
        png(&mut bytes).write_image(&image, width, height, color)?;
        if bytes.len() <= LARGE_PNG {
            return Ok((ImageFormat::Png, bytes));
        }
        bytes.clear();
    }
    JpegEncoder::new_with_quality(&mut bytes, QUALITY).write_image(&image, width, height, color)?;
    Ok((ImageFormat::Jpeg, bytes))
}

#[cfg(test)]
pub mod tests;
