//! Double-entry ledger rules (`docs/05-coins-and-rentals.md`, ADR-0004).
//!
//! A transfer is a set of signed postings, at most one per account, that sum to zero. Coins enter
//! through the *mint* (welcome bonus, admin grants, vouchers) and leave a member's wallet only to
//! *revenue* (rentals); refunds go back. Member balances never go negative and stay under the
//! configured ceiling. The database enforces the same structural invariants (balanced transfers,
//! non-negative member balances, unique idempotency keys); this module is the arithmetic and the rules
//! callers check before writing.
//!
//! Amounts are `i64` coins; every sum is checked, nothing ever wraps.

use std::fmt::{self, Display};

use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum LedgerError {
    #[error("a transfer needs at least two postings")]
    TooFewPostings,
    #[error("a posting amount must not be zero")]
    ZeroPosting,
    #[error("an account appears twice in one transfer")]
    DuplicateAccount,
    #[error("postings sum to {0}, not zero")]
    Unbalanced(i128),
    #[error("the amount must be at least one coin")]
    NonPositiveAmount,
    #[error("the amount must be at most {max} coins")]
    AmountTooLarge { max: i64 },
    #[error("insufficient funds: the balance is {balance}, {needed} more needed")]
    InsufficientFunds { balance: i64, needed: i64 },
    #[error("a member balance may not exceed {max} coins")]
    BalanceCap { max: i64 },
    #[error("the balance does not fit in a coin amount")]
    Overflow,
    #[error("a {transfer} transfer cannot move coins from {from} to {to}")]
    WrongAccounts {
        transfer: TransferKind,
        from: AccountKind,
        to: AccountKind,
    },
}

/// `accounts.kind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum AccountKind {
    /// A member's wallet: never negative, at most the configured ceiling.
    Member,
    /// Source of every coin; its balance is minus the coins ever issued.
    Mint,
    /// Sink of coins spent on rentals.
    Revenue,
}

impl AccountKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Member => "member",
            Self::Mint => "mint",
            Self::Revenue => "revenue",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "member" => Some(Self::Member),
            "mint" => Some(Self::Mint),
            "revenue" => Some(Self::Revenue),
            _ => None,
        }
    }
}

impl Display for AccountKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// `transfers.kind` (`docs/05-coins-and-rentals.md` §3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum TransferKind {
    /// mint → member on first sign-in (`coins.welcome_bonus`, 0 = off).
    Welcome,
    /// mint → member by an admin, with a memo.
    Grant,
    /// mint → member when a voucher is redeemed.
    Voucher,
    /// member → revenue for a rental or renewal.
    Rent,
    /// revenue → member when an admin cancels a rental with refund.
    Refund,
}

impl TransferKind {
    pub const ALL: [Self; 5] = [
        Self::Welcome,
        Self::Grant,
        Self::Voucher,
        Self::Rent,
        Self::Refund,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Welcome => "welcome",
            Self::Grant => "grant",
            Self::Voucher => "voucher",
            Self::Rent => "rent",
            Self::Refund => "refund",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.as_str() == s)
    }

    /// The `(from, to)` account kinds of this transfer: `from` is debited, `to` credited.
    pub fn flow(self) -> (AccountKind, AccountKind) {
        match self {
            Self::Welcome | Self::Grant | Self::Voucher => (AccountKind::Mint, AccountKind::Member),
            Self::Rent => (AccountKind::Member, AccountKind::Revenue),
            Self::Refund => (AccountKind::Revenue, AccountKind::Member),
        }
    }

    /// Checks that moving coins from a `from` account to a `to` account is this kind's flow.
    pub fn check_flow(self, from: AccountKind, to: AccountKind) -> Result<(), LedgerError> {
        if self.flow() == (from, to) {
            Ok(())
        } else {
            Err(LedgerError::WrongAccounts {
                transfer: self,
                from,
                to,
            })
        }
    }
}

impl Display for TransferKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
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

/// Checks a requested amount (grant, voucher, price): `1..=max` coins.
pub fn check_amount(amount: i64, max: i64) -> Result<(), LedgerError> {
    if amount < 1 {
        Err(LedgerError::NonPositiveAmount)
    } else if amount > max {
        Err(LedgerError::AmountTooLarge { max })
    } else {
        Ok(())
    }
}

