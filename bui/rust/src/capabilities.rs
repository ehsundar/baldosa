//! Capability negotiation (`bui/docs/server-driven-ui.md` §9).
//!
//! Every UI request carries three headers:
//!
//! ```text
//! Baldosa-UI: 1.2                          # highest BUI version the client implements
//! Baldosa-Client: ios/1.4.0 (build 87)     # platform/app version
//! Baldosa-Islands: image_upload,colour_picker,tile_preview,sign_in
//! ```
//!
//! This module parses the header values (no HTTP types: the API passes `&str`s) into a
//! [`Capabilities`] value that screen builders and [`crate::Screen::for_client`] consume.

use std::{collections::BTreeSet, fmt, str::FromStr};

use thiserror::Error;

use crate::islands::IslandKind;

/// Header carrying the highest BUI version the client implements.
pub const HEADER_UI: &str = "Baldosa-UI";
/// Header carrying `platform/version (build N)`.
pub const HEADER_CLIENT: &str = "Baldosa-Client";
/// Header carrying the comma-separated native islands the client implements.
pub const HEADER_ISLANDS: &str = "Baldosa-Islands";

/// A BUI protocol version, `major.minor`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BuiVersion {
    pub major: u16,
    pub minor: u16,
}

impl BuiVersion {
    /// BUI 1.0: the frozen core every client implements.
    pub const V1_0: Self = Self::new(1, 0);
    /// BUI 1.1: `menu`, the `check` row leading, row `badges` and `indent`, more icons.
    pub const V1_1: Self = Self::new(1, 1);
    /// BUI 1.2: `embed`.
    pub const V1_2: Self = Self::new(1, 2);
    /// BUI 1.3: the screen's `document` (print layout), the `print` action, `hstack.wrap`.
    pub const V1_3: Self = Self::new(1, 3);
    /// BUI 1.4: `progress`.
    pub const V1_4: Self = Self::new(1, 4);
    /// BUI 1.5: spans with `code` and `strike`, `ok` results with `values`, the `editor` island.
    pub const V1_5: Self = Self::new(1, 5);
    /// BUI 1.6: `squares`, `stats`, `day_chart`.
    pub const V1_6: Self = Self::new(1, 6);
    /// BUI 1.7: an option's `image` and `shows`, the choice style `pictures`, the `pictures` component.
    pub const V1_7: Self = Self::new(1, 7);
    /// BUI 1.8: a section's `folded`, a toggle's `help` and `on_change`.
    pub const V1_8: Self = Self::new(1, 8);
    /// BUI 1.9: `meter`, `transcript`.
    pub const V1_9: Self = Self::new(1, 9);
    /// The highest version this server builds documents for.
    pub const CURRENT: Self = Self::V1_9;

    pub const fn new(major: u16, minor: u16) -> Self {
        Self { major, minor }
    }
}

impl fmt::Display for BuiVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}", self.major, self.minor)
    }
}

impl FromStr for BuiVersion {
    type Err = CapabilityError;

    /// Parses `major.minor` (both plain decimal integers, no signs or spaces).
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let bad = || CapabilityError::UiVersion(s.to_owned());
        let (major, minor) = s.trim().split_once('.').ok_or_else(bad)?;
        Ok(Self::new(
            parse_u16(major).ok_or_else(bad)?,
            parse_u16(minor).ok_or_else(bad)?,
        ))
    }
}

/// An app version, `major.minor.patch` (no pre-release or build metadata).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AppVersion {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

impl AppVersion {
    pub const fn new(major: u32, minor: u32, patch: u32) -> Self {
        Self {
            major,
            minor,
            patch,
        }
    }
}

impl fmt::Display for AppVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

impl FromStr for AppVersion {
    type Err = CapabilityError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let bad = || CapabilityError::AppVersion(s.to_owned());
        let mut parts = s.split('.');
        let mut next = || parts.next().and_then(parse_u32).ok_or_else(bad);
        let version = Self::new(next()?, next()?, next()?);
        if parts.next().is_some() {
            return Err(bad());
        }
        Ok(version)
    }
}

/// The client platform from `Baldosa-Client`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Platform {
    Web,
    Ios,
    Android,
    /// A platform this server does not know (kept so new clients are not rejected outright).
    Other(String),
}

