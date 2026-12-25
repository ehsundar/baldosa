//! Turning an original into published variants (`media/docs/media-pipeline.md` §2.2): validate, decode
//! with limits, orient, crop, resize, encode WebP, accent colour, plus a lossless square **master**
//! other apps render their own sizes from ([`render`], ADR-0029). CPU-bound and synchronous: callers
//! run it in `spawn_blocking`.

use std::io::Cursor;

use crate::image::{self as media, Crop, ImageFormat};
use image::{
    DynamicImage, ImageDecoder, ImageReader, Limits, RgbaImage,
    imageops::{self, FilterType},
};
use sha2::{Digest, Sha256};

use crate::ImageLimits;

/// Bytes per pixel of the largest decoded buffer we allow (16-bit RGBA), for the allocation cap.
const MAX_BYTES_PER_PIXEL: u64 = 8;

/// What the worker needs besides the bytes.
#[derive(Debug, Clone)]
pub struct Settings<'a> {
    pub limits: &'a ImageLimits,
    /// The type the client declared (and the slot was signed for).
    pub declared: ImageFormat,
    /// WebP quality of the variants, and of the smallest one.
    pub quality: u8,
    pub quality_small: u8,
    /// Largest side of the lossless master (the crop is scaled down to it, never up).
    pub master_side_px: u32,
}

/// A processed picture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Processed {
    /// Oriented dimensions of the original.
    pub width: u32,
    pub height: u32,
    /// The crop applied (the requested one, or the centre square).
    pub crop: Crop,
    /// `#RRGGBB`.
    pub accent_color: String,
    pub sha256: [u8; 32],
    /// `(nominal size, WebP bytes)` in `variant_sizes_px` order; published as `i/{id}/{nominal}.webp`.
    pub variants: Vec<(u32, Vec<u8>)>,
    /// The cropped square as lossless WebP, at most `master_side_px` a side.
    pub master: Vec<u8>,
}

/// Sizes rendered from a master by another app ([`render`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rendered {
    pub accent_color: String,
    /// Of the master's bytes.
    pub sha256: [u8; 32],
    /// `(nominal size, WebP bytes)` in the order asked for.
    pub variants: Vec<(u32, Vec<u8>)>,
}

/// Why a picture was refused. The message is shown to the owner in the editor.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct Rejected(pub String);

/// Capitalises a domain error message into a sentence for the editor.
pub fn sentence(msg: &str) -> String {
    let mut chars = msg.chars();
    let mut out: String = chars
        .next()
        .map(|c| c.to_uppercase().chain(chars).collect())
        .unwrap_or_default();
    if !out.ends_with('.') {
        out.push('.');
    }
    out
}

pub const NOT_AN_IMAGE: &str = "This file isn't a supported image.";

fn image_format(f: ImageFormat) -> image::ImageFormat {
    match f {
        ImageFormat::Jpeg => image::ImageFormat::Jpeg,
        ImageFormat::Png => image::ImageFormat::Png,
        ImageFormat::Webp => image::ImageFormat::WebP,
    }
}

fn decoder_limits(limits: &ImageLimits) -> Limits {
    // Side and pixel caps are checked from the header (`check_dimensions`, with clear messages);
    // the allocation cap backs them up inside the decoders.
    let mut l = Limits::default();
    l.max_alloc = Some(u64::from(limits.max_original_megapixels) * 1_000_000 * MAX_BYTES_PER_PIXEL);
    l
}

/// A picture scaled in its own shape ([`scale`]), for text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scaled {
    /// Oriented dimensions of the original.
    pub width: u32,
    pub height: u32,
    /// `#RRGGBB`.
    pub accent_color: String,
    /// `(nominal width, WebP bytes)` in the order asked for; never wider than the original.
    pub variants: Vec<(u32, Vec<u8>)>,
}

/// Validates one original and scales it to `widths`, keeping its shape.
pub fn scale(bytes: &[u8], widths: &[u32], s: &Settings<'_>) -> Result<Scaled, Rejected> {
    let mut source = decode(bytes, s)?.into_rgba8();
    let (width, height) = source.dimensions();
    let mut sorted = widths.to_vec();
    sorted.sort_unstable_by(|a, b| b.cmp(a));
    let mut by_width = Vec::with_capacity(sorted.len());
    for nominal in sorted {
        let w = nominal.min(source.width()).max(1);
        if w != source.width() {
            let h = u64::from(source.height()) * u64::from(w) / u64::from(source.width());
            let h = u32::try_from(h).unwrap_or(u32::MAX).max(1);
            source = imageops::resize(&source, w, h, FilterType::Lanczos3);
        }
        by_width.push((nominal, encode_webp(&source, s.quality)?));
    }
    let variants = widths
        .iter()
        .filter_map(|n| by_width.iter().find(|(m, _)| m == n).cloned())
        .collect();
    Ok(Scaled {
        width,
        height,
        accent_color: accent_of(&source)?,
        variants,
    })
}

