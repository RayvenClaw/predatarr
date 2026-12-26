//! Re-encodes a release picture as AVIF to keep it small (docs/specs/indexer-proxy.md §8.8). The
//! bytes come from strangers: they are decoded by Rust decoders under size limits, on a blocking
//! thread that turns a panic into "keep it as it is".

use std::io::Cursor;

use image::{
    AnimationDecoder, DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits,
    codecs::{gif::GifDecoder, png::PngDecoder, webp::WebPDecoder},
    metadata::Orientation,
};
use moxcms::{ColorProfile, Layout, TransformOptions};
use ravif::{Encoder, Img};
use rgb::FromSlice;

/// Close to the original to the eye (SSIMULACRA2 about 80) at about a third of a JPEG's size.
const QUALITY: f32 = 85.0;
/// rav1e's fastest preset: the slower ones save about a tenth more for four times the time.
const SPEED: u8 = 10;
/// Larger pictures are kept as posted: the encoder's memory grows with the pixels.
const MAX_PIXELS: u64 = 16 << 20;
const MAX_SIDE: u32 = 16_384;
const MAX_DECODE_ALLOC: u64 = 192 << 20;

/// The picture as AVIF, at its own size, when that is smaller than `bytes`. `None` keeps the
/// original: it is AVIF already, animated, too large, does not decode, or would not shrink.
pub fn shrink(bytes: &[u8]) -> Option<Vec<u8>> {
    let format = image::guess_format(bytes).ok()?;
    if animated(format, bytes)? {
        return None;
    }
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    reader.limits(limits());
    let mut decoder = reader.into_decoder().ok()?;
    let (width, height) = decoder.dimensions();
    // A damaged GIF can be 0 pixels wide, which the encoder panics on.
    if !(1..=MAX_PIXELS).contains(&(u64::from(width) * u64::from(height))) {
        return None;
    }
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let profile = decoder.icc_profile().ok().flatten();
    let mut picture = DynamicImage::from_decoder(decoder).ok()?;
    picture.apply_orientation(orientation);
    let (width, height) = (picture.width() as usize, picture.height() as usize);
    let encoder = Encoder::new().with_quality(QUALITY).with_alpha_quality(QUALITY).with_speed(SPEED);
    let out = if picture.color().has_alpha() {
        let mut pixels = picture.into_rgba8().into_raw();
        to_srgb(&mut pixels, profile.as_deref(), Layout::Rgba, width * 4);
        encoder.encode_rgba(Img::new(pixels.as_rgba(), width, height)).ok()?
    } else {
        let mut pixels = picture.into_rgb8().into_raw();
        to_srgb(&mut pixels, profile.as_deref(), Layout::Rgb, width * 3);
        encoder.encode_rgb(Img::new(pixels.as_rgb(), width, height)).ok()?
    };
    (out.avif_file.len() < bytes.len()).then_some(out.avif_file)
}

/// What any decoder here may allocate. A decoder made with `new` has no limits of its own: a GIF of a
/// few bytes can claim 17 GB of pixels, and a PNG's colour profile inflate a thousandfold.
fn limits() -> Limits {
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_DECODE_ALLOC);
    limits
}

/// Whether the file moves, which one AVIF frame would lose. `None` when it cannot be told.
fn animated(format: ImageFormat, bytes: &[u8]) -> Option<bool> {
    let data = Cursor::new(bytes);
    Some(match format {
        ImageFormat::Gif => {
            let mut gif = GifDecoder::new(data).ok()?;
            gif.set_limits(limits()).ok()?;
            gif.into_frames().take(2).count() > 1
        }
        ImageFormat::Png => PngDecoder::with_limits(data, limits()).ok()?.is_apng().ok()?,
        ImageFormat::WebP => WebPDecoder::new(data).ok()?.has_animation(),
        _ => false,
    })
}