impl Platform {
    pub fn as_str(&self) -> &str {
        match self {
            Self::Web => "web",
            Self::Ios => "ios",
            Self::Android => "android",
            Self::Other(s) => s,
        }
    }
}

/// Parsed `Baldosa-Client: <platform>/<major.minor.patch>[ (build <n>)]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientInfo {
    pub platform: Platform,
    pub version: AppVersion,
    pub build: Option<u64>,
}

impl ClientInfo {
    /// `true` when this client is older than `min` (rule 4 of §9: the API then answers every screen
    /// request with the `update_required` screen).
    pub fn is_below(&self, min: AppVersion) -> bool {
        self.version < min
    }
}

impl FromStr for ClientInfo {
    type Err = CapabilityError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let bad = || CapabilityError::Client(s.to_owned());
        let s = s.trim();
        let (head, build) = match s.split_once(' ') {
            Some((head, rest)) => {
                let n = rest
                    .trim()
                    .strip_prefix("(build ")
                    .and_then(|r| r.strip_suffix(')'))
                    .and_then(|n| n.parse::<u64>().ok().filter(|_| is_digits(n)))
                    .ok_or_else(bad)?;
                (head, Some(n))
            }
            None => (s, None),
        };
        let (platform, version) = head.split_once('/').ok_or_else(bad)?;
        if platform.is_empty() || !platform.bytes().all(|b| b.is_ascii_lowercase()) {
            return Err(bad());
        }
        let platform = match platform {
            "web" => Platform::Web,
            "ios" => Platform::Ios,
            "android" => Platform::Android,
            other => Platform::Other(other.to_owned()),
        };
        let version = version.parse().map_err(|_| bad())?;
        Ok(Self {
            platform,
            version,
            build,
        })
    }
}

/// What a client can render: the negotiated BUI version and the islands it implements.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Capabilities {
    /// The version documents are built for: `min(client, server)` within the server's major.
    pub version: BuiVersion,
    /// Islands the client declared that this server knows. Unknown names are ignored.
    pub islands: BTreeSet<IslandKind>,
    /// The client, when `Baldosa-Client` was sent.
    pub client: Option<ClientInfo>,
}

impl Capabilities {
    /// The capability set every client has: BUI core components only, no islands. Used for the
    /// pre-built public screens in the bucket (`tiles/docs/published-content.md` §4) and for requests
    /// without a `Baldosa-UI` header.
    pub fn baseline() -> Self {
        Self {
            version: BuiVersion::V1_0,
            islands: BTreeSet::new(),
            client: None,
        }
    }

    /// Everything this server can build (tests, the dev gallery, fixtures).
    pub fn full() -> Self {
        Self {
            version: BuiVersion::CURRENT,
            islands: IslandKind::ALL.into_iter().collect(),
            client: None,
        }
    }

    /// Parses the three request headers (each `None` when absent).
    ///
    /// - Missing `Baldosa-UI` → baseline 1.0. A version above the server's is capped to the server's
    ///   ([`BuiVersion::CURRENT`]); a version below 1.0 or malformed is an error (→ HTTP 400).
    /// - Missing `Baldosa-Islands` → no islands. Names are comma-separated, surrounding spaces are
    ///   ignored, and names this server does not know are skipped (newer clients may know more).
    /// - Missing `Baldosa-Client` → `client: None`; malformed → error.
    pub fn from_headers(
        ui: Option<&str>,
        islands: Option<&str>,
        client: Option<&str>,
    ) -> Result<Self, CapabilityError> {
        let version = match ui {
            None => BuiVersion::V1_0,
            Some(v) => {
                let v: BuiVersion = v.parse()?;
                if v < BuiVersion::V1_0 {
                    return Err(CapabilityError::Unsupported(v));
                }
                v.min(BuiVersion::CURRENT)
            }
        };
        let islands = islands
            .into_iter()
            .flat_map(|s| s.split(','))
            .filter_map(|name| name.trim().parse::<IslandKind>().ok())
            .collect();
        let client = client.map(str::parse).transpose()?;
        Ok(Self {
            version,
            islands,
            client,
        })
    }

    /// `true` when the client implements `island`.
    pub fn has_island(&self, island: IslandKind) -> bool {
        self.islands.contains(&island)
    }

