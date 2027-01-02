use super::*;
use image::codecs::gif::GifEncoder;
use image::codecs::webp::WebPEncoder;
use image::{Frame, Rgb, RgbImage, Rgba};

const RED: Rgb<u8> = Rgb([250, 0, 0]);
const BLUE: Rgb<u8> = Rgb([0, 0, 250]);

/// An image in one of the formats that are known.
pub fn file(format: image::ImageFormat, image: impl Into<DynamicImage>) -> Vec<u8> {
    let mut bytes = Cursor::new(Vec::new());
    image.into().write_to(&mut bytes, format).unwrap();
    bytes.into_inner()
}

/// Red on the left and blue on the right.
pub fn halves(width: u32, height: u32) -> RgbImage {
    RgbImage::from_fn(width, height, |x, _| if x < width / 2 { RED } else { BLUE })
}

/// Every pixel is another one, so that it cannot be made small.
pub fn noise(width: u32, height: u32) -> RgbaImage {
    let mut state = 1_u32;
    RgbaImage::from_fn(width, height, |_, _| {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let [_, r, g, b] = state.to_le_bytes();
        Rgba([r, g, b, 255])
    })
}

/// The same bytes again.
pub fn sent(image: &Image) -> Vec<u8> {
    let value = |c| match c {
        b'A'..=b'Z' => c - b'A',
        b'a'..=b'z' => c - b'a' + 26,
        b'0'..=b'9' => c - b'0' + 52,
        b'+' => 62,
        _ => 63,
    };
    let text = image.base64.trim_end_matches('=').as_bytes();
    let bytes = text.chunks(4).flat_map(|four| {
        let bits = four
            .iter()
            .fold(0, |all, c| all << 6 | u32::from(value(*c)));
        let bits = bits << (6 * (4 - four.len()));
        bits.to_be_bytes()[1..four.len()].to_vec()
    });
    bytes.collect()
}

/// As the model sees it.
fn seen(made: &Made) -> RgbaImage {
    let bytes = sent(&made.image);
    assert_eq!(bytes.len() as u64, made.bytes);
    let format = match made.image.format {
        ImageFormat::Png => image::ImageFormat::Png,
        ImageFormat::Jpeg => image::ImageFormat::Jpeg,
    };
    let image = image::load_from_memory_with_format(&bytes, format).unwrap();
    let sides = (image.width(), image.height());
    assert_eq!(sides, (made.image.width, made.image.height));
    image.into_rgba8()
}

fn is_near(pixel: &Rgba<u8>, color: Rgb<u8>) -> bool {
    (0..3).all(|i| pixel[i].abs_diff(color[i]) < 20)
}

fn refused(bytes: &[u8]) -> Option<&'static str> {
    from_file(bytes).err()
}

/// Says that the image lies on its side, and where it was taken.
fn metadata() -> Vec<u8> {
    let place = b"PLACE 1.23 N 4.56 E\0";
    let mut exif = b"II*\0\x08\0\0\0\x02\0".to_vec();
    // Each entry has its number, type, count, and value or place.
    exif.extend(b"\x0e\x01\x02\0\x14\0\0\0\x26\0\0\0");
    exif.extend(b"\x12\x01\x03\0\x01\0\0\0\x06\0\0\0");
    exif.extend([0; 4]);
    exif.extend(place);
    exif
}

#[test]
fn a_photo_stands_upright_and_says_no_place() {
    let (wide, high) = (2_400, 300);
    let photo = halves(wide, high);
    let color = ExtendedColorType::Rgb8;
    let [mut jpeg, mut png, mut webp] = [const { Vec::new() }; 3];
    let mut encoder = JpegEncoder::new(&mut jpeg);
    encoder.set_exif_metadata(metadata()).unwrap();
    encoder.write_image(&photo, wide, high, color).unwrap();
    let mut encoder = PngEncoder::new(&mut png);
    encoder.set_exif_metadata(metadata()).unwrap();
    encoder.write_image(&photo, wide, high, color).unwrap();
    let mut encoder = WebPEncoder::new_lossless(&mut webp);
    encoder.set_exif_metadata(metadata()).unwrap();
    encoder.write_image(&photo, wide, high, color).unwrap();
    for (bytes, format) in [
        (jpeg, ImageFormat::Jpeg),
        (png, ImageFormat::Png),
        (webp, ImageFormat::Png),
    ] {
        let has = |bytes: &[u8], text: &[u8]| bytes.windows(text.len()).any(|part| part == text);
        assert!(has(&bytes, b"PLACE"));
        let made = from_file(&bytes).unwrap();
        assert_eq!((made.was, made.image.format), ((high, wide), format));
        assert_eq!((made.image.width, made.image.height), (256, 2_048));
        // What was on the left is at the top.
        let image = seen(&made);
        assert!(is_near(image.get_pixel(100, 100), RED));
        assert!(is_near(image.get_pixel(100, 1_900), BLUE));
        let bytes = sent(&made.image);
        for text in [&b"PLACE"[..], b"Exif", b"eXIf", b"II*\0"] {
            assert!(!has(&bytes, text), "{format:?}");
        }
    }
}