/// Validates and processes one original.
pub fn process(bytes: &[u8], crop: Option<Crop>, s: &Settings<'_>) -> Result<Processed, Rejected> {
    let limits = s.limits;
    let img = decode(bytes, s)?;
    let sha256: [u8; 32] = Sha256::digest(bytes).into();
    let (width, height) = (img.width(), img.height());

    let crop = media::resolve_crop(crop, width, height, limits.min_crop_px)
        .map_err(|e| Rejected(sentence(&e.to_string())))?;
    let square: RgbaImage = img
        .crop_imm(crop.x, crop.y, crop.size, crop.size)
        .into_rgba8();
    drop(img);

    let master_side = s.master_side_px.min(square.width()).max(1);
    let master_img = if master_side == square.width() {
        square.clone()
    } else {
        imageops::resize(&square, master_side, master_side, FilterType::Lanczos3)
    };
    let master = encode_lossless(&master_img)?;
    drop(master_img);
    let (variants, accent_color) =
        variants_and_accent(square, &limits.variant_sizes_px, s.quality, s.quality_small)?;

    Ok(Processed {
        width,
        height,
        crop,
        accent_color,
        sha256,
        variants,
        master,
    })
}

/// Checks that the original is what it claims to be and within the limits, and decodes it, oriented.
fn decode(bytes: &[u8], s: &Settings<'_>) -> Result<DynamicImage, Rejected> {
    let limits = s.limits;
    let format = media::sniff(bytes).ok_or_else(|| Rejected(NOT_AN_IMAGE.to_owned()))?;
    if format != s.declared
        || !limits
            .accepted_content_types
            .iter()
            .any(|t| t.eq_ignore_ascii_case(format.content_type()))
    {
        return Err(Rejected(format!(
            "This file isn't the type it claims to be ({}).",
            s.declared.content_type()
        )));
    }

    // Dimensions from the header first: a decompression bomb is refused before any pixel is decoded.
    let mut reader = ImageReader::with_format(Cursor::new(bytes), image_format(format));
    reader.limits(decoder_limits(limits));
    let mut decoder = reader.into_decoder().map_err(|e| refusal(&e, limits))?;
    let (raw_w, raw_h) = decoder.dimensions();
    media::check_dimensions(
        raw_w,
        raw_h,
        limits.max_original_side_px,
        limits.max_original_megapixels,
    )
    .map_err(|e| Rejected(sentence(&e.to_string())))?;
    let orientation = decoder
        .orientation()
        .map_err(|_| Rejected(NOT_AN_IMAGE.to_owned()))?;
    let mut img = DynamicImage::from_decoder(decoder).map_err(|e| refusal(&e, limits))?;
    // Orient, then keep only pixels: metadata (EXIF, GPS, ICC) never reaches the variants.
    img.apply_orientation(orientation);
    Ok(img)
}

/// Renders sizes and the accent colour from a master written by [`process`] (a square WebP). A file
/// that is not a square WebP within `max_side_px` is refused.
pub fn render(
    master: &[u8],
    sizes: &[u32],
    quality: u8,
    quality_small: u8,
    max_side_px: u32,
) -> Result<Rendered, Rejected> {
    if media::sniff(master) != Some(ImageFormat::Webp) {
        return Err(Rejected(NOT_AN_IMAGE.to_owned()));
    }
    let mut reader = ImageReader::with_format(Cursor::new(master), image::ImageFormat::WebP);
    let mut l = Limits::default();
    l.max_image_width = Some(max_side_px);
    l.max_image_height = Some(max_side_px);
    reader.limits(l);
    let img = reader
        .decode()
        .map_err(|_| Rejected(NOT_AN_IMAGE.to_owned()))?
        .into_rgba8();
    if img.width() != img.height() || img.width() == 0 {
        return Err(Rejected("The master picture isn't square.".to_owned()));
    }
    let sha256: [u8; 32] = Sha256::digest(master).into();
    let (variants, accent_color) = variants_and_accent(img, sizes, quality, quality_small)?;
    Ok(Rendered {
        accent_color,
        sha256,
        variants,
    })
}

