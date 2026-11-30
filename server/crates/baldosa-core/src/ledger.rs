//! Double-entry ledger rules.
//!
//! See `docs/05-coins-and-rentals.md`. A transfer is a set of signed postings that must sum to zero;
//! the database enforces the same invariant with a deferred constraint trigger.

use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum LedgerError {
    #[error("a transfer needs at least two postings")]
    TooFewPostings,
    #[error("a posting amount must not be zero")]
    ZeroPosting,
    #[error("postings sum to {0}, not zero")]
    Unbalanced(i128),
}

/// Checks that the signed posting amounts of one transfer form a valid, balanced transfer.
pub fn check_balanced(amounts: &[i64]) -> Result<(), LedgerError> {
    if amounts.len() < 2 {
        return Err(LedgerError::TooFewPostings);
    }
    if amounts.contains(&0) {
        return Err(LedgerError::ZeroPosting);
    }
    // i128 cannot overflow for any realistic number of i64 postings.
    let sum: i128 = amounts.iter().map(|&a| i128::from(a)).sum();
    if sum == 0 {
        Ok(())
    } else {
        Err(LedgerError::Unbalanced(sum))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn balanced_pair() {
        assert_eq!(check_balanced(&[-300, 300]), Ok(()));
    }

    #[test]
    fn balanced_split() {
        assert_eq!(check_balanced(&[-300, 200, 100]), Ok(()));
    }

    #[test]
    fn unbalanced() {
        assert_eq!(
            check_balanced(&[-300, 299]),
            Err(LedgerError::Unbalanced(-1))
        );
    }

    #[test]
    fn needs_two_postings() {
        assert_eq!(check_balanced(&[]), Err(LedgerError::TooFewPostings));
        assert_eq!(check_balanced(&[5]), Err(LedgerError::TooFewPostings));
    }

    #[test]
    fn rejects_zero_postings() {
        assert_eq!(check_balanced(&[0, 0]), Err(LedgerError::ZeroPosting));
    }

    #[test]
    fn extreme_amounts_do_not_overflow() {
        assert_eq!(check_balanced(&[i64::MIN + 1, i64::MAX]), Ok(()));
        assert_eq!(
            check_balanced(&[i64::MAX, i64::MAX]),
            Err(LedgerError::Unbalanced(2 * i128::from(i64::MAX)))
        );
    }
}
