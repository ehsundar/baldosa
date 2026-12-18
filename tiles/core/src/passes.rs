//! Passes sold by the platform store (`tiles/docs/coins-and-rentals.md` §8, `store/docs/store.md` §14): what
//! the grant types `baldosa.tile_pass {days}` and `baldosa.renewal_pass {days}` mean, which grants
//! Baldosa accepts, how they read in the store, and what a revoke can take back.
//!
//! - A **tile pass** buys one free tile for exactly its `days`, without coins.
//! - A **renewal pass** extends one of the holder's tiles by exactly its `days`, without coins.
//!
//! Passes do not expire. Each grant is a lot of `quantity` passes of one kind and length; using a pass
//! takes one from the holder's oldest lot of that kind and length, and a revoke takes back what is
//! still unused in its lot.

use thiserror::Error;

/// The store's unit for a pass (`unit` in `GET /grant-types`).
pub const UNIT: &str = "pass";

/// The two kinds of pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum PassKind {
    /// Buy one free tile for the pass's days.
    Tile,
    /// Extend one of your tiles by the pass's days.
    Renewal,
}

impl PassKind {
    pub const ALL: [Self; 2] = [Self::Tile, Self::Renewal];

    /// The store's grant type.
    pub fn grant_type(self) -> &'static str {
        match self {
            Self::Tile => "baldosa.tile_pass",
            Self::Renewal => "baldosa.renewal_pass",
        }
    }

    /// The kind behind a grant type; `None` for anything else.
    pub fn from_grant_type(grant_type: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.grant_type() == grant_type)
    }

    /// The value stored in `pass_grants.kind`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Tile => "tile",
            Self::Renewal => "renewal",
        }
    }

    /// The kind behind a stored value (`None` is impossible under the `CHECK`).
    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.as_str() == s)
    }

    /// Display name of one pass ("Tile pass").
    pub fn name(self) -> &'static str {
        match self {
            Self::Tile => "Tile pass",
            Self::Renewal => "Renewal pass",
        }
    }

    /// "3 tile passes", "1 renewal pass".
    pub fn count(self, n: u32) -> String {
        let noun = match self {
            Self::Tile => "tile pass",
            Self::Renewal => "renewal pass",
        };
        if n == 1 {
            format!("1 {noun}")
        } else {
            format!("{n} {noun}es")
        }
    }

    /// What one pass of `days` does, in the words of the buy screens ("buy", "extend", never "rent").
    pub fn line(self, days: u32) -> String {
        match self {
            Self::Tile => format!("Buy any free tile for {} without coins", day_count(days)),
            Self::Renewal => format!(
                "Extend one of your tiles by {} without coins",
                day_count(days)
            ),
        }
    }

    /// The BUI icon name the store shows next to the grant.
    pub fn icon(self) -> &'static str {
        match self {
            Self::Tile => "grid",
            Self::Renewal => "refresh",
        }
    }
}

/// "1 day", "30 days".
pub fn day_count(days: u32) -> String {
    if days == 1 {
        "1 day".to_owned()
    } else {
        format!("{days} days")
    }
}

/// `[limits.store]` caps on grants.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PassCaps {
    /// Longest pass, in days (the grant types' `params_schema` maximum).
    pub days_max: u32,
    /// Most passes in one grant.
    pub quantity_max: u32,
}

/// Why Baldosa refuses a grant (permanently: the store marks the line `rejected`).
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum PassError {
    #[error("unknown grant type {0:?}")]
    UnknownType(String),
    #[error("days must be a whole number from 1 to {max}")]
    Days { max: u32 },
    #[error("quantity must be a whole number from 1 to {max}")]
    Quantity { max: u32 },
}

/// A grant Baldosa accepts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PassGrant {
    pub kind: PassKind,
    pub quantity: u32,
    pub days: u32,
}

/// Checks a grant's type, quantity and `days` against the caps.
pub fn check_grant(
    grant_type: &str,
    quantity: i64,
    days: i64,
    caps: &PassCaps,
) -> Result<PassGrant, PassError> {
    let kind = PassKind::from_grant_type(grant_type)
        .ok_or_else(|| PassError::UnknownType(grant_type.to_owned()))?;
    let quantity = u32::try_from(quantity)
        .ok()
        .filter(|q| (1..=caps.quantity_max).contains(q))
        .ok_or(PassError::Quantity {
            max: caps.quantity_max,
        })?;
    let days = u32::try_from(days)
        .ok()
        .filter(|d| (1..=caps.days_max).contains(d))
        .ok_or(PassError::Days { max: caps.days_max })?;
    Ok(PassGrant {
        kind,
        quantity,
        days,
    })
}

/// How a grant reads in the store (`POST /grants/describe`), stored with the product revision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Description {
    pub title: String,
    pub lines: Vec<String>,
    pub icon: &'static str,
}

pub fn describe(g: &PassGrant) -> Description {
    Description {
        title: g.kind.count(g.quantity),
        lines: vec![g.kind.line(g.days)],
        icon: g.kind.icon(),
    }
}

