//! The ledger check (`store admin check-ledger`, the Wallet overview): the invariants the database keeps,
//! verified from the rows. A healthy ledger has no findings.

use std::fmt;

use sqlx::PgPool;
use uuid::Uuid;

/// What the check found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    /// Accounts whose balance is not the sum of their postings: `(account, balance, sum)`.
    pub drifted: Vec<(Uuid, i64, i64)>,
    /// Transfers with fewer than two postings or postings not summing to zero.
    pub unbalanced: Vec<Uuid>,
    /// Members below zero.
    pub negative: Vec<Uuid>,
    /// The sum of every balance (always 0 in double entry).
    pub total: i64,
    /// The `holds` account's balance and the sum of holds still held.
    pub holds_balance: i64,
    pub held: i64,
    pub accounts: i64,
    pub transfers: i64,
}

impl Report {
    pub fn ok(&self) -> bool {
        self.drifted.is_empty()
            && self.unbalanced.is_empty()
            && self.negative.is_empty()
            && self.total == 0
            && self.holds_balance == self.held
    }
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(
            f,
            "{} accounts, {} transfers; balances sum to {}; holds account {} for {} held",
            self.accounts, self.transfers, self.total, self.holds_balance, self.held
        )?;
        for (a, b, s) in &self.drifted {
            writeln!(f, "account {a}: balance {b}, postings sum {s}")?;
        }
        for t in &self.unbalanced {
            writeln!(f, "transfer {t} is unbalanced")?;
        }
        for a in &self.negative {
            writeln!(f, "member account {a} is negative")?;
        }
        write!(
            f,
            "{}",
            if self.ok() {
                "ledger ok"
            } else {
                "LEDGER PROBLEMS FOUND"
            }
        )
    }
}

pub async fn run(pool: &PgPool) -> Result<Report, sqlx::Error> {
    let drifted = sqlx::query!(
        r#"SELECT a.id, a.balance, coalesce(sum(p.amount), 0)::bigint AS "sum!"
             FROM wallet_accounts a LEFT JOIN wallet_postings p ON p.account_id = a.id
            GROUP BY a.id
           HAVING a.balance <> coalesce(sum(p.amount), 0)"#
    )
    .fetch_all(pool)
    .await?
    .into_iter()
    .map(|r| (r.id, r.balance, r.sum))
    .collect();
    let unbalanced = sqlx::query_scalar!(
        r#"SELECT t.id FROM wallet_transfers t LEFT JOIN wallet_postings p ON p.transfer_id = t.id
            GROUP BY t.id
           HAVING count(p.id) < 2 OR coalesce(sum(p.amount), 0) <> 0"#
    )
    .fetch_all(pool)
    .await?;
    let negative =
        sqlx::query_scalar!("SELECT id FROM wallet_accounts WHERE kind = 'member' AND balance < 0")
            .fetch_all(pool)
            .await?;
    let s = sqlx::query!(
        r#"SELECT
             (SELECT coalesce(sum(balance), 0) FROM wallet_accounts)::bigint AS "total!",
             (SELECT balance FROM wallet_accounts WHERE kind = 'holds') AS "holds_balance!",
             (SELECT coalesce(sum(amount), 0) FROM wallet_holds WHERE status = 'held')::bigint AS "held!",
             (SELECT count(*) FROM wallet_accounts) AS "accounts!",
             (SELECT count(*) FROM wallet_transfers) AS "transfers!""#
    )
    .fetch_one(pool)
    .await?;
    Ok(Report {
        drifted,
        unbalanced,
        negative,
        total: s.total,
        holds_balance: s.holds_balance,
        held: s.held,
        accounts: s.accounts,
        transfers: s.transfers,
    })
}
