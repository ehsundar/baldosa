//! Generated seed pictures: a solid colour with up to two initials, encoded as WebP.
//!
//! Text uses a built-in 5 × 7 bitmap font (no font files, no system fonts), scaled with square cells.

use image::{ExtendedColorType, ImageEncoder, RgbImage, codecs::webp::WebPEncoder};

const GLYPH_W: u32 = 5;
const GLYPH_H: u32 = 7;
/// Share of the picture's side the text may span, in percent.
const TEXT_SPAN_PERCENT: u32 = 60;

/// Rows of a 5 × 7 glyph, `#` = ink. Upper-case letters and digits; anything else is blank.
fn glyph(c: char) -> [&'static str; 7] {
    match c {
        'A' => [
            " ### ", "#   #", "#   #", "#####", "#   #", "#   #", "#   #",
        ],
        'B' => [
            "#### ", "#   #", "#   #", "#### ", "#   #", "#   #", "#### ",
        ],
        'C' => [
            " ### ", "#   #", "#    ", "#    ", "#    ", "#   #", " ### ",
        ],
        'D' => [
            "#### ", "#   #", "#   #", "#   #", "#   #", "#   #", "#### ",
        ],
        'E' => [
            "#####", "#    ", "#    ", "#### ", "#    ", "#    ", "#####",
        ],
        'F' => [
            "#####", "#    ", "#    ", "#### ", "#    ", "#    ", "#    ",
        ],
        'G' => [
            " ### ", "#   #", "#    ", "# ###", "#   #", "#   #", " ####",
        ],
        'H' => [
            "#   #", "#   #", "#   #", "#####", "#   #", "#   #", "#   #",
        ],
        'I' => [
            " ### ", "  #  ", "  #  ", "  #  ", "  #  ", "  #  ", " ### ",
        ],
        'J' => [
            "  ###", "   # ", "   # ", "   # ", "   # ", "#  # ", " ##  ",
        ],
        'K' => [
            "#   #", "#  # ", "# #  ", "##   ", "# #  ", "#  # ", "#   #",
        ],
        'L' => [
            "#    ", "#    ", "#    ", "#    ", "#    ", "#    ", "#####",
        ],
        'M' => [
            "#   #", "## ##", "# # #", "# # #", "#   #", "#   #", "#   #",
        ],
        'N' => [
            "#   #", "##  #", "# # #", "#  ##", "#   #", "#   #", "#   #",
        ],
        'O' => [
            " ### ", "#   #", "#   #", "#   #", "#   #", "#   #", " ### ",
        ],
        'P' => [
            "#### ", "#   #", "#   #", "#### ", "#    ", "#    ", "#    ",
        ],
        'Q' => [
            " ### ", "#   #", "#   #", "#   #", "# # #", "#  # ", " ## #",
        ],
        'R' => [
            "#### ", "#   #", "#   #", "#### ", "# #  ", "#  # ", "#   #",
        ],
        'S' => [
            " ####", "#    ", "#    ", " ### ", "    #", "    #", "#### ",
        ],
        'T' => [
            "#####", "  #  ", "  #  ", "  #  ", "  #  ", "  #  ", "  #  ",
        ],
        'U' => [
            "#   #", "#   #", "#   #", "#   #", "#   #", "#   #", " ### ",
        ],
        'V' => [
            "#   #", "#   #", "#   #", "#   #", "#   #", " # # ", "  #  ",
        ],
        'W' => [
            "#   #", "#   #", "#   #", "# # #", "# # #", "# # #", " # # ",
        ],
        'X' => [
            "#   #", "#   #", " # # ", "  #  ", " # # ", "#   #", "#   #",
        ],
        'Y' => [
            "#   #", "#   #", " # # ", "  #  ", "  #  ", "  #  ", "  #  ",
        ],
        'Z' => [
            "#####", "    #", "   # ", "  #  ", " #   ", "#    ", "#####",
        ],
        '0' => [
            " ### ", "#   #", "#  ##", "# # #", "##  #", "#   #", " ### ",
        ],
        '1' => [
            "  #  ", " ##  ", "  #  ", "  #  ", "  #  ", "  #  ", " ### ",
        ],
        '2' => [
            " ### ", "#   #", "    #", "   # ", "  #  ", " #   ", "#####",
        ],
        '3' => [
            "#####", "   # ", "  #  ", "   # ", "    #", "#   #", " ### ",
        ],
        '4' => [
            "   # ", "  ## ", " # # ", "#  # ", "#####", "   # ", "   # ",
        ],
        '5' => [
            "#####", "#    ", "#### ", "    #", "    #", "#   #", " ### ",
        ],
        '6' => [
            "  ## ", " #   ", "#    ", "#### ", "#   #", "#   #", " ### ",
        ],
        '7' => [
            "#####", "    #", "   # ", "  #  ", " #   ", " #   ", " #   ",
        ],
        '8' => [
            " ### ", "#   #", "#   #", " ### ", "#   #", "#   #", " ### ",
        ],
        '9' => [
            " ### ", "#   #", "#   #", " ####", "    #", "   # ", " ##  ",
        ],
        _ => ["     "; 7],
    }
}