/// The summary of an applied grant ("3 tile passes added").
pub fn applied_summary(kind: PassKind, quantity: u32, days: u32) -> String {
    format!("{} of {} added", kind.count(quantity), day_count(days))
}

/// What a revoke does to a lot of `quantity` passes of which `used` were used and `revoked` already
/// taken back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Revoke {
    /// Passes taken back now (0 when a previous revoke already took everything unused).
    pub take_back: u32,
    /// Passes already used (the store records them on the refund).
    pub used: u32,
    /// Nothing was used: the revoke is complete (`revoked`); otherwise `not_revocable`.
    pub complete: bool,
}

/// Takes back every unused pass of the lot. Repeating it takes nothing more and answers the same.
pub fn revoke(quantity: u32, used: u32, revoked: u32) -> Revoke {
    let unused = quantity.saturating_sub(used).saturating_sub(revoked);
    Revoke {
        take_back: unused,
        used,
        complete: used == 0,
    }
}

/// The summary of a revoke of a lot of `quantity` passes.
pub fn revoke_summary(kind: PassKind, quantity: u32, r: &Revoke) -> String {
    if r.complete {
        format!("{} taken back", kind.count(quantity))
    } else {
        let back = quantity.saturating_sub(r.used);
        format!(
            "{} of {quantity} already used; {} taken back",
            r.used,
            kind.count(back)
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CAPS: PassCaps = PassCaps {
        days_max: 60,
        quantity_max: 1_000,
    };

    #[test]
    fn grant_types_round_trip() {
        for k in PassKind::ALL {
            assert_eq!(PassKind::from_grant_type(k.grant_type()), Some(k));
            assert_eq!(PassKind::parse(k.as_str()), Some(k));
            assert!(k.grant_type().starts_with("baldosa."));
        }
        assert_eq!(PassKind::from_grant_type("baldosa.coins"), None);
        assert_eq!(PassKind::from_grant_type("finexito.tile_pass"), None);
        assert_eq!(PassKind::parse("gold"), None);
    }

    #[test]
    fn grants_are_checked_against_the_caps() {
        assert_eq!(
            check_grant("baldosa.tile_pass", 3, 30, &CAPS),
            Ok(PassGrant {
                kind: PassKind::Tile,
                quantity: 3,
                days: 30
            })
        );
        assert!(check_grant("baldosa.renewal_pass", 1_000, 60, &CAPS).is_ok());
        assert!(check_grant("baldosa.renewal_pass", 1, 1, &CAPS).is_ok());
        for days in [0, -1, 61, i64::MAX] {
            assert_eq!(
                check_grant("baldosa.tile_pass", 1, days, &CAPS),
                Err(PassError::Days { max: 60 }),
                "{days}"
            );
        }
        for q in [0, -3, 1_001, i64::MIN] {
            assert_eq!(
                check_grant("baldosa.tile_pass", q, 30, &CAPS),
                Err(PassError::Quantity { max: 1_000 }),
                "{q}"
            );
        }
        assert_eq!(
            check_grant("baldosa.gold", 1, 30, &CAPS),
            Err(PassError::UnknownType("baldosa.gold".into()))
        );
    }

    #[test]
    fn descriptions_use_the_buy_screen_words() {
        let g = check_grant("baldosa.tile_pass", 3, 30, &CAPS).unwrap();
        assert_eq!(
            describe(&g),
            Description {
                title: "3 tile passes".into(),
                lines: vec!["Buy any free tile for 30 days without coins".into()],
                icon: "grid",
            }
        );
        let g = check_grant("baldosa.renewal_pass", 1, 1, &CAPS).unwrap();
        let d = describe(&g);
        assert_eq!(d.title, "1 renewal pass");
        assert_eq!(d.lines, ["Extend one of your tiles by 1 day without coins"]);
        assert_eq!(d.icon, "refresh");
        assert_eq!(
            applied_summary(PassKind::Tile, 3, 30),
            "3 tile passes of 30 days added"
        );
    }

    #[test]
    fn revoke_takes_back_what_is_unused_once() {
        let r = revoke(3, 0, 0);
        assert_eq!(
            r,
            Revoke {
                take_back: 3,
                used: 0,
                complete: true
            }
        );
        assert_eq!(
            revoke_summary(PassKind::Tile, 3, &r),
            "3 tile passes taken back"
        );
        // Repeated: nothing more to take, same answer.
        assert_eq!(revoke(3, 0, 3), Revoke { take_back: 0, ..r });

        let partly = revoke(3, 2, 0);
        assert_eq!(
            partly,
            Revoke {
                take_back: 1,
                used: 2,
                complete: false
            }
        );
        assert_eq!(
            revoke_summary(PassKind::Renewal, 3, &partly),
            "2 of 3 already used; 1 renewal pass taken back"
        );
        assert_eq!(revoke(3, 2, 1).take_back, 0);
        let all_used = revoke(2, 2, 0);
        assert_eq!((all_used.take_back, all_used.complete), (0, false));
        // Inconsistent input never underflows.
        assert_eq!(revoke(1, 2, 3).take_back, 0);
    }
}