/// Encoded variants: `(side in px, WebP bytes)`.
type Variants = Vec<(u32, Vec<u8>)>;

/// Variants (largest first from the square, each smaller from the previous, never upscaled) in the
/// order of `sizes`, and the accent colour of the smallest.
fn variants_and_accent(
    square: RgbaImage,
    sizes: &[u32],
    quality: u8,
    quality_small: u8,
) -> Result<(Variants, String), Rejected> {
    let mut sorted = sizes.to_vec();
    sorted.sort_unstable_by(|a, b| b.cmp(a));
    let smallest = sorted.last().copied().unwrap_or_default();
    let mut by_size = Vec::with_capacity(sorted.len());
    let mut source = square;
    for nominal in sorted {
        let side = media::variant_side(nominal, source.width());
        if side != source.width() {
            source = imageops::resize(&source, side, side, FilterType::Lanczos3);
        }
        let q = if nominal == smallest {
            quality_small
        } else {
            quality
        };
        by_size.push((nominal, encode_webp(&source, q)?));
    }
    let variants = sizes
        .iter()
        .filter_map(|n| by_size.iter().find(|(m, _)| m == n).cloned())
        .collect();

    Ok((variants, accent_of(&source)?))
}

/// The accent colour of a (small) picture.
fn accent_of(source: &RgbaImage) -> Result<String, Rejected> {
    let sample = imageops::resize(
        source,
        media::ACCENT_SAMPLE_SIDE,
        media::ACCENT_SAMPLE_SIDE,
        FilterType::Triangle,
    );
    let pixels: Vec<[u8; 4]> = sample.pixels().map(|p| p.0).collect();
    let accent = media::accent_colour(&pixels).ok_or_else(|| Rejected(NOT_AN_IMAGE.to_owned()))?;
    Ok(media::hex(accent))
}

/// Lossless WebP of the square, for the master.
fn encode_lossless(img: &RgbaImage) -> Result<Vec<u8>, Rejected> {
    let (w, h) = img.dimensions();
    webp::Encoder::from_rgba(img.as_raw(), w, h)
        .encode_simple(true, 100.0)
        .map(|m| m.to_vec())
        .map_err(|e| Rejected(format!("Encoding the picture failed ({e:?}).")))
}

fn refusal(err: &image::ImageError, limits: &ImageLimits) -> Rejected {
    match err {
        image::ImageError::Limits(_) => Rejected(sentence(
            &media::DimensionError::TooManyPixels {
                max_megapixels: limits.max_original_megapixels,
            }
            .to_string(),
        )),
        _ => Rejected(NOT_AN_IMAGE.to_owned()),
    }
}