#[test]
fn only_large_images_are_made_smaller() {
    for (before, after) in [
        ((1, 1), (1, 1)),
        ((2_048, 30), (2_048, 30)),
        ((2_049, 30), (2_048, 30)),
        ((4_096, 100), (2_048, 50)),
        ((100, 4_096), (50, 2_048)),
        // A line stays one.
        ((9_000, 1), (2_048, 1)),
    ] {
        let made = from_file(&file(image::ImageFormat::Png, halves(before.0, before.1))).unwrap();
        assert_eq!(made.was, before);
        assert_eq!((made.image.width, made.image.height), after);
        seen(&made);
    }
}

#[test]
fn an_animation_gives_its_first_picture() {
    let mut gif = Vec::new();
    let mut encoder = GifEncoder::new(&mut gif);
    for color in [RED, BLUE] {
        let image = DynamicImage::from(RgbImage::from_pixel(20, 10, color));
        encoder
            .encode_frame(Frame::new(image.into_rgba8()))
            .unwrap();
    }
    drop(encoder);
    let made = from_file(&gif).unwrap();
    assert_eq!(made.image.format, ImageFormat::Png);
    assert!(is_near(seen(&made).get_pixel(10, 5), RED));
}

#[test]
fn a_large_png_becomes_a_jpeg_unless_one_can_see_through() {
    let mut image = noise(620, 620);
    let png = file(image::ImageFormat::Png, image.clone());
    assert!(png.len() > LARGE_PNG);
    for made in [
        from_file(&png).unwrap(),
        from_pixels(620, 620, image.clone().into_raw()).unwrap(),
    ] {
        assert_eq!(made.image.format, ImageFormat::Jpeg);
        assert!(made.bytes < png.len() as u64);
        seen(&made);
    }
    image.get_pixel_mut(3, 4)[3] = 0;
    let made = from_pixels(620, 620, image.into_raw()).unwrap();
    assert_eq!(made.image.format, ImageFormat::Png);
    assert!(made.bytes > LARGE_PNG as u64);
    assert_eq!(seen(&made).get_pixel(3, 4)[3], 0);
}

/// The checksum of a part of a PNG.
fn checksum(bytes: &[u8]) -> [u8; 4] {
    let crc = bytes.iter().fold(u32::MAX, |crc, byte| {
        (0..8).fold(crc ^ u32::from(*byte), |crc, _| {
            (crc >> 1) ^ if crc & 1 == 1 { 0xedb8_8320 } else { 0 }
        })
    });
    (!crc).to_be_bytes()
}

#[test]
fn an_image_with_too_many_pixels_is_never_decoded() {
    // Only the header says so: there are no pixels.
    let png = |width: u32, height: u32| {
        let mut png = file(image::ImageFormat::Png, halves(10, 10));
        png[16..20].copy_from_slice(&width.to_be_bytes());
        png[20..24].copy_from_slice(&height.to_be_bytes());
        let sum = checksum(&png[12..29]);
        png[29..33].copy_from_slice(&sum);
        png
    };
    assert!(from_file(&png(10, 10)).is_ok());
    for (width, height) in [(8_000, 5_001), (40_000_001, 1), (100_000, 100_000)] {
        assert_eq!(refused(&png(width, height)), Some(TOO_MANY));
    }
    // The decoder refuses this by itself.
    assert!(refused(&png(0x7fff_ffff, 0x7fff_ffff)).is_some());
    // So many are allowed, but they are not there.
    assert_eq!(refused(&png(8_000, 5_000)), Some(DAMAGED));
    let mut gif = file(image::ImageFormat::Gif, halves(10, 10));
    gif[6..10].fill(0xff);
    assert_eq!(refused(&gif), Some(TOO_MANY));
    let mut jpeg = file(image::ImageFormat::Jpeg, halves(10, 10));
    let sizes = jpeg
        .windows(2)
        .position(|mark| mark == b"\xff\xc0")
        .unwrap()
        + 5;
    jpeg[sizes..sizes + 4].fill(0xff);
    assert_eq!(refused(&jpeg), Some(TOO_MANY));
    // As pixels, they are there already.
    assert_eq!(from_pixels(8_000, 5_001, Vec::new()).err(), Some(TOO_MANY));
    assert_eq!(
        from_pixels(u32::MAX, u32::MAX, Vec::new()).err(),
        Some(TOO_MANY)
    );
    for (width, height, pixels) in [(0, 5, 0), (5, 0, 0), (2, 2, 15)] {
        let made = from_pixels(width, height, vec![0; pixels]);
        assert_eq!(made.err(), Some(DAMAGED));
    }
}

#[test]
fn a_damaged_image_never_ends_the_thread() {
    use image::ImageFormat::{Gif, Jpeg, Png, WebP};
    for format in [Gif, Jpeg, Png, WebP] {
        let whole = file(format, noise(40, 30));
        assert!(from_file(&whole).is_ok());
        let start = &whole[..20];
        assert_eq!(refused(start), Some(DAMAGED), "{format:?}");
        // Some of these can still be read. What counts is that all answer.
        for at in (0..whole.len()).step_by(whole.len() / 50) {
            let mut bytes = whole.clone();
            bytes[at] ^= 0xff;
            let _ = from_file(&bytes);
            let _ = from_file(&whole[..at]);
        }
    }
    assert_eq!(refused(b""), Some(DAMAGED));
    // Also if a decoder has an error of its own, and the next image is fine.
    assert_eq!(alone(|| panic!("in a decoder")).err(), Some(DAMAGED));
    assert!(from_pixels(1, 1, vec![0; 4]).is_ok());
}