/// The AVIF carries no colour profile, so pixels of another one are converted. A profile that does
/// not fit RGB pixels (grey, CMYK) is left alone: the decoder has made them RGB already.
fn to_srgb(pixels: &mut [u8], profile: Option<&[u8]>, layout: Layout, stride: usize) {
    let Some(profile) = profile.and_then(|p| ColorProfile::new_from_slice(p).ok()) else { return };
    let srgb = ColorProfile::new_srgb();
    let Ok(transform) = profile.create_transform_8bit(layout, &srgb, layout, TransformOptions::default()) else {
        return;
    };
    let source = pixels.to_vec();
    for (from, to) in source.chunks_exact(stride).zip(pixels.chunks_exact_mut(stride)) {
        if transform.transform(from, to).is_err() {
            to.copy_from_slice(from);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vfs::detect::{Image, sniff_image};

    fn scene(width: u32, height: u32) -> image::RgbImage {
        image::RgbImage::from_fn(width, height, |x, y| {
            image::Rgb([(x * 255 / width) as u8, (y * 255 / height) as u8, ((x * y) % 97) as u8])
        })
    }

    fn encoded(picture: &DynamicImage, format: ImageFormat) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        if format == ImageFormat::Jpeg {
            // A posted screenshot's quality; the default of 75 leaves this scene little to gain.
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 97).encode_image(picture).unwrap();
            return out.into_inner();
        }
        picture.write_to(&mut out, format).unwrap();
        out.into_inner()
    }

    fn dimensions(avif: &[u8]) -> (u32, u32) {
        // The `ispe` box: version and flags, then width and height.
        let at = avif.windows(4).position(|w| w == b"ispe").unwrap() + 8;
        let be = |i: usize| u32::from_be_bytes(avif[i..i + 4].try_into().unwrap());
        (be(at), be(at + 4))
    }

    #[test]
    fn pictures_become_smaller_avif_at_their_own_size() {
        let rgb = DynamicImage::ImageRgb8(scene(320, 180));
        let rgba = DynamicImage::ImageRgba8(rgb.to_rgba8());
        for (picture, format) in
            [(&rgb, ImageFormat::Png), (&rgb, ImageFormat::Bmp), (&rgb, ImageFormat::Jpeg), (&rgba, ImageFormat::Png)]
        {
            let original = encoded(picture, format);
            let small = shrink(&original).unwrap_or_else(|| panic!("{format:?} did not shrink"));
            assert!(small.len() < original.len());
            assert_eq!(sniff_image(&small), Some(Image::Avif));
            assert_eq!(dimensions(&small), (320, 180));
            assert_eq!(shrink(&small), None, "AVIF is kept as it is");
        }
    }

    #[test]
    fn what_cannot_or_must_not_be_re_encoded_stays() {
        assert_eq!(shrink(b"\xFF\xD8\xFF\xE0 not really a JPEG"), None);
        assert_eq!(shrink(b"\x89PNG\r\n\x1a\n cut off"), None);
        assert_eq!(shrink(b""), None);
        // A header promising more pixels than the limit is refused before any are allocated.
        assert_eq!(shrink(&encoded(&DynamicImage::new_luma8(MAX_SIDE + 1, 1), ImageFormat::Png)), None);
        let mut flat = encoded(&DynamicImage::ImageRgb8(scene(4, 4)), ImageFormat::Gif);
        flat[6..8].fill(0);
        assert_eq!(shrink(&flat), None, "a GIF without a width");
        let mut moving = Vec::new();
        let frames = [0u8, 200].map(|v| image::Frame::new(image::RgbaImage::from_pixel(64, 64, image::Rgba([v; 4]))));
        image::codecs::gif::GifEncoder::new(&mut moving).encode_frames(frames).unwrap();
        assert_eq!(animated(ImageFormat::Gif, &moving), Some(true));
        assert_eq!(shrink(&moving), None);
    }

    /// A few bytes may claim a canvas of 65 535 × 65 535 (17 GB of pixels), and a colour profile may
    /// inflate a thousandfold: neither is allocated, on the way to a decision or after it.
    #[test]
    fn a_small_file_cannot_claim_gigabytes() {
        let mut gif = b"GIF89a\xff\xff\xff\xff\x00\x00\x00".to_vec();
        // One picture of 1 × 1 with its own two colours, then the end.
        gif.extend_from_slice(b"\x2c\0\0\0\0\x01\0\x01\0\x80\0\0\0\xff\xff\xff\x02\x02\x44\x01\0\x3b");
        assert_eq!(shrink(&gif), None);

        let mut png = encoded(&DynamicImage::ImageRgb8(scene(8, 8)), ImageFormat::Png);
        let mut z = flate2::write::ZlibEncoder::new(b"iCCPx\0\0".to_vec(), flate2::Compression::best());
        let zeros = vec![0u8; 1 << 20];
        for _ in 0..2048 {
            std::io::Write::write_all(&mut z, &zeros).unwrap();
        }
        let body = z.finish().unwrap();
        let mut chunk = u32::try_from(body.len() - 4).unwrap().to_be_bytes().to_vec();
        chunk.extend_from_slice(&body);
        chunk.extend_from_slice(&crc32fast::hash(&body).to_be_bytes());
        // After the signature and the header chunk.
        png.splice(33..33, chunk);
        assert!(png.len() < 4 << 20);
        let _ = shrink(&png);
    }

    #[test]
    fn the_colours_of_another_profile_become_srgb() {
        let p3 = ColorProfile::new_display_p3().encode().unwrap();
        let mut pixels = vec![200u8, 40, 40, 90];
        to_srgb(&mut pixels, Some(&p3), Layout::Rgba, 4);
        assert!(pixels[0] > 205, "P3 red is redder in sRGB numbers: {pixels:?}");
        assert_eq!(pixels[3], 90, "alpha is untouched");
    }
}
