//! Media rules (`media/docs/media-pipeline.md`): accepted formats and magic bytes, upload slot checks,
//! square crops, variant sizes and the accent colour. Pure: the image worker decodes and encodes, this
//! module decides.

use thiserror::Error;

/// Image formats accepted for originals (`limits.images.accepted_content_types` narrows this further).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ImageFormat {
    Jpeg,
    Png,
    Webp,
}

impl ImageFormat {
    pub const ALL: [ImageFormat; 3] = [Self::Jpeg, Self::Png, Self::Webp];

    pub fn content_type(self) -> &'static str {
        match self {
            Self::Jpeg => "image/jpeg",
            Self::Png => "image/png",
            Self::Webp => "image/webp",
        }
    }

    /// The format of a declared `Content-Type` (case-insensitive, parameters ignored).
    pub fn from_content_type(content_type: &str) -> Option<Self> {
        let essence = content_type.split(';').next().unwrap_or_default().trim();
        Self::ALL
            .into_iter()
            .find(|f| f.content_type().eq_ignore_ascii_case(essence))
    }
}

/// How many leading bytes [`sniff`] needs.
pub const SNIFF_BYTES: usize = 12;

/// The format given by an object's magic bytes, or `None` for anything else.
pub fn sniff(bytes: &[u8]) -> Option<ImageFormat> {
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some(ImageFormat::Jpeg)
    } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(ImageFormat::Png)
    } else if bytes.len() >= SNIFF_BYTES && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some(ImageFormat::Webp)
    } else {
        None
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum UploadError {
    #[error("this file type isn't supported; use {accepted}")]
    UnsupportedType { accepted: String },
    #[error("the file is empty")]
    Empty,
    #[error("files can be up to {max_mb} MB")]
    TooLarge { max_bytes: u64, max_mb: u64 },
}

/// Checks an upload slot request: the declared type must be accepted, the declared size within
/// `1..=max_bytes`. Returns the declared format.
pub fn check_upload_request(
    content_type: &str,
    size_bytes: u64,
    accepted: &[String],
    max_bytes: u64,
) -> Result<ImageFormat, UploadError> {
    let format = ImageFormat::from_content_type(content_type)
        .filter(|f| {
            accepted
                .iter()
                .any(|a| a.eq_ignore_ascii_case(f.content_type()))
        })
        .ok_or_else(|| UploadError::UnsupportedType {
            accepted: describe_types(accepted),
        })?;
    check_size(size_bytes, max_bytes)?;
    Ok(format)
}

/// `1 ≤ size ≤ max_bytes`.
pub fn check_size(size_bytes: u64, max_bytes: u64) -> Result<(), UploadError> {
    if size_bytes == 0 {
        Err(UploadError::Empty)
    } else if size_bytes > max_bytes {
        Err(UploadError::TooLarge {
            max_bytes,
            max_mb: max_bytes / (1024 * 1024),
        })
    } else {
        Ok(())
    }
}

/// "JPEG, PNG or WebP" from accepted content types.
pub fn describe_types(accepted: &[String]) -> String {
    let names: Vec<&str> = accepted
        .iter()
        .map(|t| match ImageFormat::from_content_type(t) {
            Some(ImageFormat::Jpeg) => "JPEG",
            Some(ImageFormat::Png) => "PNG",
            Some(ImageFormat::Webp) => "WebP",
            None => t.as_str(),
        })
        .collect();
    match names.as_slice() {
        [] => String::new(),
        [one] => (*one).to_owned(),
        [init @ .., last] => format!("{} or {last}", init.join(", ")),
    }
}

/// A square crop in the pixel space of the EXIF-oriented original.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Crop {
    pub x: u32,
    pub y: u32,
    pub size: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum CropError {
    #[error("the crop is too small: at least {min} × {min} pixels")]
    TooSmall { min: u32 },
    #[error("the crop must lie inside the picture ({width} × {height} pixels)")]
    OutsideImage { width: u32, height: u32 },
}

/// Checks a crop before the picture's dimensions are known (on complete): at least `min` and at most
/// `max_side` pixels, and not reaching beyond `max_side`.
pub fn check_crop_request(crop: Crop, min: u32, max_side: u32) -> Result<Crop, CropError> {
    if crop.size < min {
        return Err(CropError::TooSmall { min });
    }
    let fits = |start: u32| {
        start
            .checked_add(crop.size)
            .is_some_and(|end| end <= max_side)
    };
    if !fits(crop.x) || !fits(crop.y) {
        return Err(CropError::OutsideImage {
            width: max_side,
            height: max_side,
        });
    }
    Ok(crop)
}

/// The largest centred square of a `width × height` picture.
pub fn centre_crop(width: u32, height: u32) -> Crop {
    let size = width.min(height);
    Crop {
        x: (width - size) / 2,
        y: (height - size) / 2,
        size,
    }
}

/// The crop the worker applies: the requested one (or the centre square), which must be at least
/// `min` pixels and fully inside the oriented `width × height` picture.
pub fn resolve_crop(
    requested: Option<Crop>,
    width: u32,
    height: u32,
    min: u32,
) -> Result<Crop, CropError> {
    let crop = requested.unwrap_or_else(|| centre_crop(width, height));
    if crop.size < min {
        return Err(CropError::TooSmall { min });
    }
    let inside = |start: u32, extent: u32| {
        start
            .checked_add(crop.size)
            .is_some_and(|end| end <= extent)
    };
    if !inside(crop.x, width) || !inside(crop.y, height) {
        return Err(CropError::OutsideImage { width, height });
    }
    Ok(crop)
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum DimensionError {
    #[error("the picture has no pixels")]
    Empty,
    #[error("pictures can be up to {max_side} pixels on their longest side")]
    TooLarge { max_side: u32 },
    #[error("pictures can have up to {max_megapixels} megapixels")]
    TooManyPixels { max_megapixels: u32 },
}

/// Dimension caps, checked from the header before decoding (decompression bombs).
pub fn check_dimensions(
    width: u32,
    height: u32,
    max_side: u32,
    max_megapixels: u32,
) -> Result<(), DimensionError> {
    if width == 0 || height == 0 {
        return Err(DimensionError::Empty);
    }
    if width.max(height) > max_side {
        return Err(DimensionError::TooLarge { max_side });
    }
    if u64::from(width) * u64::from(height) > u64::from(max_megapixels) * 1_000_000 {
        return Err(DimensionError::TooManyPixels { max_megapixels });
    }
    Ok(())
}

/// Pixel side of the variant published as `nominal` (`i/{id}/{nominal}.webp`): never upscaled, so a
/// 700 px crop yields a 700 px "1024" variant.
pub fn variant_side(nominal: u32, crop_size: u32) -> u32 {
    nominal.min(crop_size)
}

/// Pictures are reduced to this many pixels per side before the accent colour is computed.
pub const ACCENT_SAMPLE_SIDE: u32 = 32;
/// Pixels with less alpha than this are ignored by [`accent_colour`].
const ACCENT_MIN_ALPHA: u8 = 32;
const ACCENT_CLUSTERS: usize = 4;
const ACCENT_MAX_ITERATIONS: usize = 20;
/// OKLab chroma below this counts as grey.
const GREY_CHROMA: f32 = 0.04;
/// A colourful cluster must cover at least this share of the pixels to win over a grey majority.
const COLOURFUL_MIN_SHARE: f32 = 0.1;

#[derive(Debug, Clone, Copy, PartialEq)]
struct Lab {
    l: f32,
    a: f32,
    b: f32,
}

impl Lab {
    fn chroma(self) -> f32 {
        self.a.hypot(self.b)
    }

    fn distance2(self, o: Lab) -> f32 {
        (self.l - o.l).powi(2) + (self.a - o.a).powi(2) + (self.b - o.b).powi(2)
    }
}

fn srgb_to_linear(c: u8) -> f32 {
    let c = f32::from(c) / 255.0;
    if c <= 0.040_45 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb(c: f32) -> u8 {
    let c = c.clamp(0.0, 1.0);
    let s = if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    };
    // Clamped to 0..=255 first, so the cast cannot truncate.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let v = (s * 255.0).round().clamp(0.0, 255.0) as u8;
    v
}

fn to_oklab([r, g, b]: [u8; 3]) -> Lab {
    let (r, g, b) = (srgb_to_linear(r), srgb_to_linear(g), srgb_to_linear(b));
    let l = 0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b;
    let m = 0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b;
    let s = 0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b;
    let (l, m, s) = (l.cbrt(), m.cbrt(), s.cbrt());
    Lab {
        l: 0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
        a: 1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
        b: 0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
    }
}

fn from_oklab(c: Lab) -> [u8; 3] {
    let l = c.l + 0.396_337_78 * c.a + 0.215_803_76 * c.b;
    let m = c.l - 0.105_561_346 * c.a - 0.063_854_17 * c.b;
    let s = c.l - 0.089_484_18 * c.a - 1.291_485_5 * c.b;
    let (l, m, s) = (l.powi(3), m.powi(3), s.powi(3));
    [
        linear_to_srgb(4.076_741_7 * l - 3.307_711_6 * m + 0.230_969_94 * s),
        linear_to_srgb(-1.268_438 * l + 2.609_757_4 * m - 0.341_319_38 * s),
        linear_to_srgb(-0.004_196_086_3 * l - 0.703_418_6 * m + 1.707_614_7 * s),
    ]
}

/// The accent colour of a (downscaled, [`ACCENT_SAMPLE_SIDE`]²) RGBA picture (`media/docs/media-pipeline.md`
/// §4): pixels in OKLab, near-transparent ones ignored, k-means with k = 4 from a deterministic start
/// (quantiles of lightness); the largest cluster wins, unless it is near-grey and a colourful cluster
/// covers at least a tenth of the picture, then the most saturated such cluster wins. A fully
/// transparent picture uses every pixel. `None` only for an empty slice.
pub fn accent_colour(pixels: &[[u8; 4]]) -> Option<[u8; 3]> {
    let mut points: Vec<Lab> = pixels
        .iter()
        .filter(|p| p[3] >= ACCENT_MIN_ALPHA)
        .map(|p| to_oklab([p[0], p[1], p[2]]))
        .collect();
    if points.is_empty() {
        points = pixels
            .iter()
            .map(|p| to_oklab([p[0], p[1], p[2]]))
            .collect();
    }
    if points.is_empty() {
        return None;
    }
    let k = ACCENT_CLUSTERS.min(points.len());

    // Deterministic start: the points at the lightness quantiles (i + ½) / k.
    let mut by_lightness = points.clone();
    by_lightness.sort_by(|a, b| a.l.total_cmp(&b.l));
    let mut centres: Vec<Lab> = (0..k)
        .map(|i| by_lightness[(2 * i + 1) * by_lightness.len() / (2 * k)])
        .collect();

    let mut assignment = vec![usize::MAX; points.len()];
    for _ in 0..ACCENT_MAX_ITERATIONS {
        let mut changed = false;
        for (slot, p) in assignment.iter_mut().zip(&points) {
            let nearest = nearest(&centres, *p);
            if *slot != nearest {
                *slot = nearest;
                changed = true;
            }
        }
        if !changed {
            break;
        }
        let mut sums = vec![(0.0f32, 0.0f32, 0.0f32, 0usize); k];
        for (&c, p) in assignment.iter().zip(&points) {
            let s = &mut sums[c];
            s.0 += p.l;
            s.1 += p.a;
            s.2 += p.b;
            s.3 += 1;
        }
        for (centre, (l, a, b, n)) in centres.iter_mut().zip(sums) {
            if n > 0 {
                #[allow(clippy::cast_precision_loss)]
                let n = n as f32;
                *centre = Lab {
                    l: l / n,
                    a: a / n,
                    b: b / n,
                };
            }
        }
    }

    let mut counts = vec![0usize; k];
    for &c in &assignment {
        counts[c] += 1;
    }
    // Largest cluster; ties go to the earlier (darker-seeded) one.
    let largest = (0..k).fold(0, |best, i| if counts[i] > counts[best] { i } else { best });
    let mut chosen = largest;
    if centres[largest].chroma() < GREY_CHROMA {
        #[allow(clippy::cast_precision_loss)]
        let total = points.len() as f32;
        let colourful = (0..k)
            .filter(|&i| {
                #[allow(clippy::cast_precision_loss)]
                let share = counts[i] as f32 / total;
                share >= COLOURFUL_MIN_SHARE && centres[i].chroma() >= GREY_CHROMA
            })
            .max_by(|&i, &j| centres[i].chroma().total_cmp(&centres[j].chroma()));
        if let Some(i) = colourful {
            chosen = i;
        }
    }
    Some(from_oklab(centres[chosen]))
}

fn nearest(centres: &[Lab], p: Lab) -> usize {
    let mut best = 0;
    let mut best_d = f32::INFINITY;
    for (i, c) in centres.iter().enumerate() {
        let d = c.distance2(p);
        if d < best_d {
            best = i;
            best_d = d;
        }
    }
    best
}

/// `#RRGGBB`, upper case (the format of `images.accent_color`).
pub fn hex([r, g, b]: [u8; 3]) -> String {
    format!("#{r:02X}{g:02X}{b:02X}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn types() -> Vec<String> {
        ["image/jpeg", "image/png", "image/webp"]
            .map(String::from)
            .to_vec()
    }

    #[test]
    fn sniffs_magic_bytes() {
        assert_eq!(
            sniff(&[0xFF, 0xD8, 0xFF, 0xE0, 0, 0]),
            Some(ImageFormat::Jpeg)
        );
        assert_eq!(
            sniff(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR"),
            Some(ImageFormat::Png)
        );
        assert_eq!(sniff(b"RIFF\x10\0\0\0WEBPVP8 "), Some(ImageFormat::Webp));
        assert_eq!(sniff(b"RIFF\x10\0\0\0WAVEfmt "), None);
        assert_eq!(sniff(b"GIF89a......"), None);
        assert_eq!(sniff(b"<svg xmlns="), None);
        assert_eq!(sniff(b""), None);
        assert_eq!(sniff(b"RIFF"), None);
    }

    #[test]
    fn content_types_map_to_formats() {
        assert_eq!(
            ImageFormat::from_content_type("IMAGE/JPEG"),
            Some(ImageFormat::Jpeg)
        );
        assert_eq!(
            ImageFormat::from_content_type("image/png; charset=binary"),
            Some(ImageFormat::Png)
        );
        assert_eq!(ImageFormat::from_content_type("image/heic"), None);
        for f in ImageFormat::ALL {
            assert_eq!(ImageFormat::from_content_type(f.content_type()), Some(f));
        }
    }

    #[test]
    fn upload_requests_are_checked_against_the_caps() {
        let max = 25 * 1024 * 1024;
        assert_eq!(
            check_upload_request("image/webp", 1, &types(), max),
            Ok(ImageFormat::Webp)
        );
        assert_eq!(
            check_upload_request("image/jpeg", max, &types(), max),
            Ok(ImageFormat::Jpeg)
        );
        assert_eq!(
            check_upload_request("image/jpeg", max + 1, &types(), max),
            Err(UploadError::TooLarge {
                max_bytes: max,
                max_mb: 25
            })
        );
        assert_eq!(
            check_upload_request("image/jpeg", 0, &types(), max),
            Err(UploadError::Empty)
        );
        let err = check_upload_request("image/gif", 10, &types(), max).unwrap_err();
        assert_eq!(
            err.to_string(),
            "this file type isn't supported; use JPEG, PNG or WebP"
        );
        // A known format that config does not accept.
        let only_jpeg = vec!["image/jpeg".to_owned()];
        assert!(check_upload_request("image/png", 10, &only_jpeg, max).is_err());
    }

    #[test]
    fn crop_requests_need_the_minimum_and_stay_within_the_side_cap() {
        let c = |x, y, size| Crop { x, y, size };
        assert_eq!(
            check_crop_request(c(0, 0, 256), 256, 12_000),
            Ok(c(0, 0, 256))
        );
        assert_eq!(
            check_crop_request(c(0, 0, 255), 256, 12_000),
            Err(CropError::TooSmall { min: 256 })
        );
        assert!(check_crop_request(c(11_745, 0, 256), 256, 12_000).is_err());
        assert!(check_crop_request(c(11_744, 11_744, 256), 256, 12_000).is_ok());
        assert!(check_crop_request(c(u32::MAX, 0, 256), 256, 12_000).is_err());
    }

    #[test]
    fn crops_resolve_inside_the_oriented_picture() {
        let c = |x, y, size| Crop { x, y, size };
        assert_eq!(centre_crop(4000, 3000), c(500, 0, 3000));
        assert_eq!(centre_crop(3000, 4001), c(0, 500, 3000));
        assert_eq!(centre_crop(300, 300), c(0, 0, 300));
        assert_eq!(resolve_crop(None, 4000, 3000, 256), Ok(c(500, 0, 3000)));
        assert_eq!(
            resolve_crop(Some(c(1000, 0, 3000)), 4000, 3000, 256),
            Ok(c(1000, 0, 3000))
        );
        assert_eq!(
            resolve_crop(Some(c(1001, 0, 3000)), 4000, 3000, 256),
            Err(CropError::OutsideImage {
                width: 4000,
                height: 3000
            })
        );
        assert_eq!(
            resolve_crop(Some(c(0, 1, 3000)), 4000, 3000, 256),
            Err(CropError::OutsideImage {
                width: 4000,
                height: 3000
            })
        );
        assert_eq!(
            resolve_crop(Some(c(0, 0, 200)), 4000, 3000, 256),
            Err(CropError::TooSmall { min: 256 })
        );
        // A picture too small for any acceptable crop.
        assert_eq!(
            resolve_crop(None, 1000, 200, 256),
            Err(CropError::TooSmall { min: 256 })
        );
    }

    #[test]
    fn dimensions_are_capped_by_side_and_megapixels() {
        assert_eq!(check_dimensions(12_000, 5_000, 12_000, 60), Ok(()));
        assert_eq!(
            check_dimensions(12_001, 10, 12_000, 60),
            Err(DimensionError::TooLarge { max_side: 12_000 })
        );
        assert_eq!(
            check_dimensions(10_000, 6_001, 12_000, 60),
            Err(DimensionError::TooManyPixels { max_megapixels: 60 })
        );
        assert_eq!(check_dimensions(10_000, 6_000, 12_000, 60), Ok(()));
        assert_eq!(
            check_dimensions(0, 10, 12_000, 60),
            Err(DimensionError::Empty)
        );
    }

    #[test]
    fn variants_are_never_upscaled() {
        assert_eq!(variant_side(1024, 700), 700);
        assert_eq!(variant_side(256, 700), 256);
        assert_eq!(variant_side(64, 4000), 64);
        assert_eq!(variant_side(1024, 1024), 1024);
    }

    fn solid(rgb: [u8; 3], n: usize) -> Vec<[u8; 4]> {
        vec![[rgb[0], rgb[1], rgb[2], 255]; n]
    }

    #[test]
    fn oklab_round_trips() {
        for rgb in [
            [0, 0, 0],
            [255, 255, 255],
            [255, 0, 0],
            [12, 200, 99],
            [59, 130, 246],
        ] {
            assert_eq!(from_oklab(to_oklab(rgb)), rgb);
        }
    }

    #[test]
    fn a_solid_picture_has_its_own_colour() {
        assert_eq!(
            accent_colour(&solid([59, 130, 246], 1024)),
            Some([59, 130, 246])
        );
        assert_eq!(accent_colour(&solid([0, 0, 0], 1)), Some([0, 0, 0]));
        assert_eq!(accent_colour(&[]), None);
    }

    #[test]
    fn the_largest_cluster_wins() {
        let mut px = solid([200, 30, 30], 700);
        px.extend(solid([30, 30, 200], 300));
        assert_eq!(accent_colour(&px), Some([200, 30, 30]));
    }

    #[test]
    fn a_grey_majority_yields_to_a_colourful_cluster() {
        let mut px = solid([128, 128, 128], 800);
        px.extend(solid([240, 200, 20], 200));
        assert_eq!(accent_colour(&px), Some([240, 200, 20]));
        // A colourful speck does not.
        let mut px = solid([128, 128, 128], 980);
        px.extend(solid([240, 200, 20], 20));
        assert_eq!(accent_colour(&px), Some([128, 128, 128]));
    }

    #[test]
    fn near_transparent_pixels_are_ignored() {
        let mut px = vec![[255, 0, 0, 0]; 900];
        px.extend(solid([0, 160, 0], 100));
        assert_eq!(accent_colour(&px), Some([0, 160, 0]));
        // All transparent: every pixel counts.
        assert_eq!(accent_colour(&[[9, 9, 9, 0]; 4]), Some([9, 9, 9]));
    }

    #[test]
    fn accent_is_deterministic() {
        let px: Vec<[u8; 4]> = (0..1024u32)
            .map(|i| {
                let v = u8::try_from(i % 251).unwrap();
                [v, v.wrapping_mul(7), v.wrapping_mul(13), 255]
            })
            .collect();
        let first = accent_colour(&px);
        for _ in 0..5 {
            assert_eq!(accent_colour(&px), first);
        }
    }

    #[test]
    fn hex_is_upper_case() {
        assert_eq!(hex([59, 130, 246]), "#3B82F6");
        assert_eq!(hex([0, 0, 0]), "#000000");
    }
}
