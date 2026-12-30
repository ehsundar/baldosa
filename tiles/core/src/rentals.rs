//! Rental rules (`tiles/docs/coins-and-rentals.md` §5–6): the lengths on offer, caps, the renewal arithmetic,
//! the lifecycle phase of a rental and who may rent a tile.
//!
//! Times are Unix seconds passed in by the caller (no clock here). A rental pays for the period
//! `[start, end)`; after `end` it is in its **grace** window for `grace` seconds, during which the tile
//! stays reserved for the previous renter (who may renew), then it is **expired**. The database stores
//! the grace window as `blocking_period = [start, end + grace)` and refuses overlapping blocking periods
//! per tile.

use thiserror::Error;

use crate::pricing::{PricingError, rental_price};

/// Seconds in a rental day (rentals are counted in whole days of 24 hours, UTC).
pub const DAY_SECS: i64 = 86_400;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum RentalError {
    #[error("a rental lasts at least one day")]
    ZeroDays,
    #[error("a rental or renewal lasts at most {max} days")]
    TooLong { max: u32 },
    #[error("you can rent at most {max} tiles at a time")]
    TooManyActive { max: u32 },
    #[error("a tile can be paid for at most {max_days} days ahead")]
    PaidAheadTooFar { max_days: u32 },
    #[error("this rental has ended; rent the tile again")]
    NotRenewable,
    #[error(transparent)]
    Pricing(#[from] PricingError),
    #[error("the date is out of range")]
    Overflow,
}

/// The rental caps of `[limits.rentals]` (`tiles/docs/limits.md` §4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RentalCaps {
    pub active_per_user: u32,
    pub max_days: u32,
    pub max_paid_ahead_days: u32,
}

/// `[pricing]` (`tiles/docs/coins-and-rentals.md` §5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pricing {
    pub coins_per_day: i64,
    pub grace_days: u32,
}

impl Pricing {
    /// The grace window in seconds.
    pub fn grace_secs(&self) -> i64 {
        i64::from(self.grace_days) * DAY_SECS
    }

    /// Checks `days` against the single-rental cap and the paid-ahead cap (a period of `days` bought now
    /// ends `days` from now) and returns the price: any number of days from one (ADR-0065). Extensions are
    /// checked against the paid-ahead cap from their new end too ([`renew`]).
    pub fn quote(&self, days: u32, caps: &RentalCaps) -> Result<i64, RentalError> {
        check_days(days, caps)?;
        Ok(rental_price(days, self.coins_per_day)?)
    }
}

/// Checks the length of a rental, paid with coins or with a pass (`tiles/docs/coins-and-rentals.md` §5, §8):
/// any number of days within the single-rental and paid-ahead caps. Extensions are bounded by [`renew`] too.
pub fn check_days(days: u32, caps: &RentalCaps) -> Result<(), RentalError> {
    if days == 0 {
        return Err(RentalError::ZeroDays);
    }
    if days > caps.max_days {
        return Err(RentalError::TooLong { max: caps.max_days });
    }
    if days > caps.max_paid_ahead_days {
        return Err(RentalError::PaidAheadTooFar {
            max_days: caps.max_paid_ahead_days,
        });
    }
    Ok(())
}

/// `days` as seconds.
pub fn days_secs(days: u32) -> i64 {
    i64::from(days) * DAY_SECS
}

/// The paid period `[now, now + days)` of a new rental.
pub fn new_period(now: i64, days: u32) -> Result<(i64, i64), RentalError> {
    let end = now
        .checked_add(days_secs(days))
        .ok_or(RentalError::Overflow)?;
    Ok((now, end))
}

/// Checks the per-user cap before a new rental; `active` is how many live rentals the user has.
pub fn check_active_cap(active: u32, caps: &RentalCaps) -> Result<(), RentalError> {
    if active >= caps.active_per_user {
        return Err(RentalError::TooManyActive {
            max: caps.active_per_user,
        });
    }
    Ok(())
}