    /// `true` when the client implements BUI `version` (same major, minor at least as high).
    pub fn supports(&self, version: BuiVersion) -> bool {
        self.version.major == version.major && self.version.minor >= version.minor
    }
}

/// Why a capability header was rejected.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum CapabilityError {
    #[error("Baldosa-UI must be `major.minor`, got {0:?}")]
    UiVersion(String),
    #[error("BUI {0} is not supported; the oldest supported version is 1.0")]
    Unsupported(BuiVersion),
    #[error("Baldosa-Client must be `platform/major.minor.patch[ (build N)]`, got {0:?}")]
    Client(String),
    #[error("app version must be `major.minor.patch`, got {0:?}")]
    AppVersion(String),
}

fn is_digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

fn parse_u16(s: &str) -> Option<u16> {
    is_digits(s).then(|| s.parse().ok()).flatten()
}

fn parse_u32(s: &str) -> Option<u32> {
    is_digits(s).then(|| s.parse().ok()).flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_headers_mean_the_baseline() {
        assert_eq!(
            Capabilities::from_headers(None, None, None).unwrap(),
            Capabilities::baseline()
        );
    }

    #[test]
    fn newer_clients_are_capped_to_the_server_version() {
        let caps = Capabilities::from_headers(Some("1.99"), None, None).unwrap();
        assert_eq!(caps.version, BuiVersion::CURRENT);
        let caps = Capabilities::from_headers(Some("2.0"), None, None).unwrap();
        assert_eq!(caps.version, BuiVersion::CURRENT);
    }

    #[test]
    fn old_or_malformed_versions_are_rejected() {
        for bad in ["", "1", "1.", ".1", "1.0.0", "v1.0", "-1.0", "1.+0", "a.b"] {
            assert!(
                matches!(
                    Capabilities::from_headers(Some(bad), None, None),
                    Err(CapabilityError::UiVersion(_))
                ),
                "{bad:?}"
            );
        }
        assert_eq!(
            Capabilities::from_headers(Some("0.9"), None, None),
            Err(CapabilityError::Unsupported(BuiVersion::new(0, 9)))
        );
    }

    #[test]
    fn islands_are_trimmed_and_unknown_names_skipped() {
        let caps = Capabilities::from_headers(
            Some("1.0"),
            Some(" image_upload, colour_picker,hologram,,tile_preview,sign_in "),
            None,
        )
        .unwrap();
        assert_eq!(
            caps.islands.into_iter().collect::<Vec<_>>(),
            vec![
                IslandKind::TilePreview,
                IslandKind::ImageUpload,
                IslandKind::ColourPicker,
                IslandKind::SignIn
            ]
        );
    }

    #[test]
    fn client_header_parses_platform_version_and_build() {
        let c: ClientInfo = "ios/1.4.0 (build 87)".parse().unwrap();
        assert_eq!(c.platform, Platform::Ios);
        assert_eq!(c.version, AppVersion::new(1, 4, 0));
        assert_eq!(c.build, Some(87));
        let c: ClientInfo = "web/0.1.2".parse().unwrap();
        assert_eq!(c.platform.as_str(), "web");
        assert_eq!(c.build, None);
        let c: ClientInfo = "tv/1.0.0".parse().unwrap();
        assert_eq!(c.platform, Platform::Other("tv".into()));
        for bad in [
            "ios",
            "ios/1.4",
            "ios/1.4.0.1",
            "iOS/1.4.0",
            "/1.0.0",
            "ios/1.4.0 build 87",
            "ios/1.4.0 (build -1)",
            "ios/1.4.0 (build +1)",
        ] {
            assert!(bad.parse::<ClientInfo>().is_err(), "{bad:?}");
        }
    }

    #[test]
    fn minimum_client_versions_compare_numerically() {
        let c: ClientInfo = "web/1.10.0".parse().unwrap();
        assert!(!c.is_below("1.9.9".parse().unwrap()));
        assert!(c.is_below("1.10.1".parse().unwrap()));
        assert!(!c.is_below(AppVersion::new(0, 0, 0)));
    }

    #[test]
    fn supports_compares_within_a_major() {
        let caps = Capabilities::baseline();
        assert!(caps.supports(BuiVersion::V1_0));
        assert!(!caps.supports(BuiVersion::new(1, 1)));
        assert!(!caps.supports(BuiVersion::new(2, 0)));
    }
}