/// `#RRGGBB`, upper-case (the format of `images.accent_color`).
pub fn hex(rgb: [u8; 3]) -> String {
    format!("#{:02X}{:02X}{:02X}", rgb[0], rgb[1], rgb[2])
}

/// White on dark backgrounds, near-black on light ones (relative luminance, integer maths).
fn ink_for(bg: [u8; 3]) -> [u8; 3] {
    let [r, g, b] = bg.map(u32::from);
    let luma = 2_126 * r + 7_152 * g + 722 * b; // × 10 000
    if luma > 150 * 10_000 {
        [0x1F, 0x29, 0x37]
    } else {
        [0xFF, 0xFF, 0xFF]
    }
}

/// A `size × size` picture: `bg` filled, `text` (up to two characters) centred.
pub fn render(size: u32, bg: [u8; 3], text: &str) -> RgbImage {
    let mut img = RgbImage::from_pixel(size, size, image::Rgb(bg));
    let chars: Vec<char> = text.chars().take(2).collect();
    if chars.is_empty() {
        return img;
    }
    let n = u32::try_from(chars.len()).unwrap_or(1);
    // Glyphs plus one blank column between them, in cells.
    let cols = n * GLYPH_W + (n - 1);
    let cell = (size * TEXT_SPAN_PERCENT / 100 / cols).max(1);
    let (w, h) = (cols * cell, GLYPH_H * cell);
    let (x0, y0) = (size.saturating_sub(w) / 2, size.saturating_sub(h) / 2);
    let ink = image::Rgb(ink_for(bg));
    for (i, c) in (0u32..).zip(chars) {
        let gx = x0 + i * (GLYPH_W + 1) * cell;
        for (row, line) in (0u32..).zip(glyph(c)) {
            for (col, px) in (0u32..).zip(line.bytes()) {
                if px != b'#' {
                    continue;
                }
                for dy in 0..cell {
                    for dx in 0..cell {
                        let (x, y) = (gx + col * cell + dx, y0 + row * cell + dy);
                        if x < size && y < size {
                            img.put_pixel(x, y, ink);
                        }
                    }
                }
            }
        }
    }
    img
}

/// Lossless WebP (flat colours compress to a few hundred bytes).
pub fn webp(img: &RgbImage) -> Result<Vec<u8>, image::ImageError> {
    let mut out = Vec::new();
    WebPEncoder::new_lossless(&mut out).write_image(
        img.as_raw(),
        img.width(),
        img.height(),
        ExtendedColorType::Rgb8,
    )?;
    Ok(out)
}

/// Up to two upper-case initials from the first letters of the first two words.
pub fn initials(title: &str) -> String {
    title
        .split_whitespace()
        .filter_map(|w| w.chars().find(char::is_ascii_alphanumeric))
        .take(2)
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glyphs_are_five_by_seven() {
        for c in ('A'..='Z').chain('0'..='9') {
            let g = glyph(c);
            assert!(g.iter().all(|row| row.len() == 5), "{c}");
            assert!(g.iter().any(|row| row.contains('#')), "{c}");
        }
    }

    #[test]
    fn hex_is_upper_case() {
        assert_eq!(hex([0x3B, 0x82, 0xF6]), "#3B82F6");
        assert_eq!(hex([0, 0, 0]), "#000000");
    }

    #[test]
    fn initials_from_titles() {
        assert_eq!(initials("Ana's bakery"), "AB");
        assert_eq!(initials("lisbon flat for rent"), "LF");
        assert_eq!(initials("Studio"), "S");
        assert_eq!(initials("  "), "");
    }

    #[test]
    fn render_draws_contrasting_initials() {
        let bg = [0x3B, 0x82, 0xF6];
        let img = render(64, bg, "AB");
        assert_eq!(img.dimensions(), (64, 64));
        assert_eq!(img.get_pixel(0, 0).0, bg);
        let ink = img.pixels().filter(|p| p.0 == [0xFF, 0xFF, 0xFF]).count();
        assert!(ink > 0);
        // Light backgrounds get dark ink.
        let light = render(64, [0xFA, 0xF0, 0xC0], "Z");
        assert!(light.pixels().any(|p| p.0 == [0x1F, 0x29, 0x37]));
    }

    #[test]
    fn webp_has_a_riff_header() {
        let bytes = webp(&render(64, [10, 20, 30], "AB")).unwrap();
        assert_eq!(&bytes[..4], b"RIFF");
        assert_eq!(&bytes[8..12], b"WEBP");
    }
}
