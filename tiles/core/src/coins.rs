//! Coin amounts Baldosa asks the platform wallet to move (`tiles/docs/coins-and-rentals.md`). The wallet
//! itself (ledger, balances, vouchers) lives next to the store (ADR-0026); Baldosa only checks what it
//! sends.

/// A refused amount.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum AmountError {
    #[error("the amount must be at least one coin")]
    NonPositive,
    #[error("the amount must be at most {max} coins")]
    TooLarge { max: i64 },
}

/// Checks a requested amount (an admin grant): `1..=max` coins.
pub fn check_amount(amount: i64, max: i64) -> Result<(), AmountError> {
    if amount < 1 {
        Err(AmountError::NonPositive)
    } else if amount > max {
        Err(AmountError::TooLarge { max })
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn amounts_are_one_to_max() {
        assert_eq!(check_amount(0, 10), Err(AmountError::NonPositive));
        assert_eq!(check_amount(-1, 10), Err(AmountError::NonPositive));
        assert_eq!(check_amount(1, 10), Ok(()));
        assert_eq!(check_amount(10, 10), Ok(()));
        assert_eq!(check_amount(11, 10), Err(AmountError::TooLarge { max: 10 }));
    }
}