/// Where a rental is in its lifecycle at `now` (`tiles/docs/coins-and-rentals.md` §6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// Paid: the tile shows the listing.
    Active,
    /// Ended less than `grace` ago: off the wall, reserved for the renter, who may renew.
    Grace,
    /// Over: anyone may rent the tile.
    Expired,
}

/// The phase of a rental that ends at `end` with a `grace_secs` window.
pub fn phase(end: i64, grace_secs: i64, now: i64) -> Phase {
    if now < end {
        Phase::Active
    } else if now < end.saturating_add(grace_secs) {
        Phase::Grace
    } else {
        Phase::Expired
    }
}

/// The new end of a rental renewed at `now` for `days` days.
///
/// An active rental is extended from its end; one in its grace window from `now`, so the renter never
/// pays for the days the tile was off the wall. The result may lie at most `max_paid_ahead_days` after
/// `now`. Expired rentals cannot be renewed.
pub fn renew(
    end: i64,
    grace_secs: i64,
    now: i64,
    days: u32,
    caps: &RentalCaps,
) -> Result<i64, RentalError> {
    let base = match phase(end, grace_secs, now) {
        Phase::Active => end,
        Phase::Grace => now,
        Phase::Expired => return Err(RentalError::NotRenewable),
    };
    let new_end = base
        .checked_add(days_secs(days))
        .ok_or(RentalError::Overflow)?;
    let ahead = new_end.saturating_sub(now);
    if ahead > days_secs(caps.max_paid_ahead_days) {
        return Err(RentalError::PaidAheadTooFar {
            max_days: caps.max_paid_ahead_days,
        });
    }
    Ok(new_end)
}

/// The most days a renewal at `now` may still add: whole days up to the paid-ahead cap, and at most
/// `max_days`. 0 when none fits, or the rental is over.
pub fn room(end: i64, grace_secs: i64, now: i64, caps: &RentalCaps) -> u32 {
    let base = match phase(end, grace_secs, now) {
        Phase::Active => end,
        Phase::Grace => now,
        Phase::Expired => return 0,
    };
    let ahead = days_secs(caps.max_paid_ahead_days).saturating_sub(base.saturating_sub(now));
    u32::try_from(ahead / DAY_SECS)
        .unwrap_or(0)
        .min(caps.max_days)
}

/// The lengths to choose from when `most` days are possible: up to two of the usual `durations`, and as
/// many as possible. Less than the shortest usual one leaves one choice, all of them; none leaves nothing.
pub fn offers(durations: &[u32], most: u32) -> Vec<u32> {
    let mut days: Vec<u32> = durations
        .iter()
        .copied()
        .filter(|d| *d < most)
        .take(2)
        .collect();
    days.extend((most > 0).then_some(most));
    days
}

/// Days of light left at `now`: a day that has begun counts.
pub fn days_left(end: i64, now: i64) -> u32 {
    let secs = end.saturating_sub(now).max(0);
    u32::try_from(secs.div_euclid(DAY_SECS) + i64::from(secs % DAY_SECS != 0)).unwrap_or(u32::MAX)
}

/// The rental currently blocking a tile, as far as the rules care.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Blocking<U> {
    pub renter: U,
    /// End of the paid period.
    pub end: i64,
    /// End of the grace window (`end + grace`).
    pub blocked_until: i64,
}

/// What a viewer may do with a tile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Availability {
    /// Nobody holds it: anyone signed in may rent it.
    Free,
    /// The viewer holds it (paid or in grace): they may renew.
    Yours(Phase),
    /// Someone else's paid rental runs until `until`.
    Taken { until: i64 },
    /// Someone else's rental ended; only they may renew until `until`.
    Reserved { until: i64 },
}

