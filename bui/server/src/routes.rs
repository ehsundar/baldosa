//! Screen routes: literal segments and `{name}` captures (`/tile/{x}/{y}/actions`).

use std::collections::BTreeMap;

/// Matches `path` (no query) against `pattern`, returning the captures. A capture never matches an
/// empty segment.
pub fn match_route(pattern: &str, path: &str) -> Option<BTreeMap<String, String>> {
    let mut p = pattern.split('/');
    let mut s = path.split('/');
    let mut captures = BTreeMap::new();
    loop {
        match (p.next(), s.next()) {
            (None, None) => return Some(captures),
            (Some(pat), Some(seg)) => {
                if let Some(name) = pat.strip_prefix('{').and_then(|n| n.strip_suffix('}')) {
                    if seg.is_empty() {
                        return None;
                    }
                    captures.insert(name.to_owned(), seg.to_owned());
                } else if pat != seg {
                    return None;
                }
            }
            _ => return None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn routes_match_literals_and_captures() {
        let m = match_route("/tile/{x}/{y}/actions", "/tile/3/-4/actions").unwrap();
        assert_eq!(m["x"], "3");
        assert_eq!(m["y"], "-4");
        assert!(match_route("/tile/{x}/{y}/actions", "/tile/3/-4").is_none());
        assert!(match_route("/tile/{x}/{y}/actions", "/tile//-4/actions").is_none());
        assert!(match_route("/me", "/me").unwrap().is_empty());
        assert!(match_route("/me", "/me/x").is_none());
    }
}