/// Lossy WebP; opaque pictures are encoded without an alpha channel.
fn encode_webp(img: &RgbaImage, quality: u8) -> Result<Vec<u8>, Rejected> {
    let opaque = img.pixels().all(|p| p.0[3] == u8::MAX);
    let (w, h) = img.dimensions();
    let encoded = if opaque {
        let rgb = DynamicImage::ImageRgba8(img.clone()).into_rgb8();
        webp::Encoder::from_rgb(rgb.as_raw(), w, h).encode_simple(false, f32::from(quality))
    } else {
        webp::Encoder::from_rgba(img.as_raw(), w, h).encode_simple(false, f32::from(quality))
    };
    encoded
        .map(|m| m.to_vec())
        .map_err(|e| Rejected(format!("Encoding the picture failed ({e:?}).")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ExtendedColorType, ImageEncoder, Rgb, RgbImage, codecs};

    fn limits() -> ImageLimits {
        crate::ImageLimits::example()
    }

    fn settings(limits: &ImageLimits, declared: ImageFormat) -> Settings<'_> {
        Settings {
            limits,
            declared,
            quality: 80,
            quality_small: 85,
            master_side_px: 2048,
        }
    }

    #[test]
    fn writes_a_square_master_that_renders_the_same_sizes() {
        let l = limits();
        let bytes = png(&halves(1200, 700));
        let crop = Crop {
            x: 100,
            y: 50,
            size: 600,
        };
        let out = process(&bytes, Some(crop), &settings(&l, ImageFormat::Png)).unwrap();
        let master = decode_webp(&out.master);
        assert_eq!((master.width(), master.height()), (600, 600));
        let r = render(&out.master, &[64, 256, 1024], 80, 85, 2048).unwrap();
        let sides: Vec<(u32, u32)> = r
            .variants
            .iter()
            .map(|(n, b)| (*n, decode_webp(b).width()))
            .collect();
        assert_eq!(sides, vec![(64, 64), (256, 256), (1024, 600)]);
        // The master is lossless, so the accent is the one the CMS computed.
        assert_eq!(r.accent_color, out.accent_color);
        // A master larger than allowed, a non-square one and a non-WebP file are refused.
        assert!(render(&out.master, &[64], 80, 85, 300).is_err());
        assert!(render(&bytes, &[64], 80, 85, 2048).is_err());
        let wide = encode_lossless(&image::RgbaImage::new(20, 10)).unwrap();
        assert!(render(&wide, &[64], 80, 85, 2048).is_err());
    }

    /// Left half red, right half blue.
    fn halves(w: u32, h: u32) -> RgbImage {
        RgbImage::from_fn(w, h, |x, _| {
            if x < w / 2 {
                Rgb([220, 20, 20])
            } else {
                Rgb([20, 20, 220])
            }
        })
    }

    fn png(img: &RgbImage) -> Vec<u8> {
        let mut out = Vec::new();
        codecs::png::PngEncoder::new(&mut out)
            .write_image(
                img.as_raw(),
                img.width(),
                img.height(),
                ExtendedColorType::Rgb8,
            )
            .unwrap();
        out
    }

    fn jpeg(img: &RgbImage) -> Vec<u8> {
        let mut out = Vec::new();
        codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90)
            .write_image(
                img.as_raw(),
                img.width(),
                img.height(),
                ExtendedColorType::Rgb8,
            )
            .unwrap();
        out
    }

    fn decode_webp(webp: &[u8]) -> DynamicImage {
        image::load_from_memory_with_format(webp, image::ImageFormat::WebP).unwrap()
    }

    #[test]
    fn crops_resizes_and_takes_the_accent_from_the_crop() {
        let l = limits();
        let bytes = png(&halves(1200, 700));
        // The left (red) square only.
        let crop = Crop {
            x: 0,
            y: 0,
            size: 600,
        };
        let out = process(&bytes, Some(crop), &settings(&l, ImageFormat::Png)).unwrap();
        assert_eq!((out.width, out.height), (1200, 700));
        assert_eq!(out.crop, crop);
        let sides: Vec<(u32, u32)> = out
            .variants
            .iter()
            .map(|(n, b)| (*n, decode_webp(b).width()))
            .collect();
        // Never upscaled: the "1024" variant of a 600 px crop is 600 px.
        assert_eq!(sides, vec![(64, 64), (256, 256), (1024, 600)]);
        for (_, b) in &out.variants {
            let d = decode_webp(b);
            assert_eq!(d.width(), d.height());
            assert_eq!(&b[8..12], b"WEBP");
        }
        let [r, g, b] = hex_rgb(&out.accent_color);
        assert!(r > 180 && g < 60 && b < 60, "{}", out.accent_color);
        assert_eq!(out.sha256, <[u8; 32]>::from(Sha256::digest(&bytes)));
    }

    fn hex_rgb(hex: &str) -> [u8; 3] {
        let v = u32::from_str_radix(&hex[1..], 16).unwrap();
        [(v >> 16) as u8, (v >> 8) as u8, v as u8]
    }

    #[test]
    fn scales_in_its_own_shape() {
        let l = limits();
        let out = scale(
            &png(&halves(1200, 600)),
            &[800, 1600],
            &settings(&l, ImageFormat::Png),
        )
        .unwrap();
        assert_eq!((out.width, out.height), (1200, 600));
        let sizes: Vec<(u32, u32, u32)> = out
            .variants
            .iter()
            .map(|(n, b)| (*n, decode_webp(b).width(), decode_webp(b).height()))
            .collect();
        // Never wider than the original.
        assert_eq!(sizes, vec![(800, 800, 400), (1600, 1200, 600)]);
        assert!(out.accent_color.starts_with('#'));
        // No smallest side: a banner is fine, and so is an icon.
        let wide = scale(
            &png(&halves(900, 40)),
            &[800],
            &settings(&l, ImageFormat::Png),
        )
        .unwrap();
        assert_eq!(decode_webp(&wide.variants[0].1).height(), 35);
        assert!(scale(b"GIF89a", &[800], &settings(&l, ImageFormat::Png)).is_err());
    }

    #[test]
    fn no_crop_means_the_centre_square() {
        let l = limits();
        let out = process(
            &jpeg(&halves(900, 300)),
            None,
            &settings(&l, ImageFormat::Jpeg),
        )
        .unwrap();
        assert_eq!(
            out.crop,
            Crop {
                x: 300,
                y: 0,
                size: 300
            }
        );
        assert_eq!(decode_webp(&out.variants[2].1).width(), 300);
    }

    #[test]
    fn rejects_bad_crops() {
        let l = limits();
        let bytes = png(&halves(800, 600));
        let s = settings(&l, ImageFormat::Png);
        let outside = process(
            &bytes,
            Some(Crop {
                x: 300,
                y: 0,
                size: 600,
            }),
            &s,
        )
        .unwrap_err();
        assert_eq!(
            outside.0,
            "The crop must lie inside the picture (800 × 600 pixels)."
        );
        let small = process(
            &bytes,
            Some(Crop {
                x: 0,
                y: 0,
                size: 100,
            }),
            &s,
        )
        .unwrap_err();
        assert_eq!(small.0, "The crop is too small: at least 256 × 256 pixels.");
        // Too small for any crop.
        let tiny = process(&png(&halves(300, 200)), None, &s).unwrap_err();
        assert!(tiny.0.starts_with("The crop is too small"), "{}", tiny.0);
    }

    #[test]
    fn rejects_files_that_are_not_what_they_claim() {
        let l = limits();
        let bytes = png(&halves(400, 400));
        let err = process(&bytes, None, &settings(&l, ImageFormat::Jpeg)).unwrap_err();
        assert_eq!(
            err.0,
            "This file isn't the type it claims to be (image/jpeg)."
        );
        let err = process(b"GIF89a not really", None, &settings(&l, ImageFormat::Png)).unwrap_err();
        assert_eq!(err.0, NOT_AN_IMAGE);
        // Right magic bytes, broken body.
        let mut broken = bytes.clone();
        broken.truncate(40);
        let err = process(&broken, None, &settings(&l, ImageFormat::Png)).unwrap_err();
        assert_eq!(err.0, NOT_AN_IMAGE);
    }

    #[test]
    fn refuses_decompression_bombs_from_the_header() {
        let mut l = limits();
        l.max_original_megapixels = 1;
        l.max_original_side_px = 12_000;
        // A 2000 × 1000 PNG (2 MP) of one colour compresses to a few KB.
        let bytes = png(&RgbImage::from_pixel(2000, 1000, Rgb([1, 2, 3])));
        assert!(bytes.len() < 50_000);
        let err = process(&bytes, None, &settings(&l, ImageFormat::Png)).unwrap_err();
        assert_eq!(err.0, "Pictures can have up to 1 megapixels.");
        l.max_original_megapixels = 60;
        l.max_original_side_px = 1500;
        let err = process(&bytes, None, &settings(&l, ImageFormat::Png)).unwrap_err();
        assert_eq!(
            err.0,
            "Pictures can be up to 1500 pixels on their longest side."
        );
    }

    #[test]
    fn applies_exif_orientation_before_cropping() {
        // A JPEG 600 × 300 tagged "rotate 90° CW" (orientation 6) is 300 × 600 as seen.
        let l = limits();
        let jpeg = jpeg(&halves(600, 300));
        let tagged = with_exif_orientation(&jpeg, 6);
        let out = process(&tagged, None, &settings(&l, ImageFormat::Jpeg)).unwrap();
        assert_eq!((out.width, out.height), (300, 600));
        assert_eq!(out.crop.size, 300);
    }

    /// Inserts an APP1 EXIF segment with one orientation tag after the SOI marker.
    fn with_exif_orientation(jpeg: &[u8], orientation: u8) -> Vec<u8> {
        let tiff: Vec<u8> = [
            b"MM\0\x2a\0\0\0\x08".as_slice(),
            &[0, 1],                                               // one IFD entry
            &[0x01, 0x12, 0, 3, 0, 0, 0, 1, 0, orientation, 0, 0], // Orientation, SHORT, 1
            &[0, 0, 0, 0],                                         // no next IFD
        ]
        .concat();
        let payload = [b"Exif\0\0".as_slice(), &tiff].concat();
        let len = u16::try_from(payload.len() + 2).unwrap().to_be_bytes();
        [&jpeg[..2], &[0xFF, 0xE1], &len, &payload, &jpeg[2..]].concat()
    }
}