/// Who may rent the tile at `now`, given its blocking rental (if any) and the viewer.
pub fn availability<U: PartialEq>(
    blocking: Option<&Blocking<U>>,
    viewer: Option<&U>,
    now: i64,
) -> Availability {
    let Some(b) = blocking.filter(|b| now < b.blocked_until) else {
        return Availability::Free;
    };
    let grace = b.blocked_until.saturating_sub(b.end);
    if viewer == Some(&b.renter) {
        return Availability::Yours(phase(b.end, grace, now));
    }
    match phase(b.end, grace, now) {
        Phase::Active => Availability::Taken { until: b.end },
        _ => Availability::Reserved {
            until: b.blocked_until,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CAPS: RentalCaps = RentalCaps {
        active_per_user: 50,
        max_days: 365,
        max_paid_ahead_days: 730,
    };
    const PRICING: Pricing = Pricing {
        coins_per_day: 10,
        grace_days: 3,
    };
    const NOW: i64 = 1_800_000_000;
    const GRACE: i64 = 3 * DAY_SECS;

    #[test]
    fn any_number_of_days_within_the_caps() {
        assert_eq!(check_days(14, &CAPS), Ok(()));
        assert_eq!(check_days(1, &CAPS), Ok(()));
        assert_eq!(check_days(0, &CAPS), Err(RentalError::ZeroDays));
        assert_eq!(
            check_days(366, &CAPS),
            Err(RentalError::TooLong { max: 365 })
        );
        let near = RentalCaps {
            max_paid_ahead_days: 60,
            ..CAPS
        };
        assert_eq!(check_days(60, &near), Ok(()));
        assert_eq!(
            check_days(61, &near),
            Err(RentalError::PaidAheadTooFar { max_days: 60 })
        );
    }

    #[test]
    fn quotes_any_number_of_days_within_the_caps() {
        assert_eq!(PRICING.quote(7, &CAPS), Ok(70));
        assert_eq!(PRICING.quote(90, &CAPS), Ok(900));
        assert_eq!(PRICING.quote(8, &CAPS), Ok(80));
        assert_eq!(PRICING.quote(1, &CAPS), Ok(10));
        assert_eq!(PRICING.quote(0, &CAPS), Err(RentalError::ZeroDays));
        let short = RentalCaps {
            max_days: 30,
            ..CAPS
        };
        assert_eq!(
            PRICING.quote(90, &short),
            Err(RentalError::TooLong { max: 30 })
        );
        // A purchase now ends `days` from now, so the paid-ahead cap bounds it too.
        let near = RentalCaps {
            max_paid_ahead_days: 60,
            ..CAPS
        };
        assert_eq!(PRICING.quote(30, &near), Ok(300));
        assert_eq!(
            PRICING.quote(90, &near),
            Err(RentalError::PaidAheadTooFar { max_days: 60 })
        );
        assert_eq!(PRICING.grace_secs(), GRACE);
    }

    #[test]
    fn new_periods_start_now() {
        assert_eq!(new_period(NOW, 7), Ok((NOW, NOW + 7 * DAY_SECS)));
        assert_eq!(new_period(i64::MAX, 7), Err(RentalError::Overflow));
    }

    #[test]
    fn the_active_cap_counts_live_rentals() {
        assert_eq!(check_active_cap(49, &CAPS), Ok(()));
        assert_eq!(
            check_active_cap(50, &CAPS),
            Err(RentalError::TooManyActive { max: 50 })
        );
    }

    #[test]
    fn phases_follow_the_lifecycle() {
        let end = NOW;
        assert_eq!(phase(end, GRACE, end - 1), Phase::Active);
        assert_eq!(phase(end, GRACE, end), Phase::Grace);
        assert_eq!(phase(end, GRACE, end + GRACE - 1), Phase::Grace);
        assert_eq!(phase(end, GRACE, end + GRACE), Phase::Expired);
        assert_eq!(phase(end, 0, end), Phase::Expired);
    }

    #[test]
    fn active_rentals_extend_from_their_end() {
        let end = NOW + 10 * DAY_SECS;
        assert_eq!(renew(end, GRACE, NOW, 30, &CAPS), Ok(end + 30 * DAY_SECS));
    }

    #[test]
    fn offers_two_usual_lengths_and_all_that_is_possible() {
        let usual = [7, 14, 30];
        assert_eq!(offers(&usual, 60), [7, 14, 60]);
        assert_eq!(offers(&usual, 30), [7, 14, 30]);
        assert_eq!(offers(&usual, 14), [7, 14]);
        assert_eq!(offers(&usual, 12), [7, 12]);
        assert_eq!(offers(&usual, 5), [5]);
        assert_eq!(offers(&usual, 0), [0; 0]);
    }

    #[test]
    fn a_day_that_has_begun_is_left() {
        assert_eq!(days_left(NOW + 14 * DAY_SECS, NOW), 14);
        assert_eq!(days_left(NOW + 13 * DAY_SECS + 1, NOW), 14);
        assert_eq!(days_left(NOW + 1, NOW), 1);
        assert_eq!(days_left(NOW, NOW), 0);
        assert_eq!(days_left(NOW - 5, NOW), 0);
    }

    #[test]
    fn rentals_in_grace_extend_from_now() {
        let end = NOW - DAY_SECS;
        assert_eq!(renew(end, GRACE, NOW, 7, &CAPS), Ok(NOW + 7 * DAY_SECS));
    }

    #[test]
    fn expired_rentals_cannot_be_renewed() {
        let end = NOW - GRACE;
        assert_eq!(
            renew(end, GRACE, NOW, 7, &CAPS),
            Err(RentalError::NotRenewable)
        );
    }

    #[test]
    fn renewals_stop_at_the_paid_ahead_cap() {
        // 700 days left: +30 reaches exactly 730 (allowed), +90 does not.
        let end = NOW + 700 * DAY_SECS;
        assert_eq!(renew(end, GRACE, NOW, 30, &CAPS), Ok(NOW + 730 * DAY_SECS));
        assert_eq!(
            renew(end, GRACE, NOW, 90, &CAPS),
            Err(RentalError::PaidAheadTooFar { max_days: 730 })
        );
        assert_eq!(room(end, GRACE, NOW, &CAPS), 30);
        assert_eq!(room(end + 1, GRACE, NOW, &CAPS), 29);
        let full = NOW + 730 * DAY_SECS;
        assert_eq!(room(full, GRACE, NOW, &CAPS), 0);
        assert_eq!(room(NOW - 1, GRACE, NOW, &CAPS), 365, "held: from now");
        assert_eq!(room(NOW - GRACE, GRACE, NOW, &CAPS), 0, "over");
        assert_eq!(
            renew(i64::MAX - 1, GRACE, NOW, 7, &CAPS),
            Err(RentalError::Overflow)
        );
    }

    #[test]
    fn availability_depends_on_viewer_and_phase() {
        let b = Blocking {
            renter: 1,
            end: NOW + DAY_SECS,
            blocked_until: NOW + DAY_SECS + GRACE,
        };
        assert_eq!(availability::<u8>(None, Some(&2), NOW), Availability::Free);
        assert_eq!(
            availability(Some(&b), Some(&1), NOW),
            Availability::Yours(Phase::Active)
        );
        assert_eq!(
            availability(Some(&b), Some(&2), NOW),
            Availability::Taken { until: b.end }
        );
        assert_eq!(
            availability(Some(&b), None, NOW),
            Availability::Taken { until: b.end }
        );
        let later = NOW + 2 * DAY_SECS;
        assert_eq!(
            availability(Some(&b), Some(&1), later),
            Availability::Yours(Phase::Grace)
        );
        assert_eq!(
            availability(Some(&b), Some(&2), later),
            Availability::Reserved {
                until: b.blocked_until
            }
        );
        // Past the grace window the tile is free, even for the old renter.
        let after = b.blocked_until;
        assert_eq!(availability(Some(&b), Some(&1), after), Availability::Free);
        assert_eq!(availability(Some(&b), Some(&2), after), Availability::Free);
    }
}
