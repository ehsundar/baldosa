//! Deep links to a tile: `/@{x},{y}`, e.g. `https://baldosa.ehsandar.dev/@12,-4`
//! (`docs/03-grid-and-rendering.md` §3, `docs/12-server-driven-ui.md` routes).

use thiserror::Error;

use super::parse_i32;

/// Why a path is not a deep link.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum DeepLinkError {
    #[error("a deep link path starts with \"/@\"")]
    MissingPrefix,
    #[error("a deep link is \"/@x,y\" with two integers")]
    Malformed,
}

/// The path of the deep link to tile `(x, y)`: `/@{x},{y}` in plain decimal.
pub fn format_deep_link(x: i32, y: i32) -> String {
    format!("/@{x},{y}")
}

/// Parses a URL **path** (no query or fragment; the caller strips those, and does not percent-decode)
/// of the form `/@{x},{y}`. Each integer is an optional `-` and one or more ASCII digits (leading
/// zeros allowed, `-0` is 0) whose value fits in `i32`. Nothing else is allowed: no `+`, spaces,
/// trailing slash or extra segments.
///
/// The coordinates are returned as written; the caller canonicalises them with the world bounds, so
/// `/@1000,3` is valid and shows `canonical(1000, 3)`.
pub fn parse_deep_link(path: &str) -> Result<(i32, i32), DeepLinkError> {
    let rest = path
        .strip_prefix("/@")
        .ok_or(DeepLinkError::MissingPrefix)?;
    let (x, y) = rest.split_once(',').ok_or(DeepLinkError::Malformed)?;
    match (parse_i32(x), parse_i32(y)) {
        (Some(x), Some(y)) => Ok((x, y)),
        _ => Err(DeepLinkError::Malformed),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        for (x, y) in [(0, 0), (12, -4), (-8, 7), (i32::MIN, i32::MAX)] {
            assert_eq!(parse_deep_link(&format_deep_link(x, y)), Ok((x, y)));
        }
        assert_eq!(format_deep_link(12, -4), "/@12,-4");
    }

    #[test]
    fn lenient_integers() {
        assert_eq!(parse_deep_link("/@1000,3"), Ok((1000, 3)));
        assert_eq!(parse_deep_link("/@-0,007"), Ok((0, 7)));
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