/// The balance of a `kind` account after adding `delta`. Member balances must stay in
/// `0..=member_max`; system accounts only need to stay representable.
pub fn apply(
    kind: AccountKind,
    balance: i64,
    delta: i64,
    member_max: i64,
) -> Result<i64, LedgerError> {
    let next = balance.checked_add(delta).ok_or(LedgerError::Overflow)?;
    if kind == AccountKind::Member {
        if next < 0 {
            return Err(LedgerError::InsufficientFunds {
                balance,
                needed: next.checked_neg().ok_or(LedgerError::Overflow)?,
            });
        }
        if next > member_max {
            return Err(LedgerError::BalanceCap { max: member_max });
        }
    }
    Ok(next)
}

/// One account taking part in a transfer: its kind, current balance and signed amount.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Leg<A> {
    pub account: A,
    pub kind: AccountKind,
    pub balance: i64,
    pub amount: i64,
}

/// Checks a whole transfer against the current balances and returns each account's new balance, in
/// the order of `legs`: balanced, at most one posting per account, and every balance within bounds.
pub fn plan<A: PartialEq + Copy>(
    legs: &[Leg<A>],
    member_max: i64,
) -> Result<Vec<(A, i64)>, LedgerError> {
    let amounts: Vec<i64> = legs.iter().map(|l| l.amount).collect();
    check_balanced(&amounts)?;
    for (i, l) in legs.iter().enumerate() {
        if legs[..i].iter().any(|o| o.account == l.account) {
            return Err(LedgerError::DuplicateAccount);
        }
    }
    legs.iter()
        .map(|l| Ok((l.account, apply(l.kind, l.balance, l.amount, member_max)?)))
        .collect()
}

