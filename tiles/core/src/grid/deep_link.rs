//! Deep links to a tile: `/@{x},{y}`, optionally with the zoom as `/@{x},{y},{z}z`, e.g.
//! `https://baldosa.ehsandar.dev/@12,-4` or `/@12,-4,48z` (`tiles/docs/grid-and-rendering.md` §7.2).

use thiserror::Error;

use super::parse_i32;

/// Largest zoom a deep link can carry, in dp per tile. Part of the link grammar (five digits), not a
/// tunable cap: clients clamp the zoom to their own camera limits.
pub const MAX_DEEP_LINK_ZOOM_DP: u32 = 99_999;

/// Why a path is not a deep link.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum DeepLinkError {
    #[error("a deep link path starts with \"/@\"")]
    MissingPrefix,
    #[error("a deep link is \"/@x,y\" or \"/@x,y,{{z}}z\"")]
    Malformed,
}

/// A parsed deep link: the tile as written, and the zoom (tile size in dp) when the link has one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeepLink {
    pub x: i32,
    pub y: i32,
    pub zoom_dp: Option<u32>,
}

/// The path of the deep link to tile `(x, y)`: `/@{x},{y}` in plain decimal, plus `,{z}z` when a zoom
/// (tile size in dp, 1–[`MAX_DEEP_LINK_ZOOM_DP`]; clamped) is given.
pub fn format_deep_link(x: i32, y: i32, zoom_dp: Option<u32>) -> String {
    match zoom_dp {
        Some(z) => format!("/@{x},{y},{}z", z.clamp(1, MAX_DEEP_LINK_ZOOM_DP)),
        None => format!("/@{x},{y}"),
    }
}

/// Parses a URL **path** (no query or fragment; the caller strips those, and does not percent-decode)
/// of the form `/@{x},{y}` or `/@{x},{y},{z}z`. Each coordinate is an optional `-` and one or more
/// ASCII digits (leading zeros allowed, `-0` is 0) whose value fits in `i32`. The zoom is one or more
/// ASCII digits followed by a lowercase `z`, with a value from 1 to [`MAX_DEEP_LINK_ZOOM_DP`]. Nothing
/// else is allowed: no `+`, spaces, trailing slash or extra segments.
///
/// The coordinates are returned as written; the caller canonicalises them with the world bounds, so
/// `/@1000,3` is valid and shows `canonical(1000, 3)`.
pub fn parse_deep_link(path: &str) -> Result<DeepLink, DeepLinkError> {
    let rest = path
        .strip_prefix("/@")
        .ok_or(DeepLinkError::MissingPrefix)?;
    let mut parts = rest.split(',');
    let (Some(x), Some(y)) = (parts.next(), parts.next()) else {
        return Err(DeepLinkError::Malformed);
    };
    let zoom_dp = match parts.next() {
        None => None,
        Some(z) => Some(parse_zoom(z).ok_or(DeepLinkError::Malformed)?),
    };
    if parts.next().is_some() {
        return Err(DeepLinkError::Malformed);
    }
    match (parse_i32(x), parse_i32(y)) {
        (Some(x), Some(y)) => Ok(DeepLink { x, y, zoom_dp }),
        _ => Err(DeepLinkError::Malformed),
    }
}

fn parse_zoom(s: &str) -> Option<u32> {
    let digits = s.strip_suffix('z')?;
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let trimmed = digits.trim_start_matches('0');
    if trimmed.len() > 5 {
        return None;
    }
    let z: u32 = trimmed.parse().ok()?;
    (1..=MAX_DEEP_LINK_ZOOM_DP).contains(&z).then_some(z)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: i32, y: i32, zoom_dp: Option<u32>) -> Result<DeepLink, DeepLinkError> {
        Ok(DeepLink { x, y, zoom_dp })
    }

    #[test]
    fn round_trip() {
        for (x, y) in [(0, 0), (12, -4), (-8, 7), (i32::MIN, i32::MAX)] {
            for z in [None, Some(1), Some(48), Some(MAX_DEEP_LINK_ZOOM_DP)] {
                assert_eq!(parse_deep_link(&format_deep_link(x, y, z)), at(x, y, z));
            }
        }
        assert_eq!(format_deep_link(12, -4, None), "/@12,-4");
        assert_eq!(format_deep_link(12, -4, Some(48)), "/@12,-4,48z");
        assert_eq!(format_deep_link(0, 0, Some(0)), "/@0,0,1z");
        assert_eq!(format_deep_link(0, 0, Some(1_000_000)), "/@0,0,99999z");
    }

    #[test]
    fn lenient_integers() {
        assert_eq!(parse_deep_link("/@1000,3"), at(1000, 3, None));
        assert_eq!(parse_deep_link("/@-0,007"), at(0, 7, None));
        assert_eq!(parse_deep_link("/@1,2,048z"), at(1, 2, Some(48)));
    }

    #[test]
    fn rejects() {
        for (bad, err) in [
            ("", DeepLinkError::MissingPrefix),
            ("@1,2", DeepLinkError::MissingPrefix),
            ("/1,2", DeepLinkError::MissingPrefix),
            ("//@1,2", DeepLinkError::MissingPrefix),
            ("/@", DeepLinkError::Malformed),
            ("/@1", DeepLinkError::Malformed),
            ("/@1,", DeepLinkError::Malformed),
            ("/@,1", DeepLinkError::Malformed),
            ("/@1,2,3", DeepLinkError::Malformed),
            ("/@1,2,z", DeepLinkError::Malformed),
            ("/@1,2,0z", DeepLinkError::Malformed),
            ("/@1,2,100000z", DeepLinkError::Malformed),
            ("/@1,2,48Z", DeepLinkError::Malformed),
            ("/@1,2,-4z", DeepLinkError::Malformed),
            ("/@1,2,4.5z", DeepLinkError::Malformed),
            ("/@1,2,48z,1", DeepLinkError::Malformed),
            ("/@1,2,", DeepLinkError::Malformed),
            ("/@1,2/", DeepLinkError::Malformed),
            ("/@+1,2", DeepLinkError::Malformed),
            ("/@1, 2", DeepLinkError::Malformed),
            ("/@1.5,2", DeepLinkError::Malformed),
            ("/@2147483648,0", DeepLinkError::Malformed),
            ("/@1;2", DeepLinkError::Malformed),
            ("/@1%2C2", DeepLinkError::Malformed),
        ] {
            assert_eq!(parse_deep_link(bad), Err(err), "{bad:?}");
        }
    }
}
