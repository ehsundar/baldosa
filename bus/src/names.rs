//! Topic and pattern grammar: dot-separated segments of `[a-z0-9_-]`; a pattern may use `*` for one
//! segment and `#` (last only) for the rest, including nothing.

fn is_segment(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

/// An app's name, the first segment of its topics and its subscriptions' and schedules' names.
pub fn is_app(s: &str) -> bool {
    is_segment(s)
}

/// `name` (a topic, a subscription or schedule name) belongs to `app`: it starts with `<app>.`.
pub fn owns(app: &str, name: &str) -> bool {
    name.strip_prefix(app)
        .is_some_and(|rest| rest.starts_with('.') && rest.len() > 1)
}

/// `store.order.paid`, `cms.document.saved`, `tiles.rentals.sweep`.
pub fn is_topic(s: &str) -> bool {
    !s.is_empty() && s.split('.').all(is_segment)
}

/// A topic, or one with `*` segments and an optional final `#`: `grant.*`, `order.#`, `#`.
pub fn is_pattern(s: &str) -> bool {
    let segments: Vec<&str> = s.split('.').collect();
    let last = segments.len().saturating_sub(1);
    !s.is_empty()
        && segments
            .iter()
            .enumerate()
            .all(|(i, seg)| is_segment(seg) || *seg == "*" || (*seg == "#" && i == last))
}

/// The Rust twin of `bus.topic_matches` (tests check they agree).
pub fn matches(pattern: &str, topic: &str) -> bool {
    let p: Vec<&str> = pattern.split('.').collect();
    let t: Vec<&str> = topic.split('.').collect();
    for (i, seg) in p.iter().enumerate() {
        if *seg == "#" {
            return true;
        }
        match t.get(i) {
            Some(ts) if *seg == "*" || seg == ts => {}
            _ => return false,
        }
    }
    p.len() == t.len()
}

/// Subscription and schedule names: a topic-like name (`fulfil`, `deliver.baldosa`, `rentals-sweep`).
pub fn is_name(s: &str) -> bool {
    is_topic(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grammar() {
        assert!(is_topic("order.paid"));
        assert!(is_topic("rentals.sweep-2"));
        for bad in ["", ".", "order.", "Order", "order.*", "a..b", "a b"] {
            assert!(!is_topic(bad), "{bad:?}");
        }
        for ok in ["grant.*", "order.#", "#", "*.paid", "a.b"] {
            assert!(is_pattern(ok), "{ok:?}");
        }
        for bad in ["#.paid", "a.#.b", "a.**", ""] {
            assert!(!is_pattern(bad), "{bad:?}");
        }
    }

    #[test]
    fn matching() {
        let cases = [
            ("grant.*", "grant.issued", true),
            ("grant.*", "grant", false),
            ("grant.*", "grant.issued.late", false),
            ("order.#", "order", true),
            ("order.#", "order.paid.late", true),
            ("#", "anything.at.all", true),
            ("*.paid", "order.paid", true),
            ("order.paid", "order.paid", true),
            ("order.paid", "order.refunded", false),
        ];
        for (p, t, want) in cases {
            assert_eq!(matches(p, t), want, "{p} ~ {t}");
        }
    }
}