/// The canonical text of a transfer request. Two requests under one idempotency key are "the same"
/// iff their fingerprints are equal; the database stores a hash of it.
pub fn fingerprint<A: Display>(
    kind: TransferKind,
    postings: &[(A, i64)],
    memo: Option<&str>,
) -> String {
    let mut parts: Vec<String> = postings.iter().map(|(a, n)| format!("{a}:{n}")).collect();
    parts.sort();
    let memo = memo.unwrap_or_default();
    // Length-prefix the memo so no memo can imitate the separator.
    format!("{kind}|{}|{}:{memo}", parts.join(","), memo.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAX: i64 = 10_000_000_000;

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
        assert_eq!(check_balanced(&[5, 0, -5]), Err(LedgerError::ZeroPosting));
    }

    #[test]
    fn extreme_amounts_do_not_overflow() {
        assert_eq!(check_balanced(&[i64::MIN + 1, i64::MAX]), Ok(()));
        assert_eq!(
            check_balanced(&[i64::MAX, i64::MAX]),
            Err(LedgerError::Unbalanced(2 * i128::from(i64::MAX)))
        );
        assert_eq!(
            check_balanced(&[i64::MIN, i64::MIN]),
            Err(LedgerError::Unbalanced(2 * i128::from(i64::MIN)))
        );
    }

    #[test]
    fn kinds_round_trip() {
        for k in TransferKind::ALL {
            assert_eq!(TransferKind::parse(k.as_str()), Some(k));
            assert_eq!(k.to_string(), k.as_str());
        }
        assert_eq!(TransferKind::parse("purchase"), None);
        for k in [AccountKind::Member, AccountKind::Mint, AccountKind::Revenue] {
            assert_eq!(AccountKind::parse(k.as_str()), Some(k));
        }
        assert_eq!(AccountKind::parse("bank"), None);
    }

    #[test]
    fn flows_follow_the_doc() {
        use AccountKind::*;
        assert_eq!(TransferKind::Welcome.flow(), (Mint, Member));
        assert_eq!(TransferKind::Grant.flow(), (Mint, Member));
        assert_eq!(TransferKind::Voucher.flow(), (Mint, Member));
        assert_eq!(TransferKind::Rent.flow(), (Member, Revenue));
        assert_eq!(TransferKind::Refund.flow(), (Revenue, Member));
        assert_eq!(TransferKind::Grant.check_flow(Mint, Member), Ok(()));
        // Members cannot pay each other (no transfers in v1), nor mint coins.
        for (from, to) in [
            (Member, Member),
            (Member, Mint),
            (Revenue, Member),
            (Mint, Revenue),
        ] {
            assert!(TransferKind::Grant.check_flow(from, to).is_err());
        }
        assert!(TransferKind::Rent.check_flow(Member, Member).is_err());
        assert!(TransferKind::Refund.check_flow(Mint, Member).is_err());
    }

    #[test]
    fn amounts_are_one_to_max() {
        assert_eq!(check_amount(1, 10), Ok(()));
        assert_eq!(check_amount(10, 10), Ok(()));
        assert_eq!(check_amount(0, 10), Err(LedgerError::NonPositiveAmount));
        assert_eq!(check_amount(-5, 10), Err(LedgerError::NonPositiveAmount));
        assert_eq!(
            check_amount(i64::MIN, 10),
            Err(LedgerError::NonPositiveAmount)
        );
        assert_eq!(
            check_amount(11, 10),
            Err(LedgerError::AmountTooLarge { max: 10 })
        );
    }

    #[test]
    fn member_balances_stay_in_bounds() {
        use AccountKind::*;
        assert_eq!(apply(Member, 100, -100, MAX), Ok(0));
        assert_eq!(apply(Member, 100, 50, MAX), Ok(150));
        assert_eq!(
            apply(Member, 100, -101, MAX),
            Err(LedgerError::InsufficientFunds {
                balance: 100,
                needed: 1
            })
        );
        assert_eq!(apply(Member, MAX - 1, 1, MAX), Ok(MAX));
        assert_eq!(
            apply(Member, MAX, 1, MAX),
            Err(LedgerError::BalanceCap { max: MAX })
        );
    }

    #[test]
    fn system_balances_may_go_negative_but_never_wrap() {
        use AccountKind::*;
        assert_eq!(apply(Mint, 0, -500, MAX), Ok(-500));
        assert_eq!(apply(Revenue, 0, -1, MAX), Ok(-1));
        assert_eq!(apply(Revenue, 0, MAX * 2, MAX), Ok(MAX * 2), "no ceiling");
        assert_eq!(apply(Mint, i64::MIN, -1, MAX), Err(LedgerError::Overflow));
        assert_eq!(apply(Revenue, i64::MAX, 1, MAX), Err(LedgerError::Overflow));
        assert_eq!(
            apply(Member, i64::MAX, 1, i64::MAX),
            Err(LedgerError::Overflow)
        );
    }

    fn leg(account: u8, kind: AccountKind, balance: i64, amount: i64) -> Leg<u8> {
        Leg {
            account,
            kind,
            balance,
            amount,
        }
    }

    #[test]
    fn plans_a_grant() {
        use AccountKind::*;
        let legs = [leg(1, Mint, -1_000, -300), leg(2, Member, 50, 300)];
        assert_eq!(plan(&legs, MAX), Ok(vec![(1, -1_300), (2, 350)]));
    }

    #[test]
    fn plans_a_rent_and_refuses_overdraft() {
        use AccountKind::*;
        let ok = [leg(2, Member, 300, -300), leg(3, Revenue, 0, 300)];
        assert_eq!(plan(&ok, MAX), Ok(vec![(2, 0), (3, 300)]));
        let short = [leg(2, Member, 299, -300), leg(3, Revenue, 0, 300)];
        assert_eq!(
            plan(&short, MAX),
            Err(LedgerError::InsufficientFunds {
                balance: 299,
                needed: 1
            })
        );
    }

    #[test]
    fn plan_refuses_malformed_transfers() {
        use AccountKind::*;
        assert_eq!(
            plan(&[leg(1, Mint, 0, -5), leg(2, Member, 0, 4)], MAX),
            Err(LedgerError::Unbalanced(-1))
        );
        assert_eq!(
            plan(&[leg(2, Member, 10, -5), leg(2, Member, 10, 5)], MAX),
            Err(LedgerError::DuplicateAccount)
        );
        assert_eq!(
            plan(&[leg(1, Mint, 0, -5)], MAX),
            Err(LedgerError::TooFewPostings)
        );
        assert_eq!(
            plan(&[leg(1, Mint, 0, -5), leg(2, Member, MAX, 5)], MAX),
            Err(LedgerError::BalanceCap { max: MAX })
        );
    }

    #[test]
    fn fingerprints_ignore_posting_order_but_not_content() {
        let a = fingerprint(TransferKind::Grant, &[("mint", -5), ("ana", 5)], Some("hi"));
        let b = fingerprint(TransferKind::Grant, &[("ana", 5), ("mint", -5)], Some("hi"));
        assert_eq!(a, b);
        assert_ne!(
            a,
            fingerprint(TransferKind::Grant, &[("mint", -6), ("ana", 6)], Some("hi"))
        );
        assert_ne!(
            a,
            fingerprint(
                TransferKind::Voucher,
                &[("mint", -5), ("ana", 5)],
                Some("hi")
            )
        );
        assert_ne!(
            a,
            fingerprint(
                TransferKind::Grant,
                &[("mint", -5), ("ana", 5)],
                Some("hi!")
            )
        );
        assert_ne!(
            fingerprint(TransferKind::Grant, &[("mint", -5), ("ana", 5)], None),
            fingerprint(TransferKind::Grant, &[("mint", -5), ("ana", 5)], Some("0:"))
        );
    }
}
