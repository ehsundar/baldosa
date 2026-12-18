//! Rental pricing. Coins are integers; no floats anywhere near money.
//!
//! See `tiles/docs/coins-and-rentals.md`. The rate and the allowed durations come from config; this module
//! only does the arithmetic.

use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum PricingError {
    #[error("a rental must last at least one day")]
    ZeroDays,
    #[error("the daily rate must be positive")]
    NonPositiveRate,
    #[error("the price does not fit in a coin amount")]
    Overflow,
}

/// Price in coins of renting one tile for `days` days at `coins_per_day`.
pub fn rental_price(days: u32, coins_per_day: i64) -> Result<i64, PricingError> {
    if days == 0 {
        return Err(PricingError::ZeroDays);
    }
    if coins_per_day <= 0 {
        return Err(PricingError::NonPositiveRate);
    }
    coins_per_day
        .checked_mul(i64::from(days))
        .ok_or(PricingError::Overflow)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flat_rate_times_days() {
        assert_eq!(rental_price(7, 10), Ok(70));
        assert_eq!(rental_price(30, 10), Ok(300));
        assert_eq!(rental_price(90, 10), Ok(900));
    }

    #[test]
    fn rejects_zero_days() {
        assert_eq!(rental_price(0, 10), Err(PricingError::ZeroDays));
    }

    #[test]
    fn rejects_non_positive_rate() {
        assert_eq!(rental_price(7, 0), Err(PricingError::NonPositiveRate));
        assert_eq!(rental_price(7, -1), Err(PricingError::NonPositiveRate));
    }

    #[test]
    fn detects_overflow() {
        assert_eq!(
            rental_price(u32::MAX, i64::MAX),
            Err(PricingError::Overflow)
        );
    }
}
