//! Currencies (store/docs/store.md §3): the ISO 4217 exponent of every currency the store knows, amount
//! formatting, and coin prices derived from a money price ("coin": "auto:usd"). Amounts are always
//! integers in minor units; nothing here uses floating point.

/// The pseudo-currency of coin prices (exponent 0).
pub const COIN: &str = "coin";

/// ISO 4217 currencies (lower case, as Stripe writes them) and their exponents. Two decimals unless
/// listed in [`ZERO_DECIMAL`] or [`THREE_DECIMAL`].
const TWO_DECIMAL: &[&str] = &[
    "aed", "afn", "all", "amd", "ang", "aoa", "ars", "aud", "awg", "azn", "bam", "bbd", "bdt",
    "bgn", "bmd", "bnd", "bob", "brl", "bsd", "bwp", "byn", "bzd", "cad", "cdf", "chf", "cny",
    "cop", "crc", "cve", "czk", "dkk", "dop", "dzd", "egp", "etb", "eur", "fjd", "fkp", "gbp",
    "gel", "gip", "gmd", "gtq", "gyd", "hkd", "hnl", "htg", "huf", "idr", "ils", "inr", "isk",
    "jmd", "kes", "kgs", "khr", "kyd", "kzt", "lak", "lbp", "lkr", "lrd", "lsl", "mad", "mdl",
    "mkd", "mmk", "mnt", "mop", "mur", "mvr", "mwk", "mxn", "myr", "mzn", "nad", "ngn", "nio",
    "nok", "npr", "nzd", "pab", "pen", "pgk", "php", "pkr", "pln", "qar", "ron", "rsd", "sar",
    "sbd", "scr", "sek", "sgd", "shp", "sle", "sos", "srd", "szl", "thb", "tjs", "top", "try",
    "ttd", "twd", "tzs", "uah", "ugx", "usd", "uyu", "uzs", "wst", "xcd", "yer", "zar", "zmw",
];
const ZERO_DECIMAL: &[&str] = &[
    "bif", "clp", "djf", "gnf", "jpy", "kmf", "krw", "mga", "pyg", "rwf", "vnd", "vuv", "xaf",
    "xof", "xpf",
];
const THREE_DECIMAL: &[&str] = &["bhd", "jod", "kwd", "omr", "tnd"];

/// The number of minor-unit digits of `currency` (`usd` 2, `jpy` 0, `kwd` 3, `coin` 0); `None` for a
/// currency the store does not know (refused when a product is saved).
pub fn exponent(currency: &str) -> Option<u32> {
    if currency == COIN || ZERO_DECIMAL.contains(&currency) {
        Some(0)
    } else if TWO_DECIMAL.contains(&currency) {
        Some(2)
    } else if THREE_DECIMAL.contains(&currency) {
        Some(3)
    } else {
        None
    }
}

/// What a Stripe amount in `currency` must be a multiple of, in minor units, beyond its exponent (Stripe's
/// special cases: ISK and UGX are zero-decimal but sent as two-decimal amounts ending in 00; HUF and TWD
/// must be whole units for payouts; three-decimal currencies must end in 0). `1` for everything else.
pub fn stripe_step(currency: &str) -> i64 {
    match currency {
        "isk" | "ugx" | "huf" | "twd" => 100,
        c if THREE_DECIMAL.contains(&c) => 10,
        _ => 1,
    }
}

/// Whether `currency` is a money currency the store knows (not `coin`).
pub fn is_money(currency: &str) -> bool {
    currency != COIN && exponent(currency).is_some()
}

fn symbol(currency: &str) -> Option<&'static str> {
    Some(match currency {
        "usd" => "$",
        "eur" => "€",
        "gbp" => "£",
        "jpy" => "¥",
        _ => return None,
    })
}

/// Groups the digits of a non-negative integer with commas.
fn group(digits: &str) -> String {
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// `amount` minor units of `currency` for people: `$10.00`, `€9.50`, `¥1,500`, `12.345 KWD`,
/// `45 coins`. Unknown currencies show the raw amount and code.
pub fn format(currency: &str, amount: i64) -> String {
    if currency == COIN {
        return if amount == 1 {
            "1 coin".to_owned()
        } else {
            format!("{} coins", group(&amount.to_string()))
        };
    }
    let sign = if amount < 0 { "-" } else { "" };
    let abs = amount.unsigned_abs().to_string();
    let Some(exp) = exponent(currency) else {
        return format!("{amount} {}", currency.to_uppercase());
    };
    let exp = exp as usize;
    let number = if exp == 0 {
        group(&abs)
    } else {
        let padded = format!("{abs:0>width$}", width = exp + 1);
        let (major, minor) = padded.split_at(padded.len() - exp);
        format!("{}.{minor}", group(major))
    };
    match symbol(currency) {
        Some(s) => format!("{sign}{s}{number}"),
        None => format!("{sign}{number} {}", currency.to_uppercase()),
    }
}

/// A decimal amount people typed (`"4.50"`, `"4"`, `"1,500"`) in minor units of `currency`; `None` when it
/// has more decimals than the currency or is not a non-negative number.
pub fn parse(currency: &str, text: &str) -> Option<i64> {
    let exp = exponent(currency)? as usize;
    let t: String = text.trim().chars().filter(|c| *c != ',').collect();
    let (major, minor) = t.split_once('.').unwrap_or((t.as_str(), ""));
    if major.is_empty() && minor.is_empty()
        || !major.bytes().all(|b| b.is_ascii_digit())
        || !minor.bytes().all(|b| b.is_ascii_digit())
        || minor.len() > exp
    {
        return None;
    }
    let major: i64 = if major.is_empty() {
        0
    } else {
        major.parse().ok()?
    };
    let minor: i64 = if minor.is_empty() {
        0
    } else {
        format!("{minor:0<exp$}").parse().ok()?
    };
    major
        .checked_mul(10_i64.checked_pow(u32::try_from(exp).ok()?)?)?
        .checked_add(minor)
}

/// A positive decimal factor read from a string (`"5"`, `"5.5"`): `units / 10^scale`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Factor {
    pub units: u64,
    pub scale: u32,
}

/// Most decimals a factor may have.
const FACTOR_SCALE_MAX: u32 = 9;

impl Factor {
    /// Parses digits with at most one point; zero, signs, exponents and spaces are refused.
    pub fn parse(s: &str) -> Option<Self> {
        let (int, frac) = s.split_once('.').unwrap_or((s, ""));
        if int.is_empty()
            || !int.bytes().all(|b| b.is_ascii_digit())
            || !frac.bytes().all(|b| b.is_ascii_digit())
            || (s.contains('.') && frac.is_empty())
        {
            return None;
        }
        let scale = u32::try_from(frac.len()).ok()?;
        if scale > FACTOR_SCALE_MAX {
            return None;
        }
        let units: u64 = format!("{int}{frac}").parse().ok()?;
        (units > 0).then_some(Self { units, scale })
    }
}

/// Why a coin price could not be derived.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AutoPriceError {
    #[error("unknown currency {0}")]
    UnknownCurrency(String),
    #[error("there is no coin factor for {0} in [coins] per_major_unit")]
    NoFactor(String),
    #[error("the coin price does not fit")]
    Overflow,
}

/// The coin price of `amount` minor units of `currency` at `factor` coins per major unit:
/// `ceil(amount × factor / 10^exponent)`, at least one coin.
pub fn coins_for(currency: &str, amount: i64, factor: Factor) -> Result<i64, AutoPriceError> {
    let exp = exponent(currency)
        .filter(|_| currency != COIN)
        .ok_or_else(|| AutoPriceError::UnknownCurrency(currency.to_owned()))?;
    let num = i128::from(amount)
        .checked_mul(i128::from(factor.units))
        .ok_or(AutoPriceError::Overflow)?;
    let den = 10i128
        .checked_pow(exp + factor.scale)
        .ok_or(AutoPriceError::Overflow)?;
    // Ceiling division of non-negative numbers.
    let coins = (num + den - 1) / den;
    i64::try_from(coins.max(1)).map_err(|_| AutoPriceError::Overflow)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_amounts_parse_in_minor_units() {
        assert_eq!(parse("usd", "4.5"), Some(450));
        assert_eq!(parse("usd", " 10 "), Some(1000));
        assert_eq!(parse("usd", "0.05"), Some(5));
        assert_eq!(parse("jpy", "1,500"), Some(1500));
        assert_eq!(parse("jpy", "1.5"), None);
        assert_eq!(parse("usd", "4.505"), None);
        assert_eq!(parse("usd", "-1"), None);
        assert_eq!(parse("usd", ""), None);
        assert_eq!(parse("xxx", "1"), None);
    }

    #[test]
    fn exponents_follow_iso_4217() {
        assert_eq!(exponent("usd"), Some(2));
        assert_eq!(exponent("jpy"), Some(0));
        assert_eq!(exponent("kwd"), Some(3));
        assert_eq!(exponent("coin"), Some(0));
        assert_eq!(exponent("xyz"), None);
        assert_eq!(exponent("USD"), None, "codes are lower case");
        assert!(is_money("eur") && !is_money("coin"));
        // No currency is listed twice.
        let mut all: Vec<_> = TWO_DECIMAL
            .iter()
            .chain(ZERO_DECIMAL)
            .chain(THREE_DECIMAL)
            .collect();
        let n = all.len();
        all.sort();
        all.dedup();
        assert_eq!(all.len(), n);
    }

    #[test]
    fn formats_with_each_currencys_exponent() {
        assert_eq!(format("usd", 1000), "$10.00");
        assert_eq!(format("usd", 5), "$0.05");
        assert_eq!(format("eur", 950), "€9.50");
        assert_eq!(format("gbp", 123_456_789), "£1,234,567.89");
        assert_eq!(format("jpy", 1500), "¥1,500");
        assert_eq!(format("kwd", 12_345), "12.345 KWD");
        assert_eq!(format("chf", -250), "-2.50 CHF");
        assert_eq!(format("coin", 1), "1 coin");
        assert_eq!(format("coin", 1500), "1,500 coins");
    }

    #[test]
    fn factors_are_positive_decimal_strings() {
        assert_eq!(Factor::parse("5"), Some(Factor { units: 5, scale: 0 }));
        assert_eq!(
            Factor::parse("5.5"),
            Some(Factor {
                units: 55,
                scale: 1
            })
        );
        assert_eq!(
            Factor::parse("0.25"),
            Some(Factor {
                units: 25,
                scale: 2
            })
        );
        for bad in [
            "", "0", "0.0", "-1", "1e3", " 5", "5.", ".5", "1.2.3", "abc",
        ] {
            assert_eq!(Factor::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn auto_prices_round_up_without_floats() {
        let f = |s| Factor::parse(s).unwrap();
        // 10.00 USD × 5 = 50 coins.
        assert_eq!(coins_for("usd", 1000, f("5")), Ok(50));
        // 9.50 EUR × 5.5 = 52.25 → 53.
        assert_eq!(coins_for("eur", 950, f("5.5")), Ok(53));
        // 1 500 JPY × 0.04 = 60.
        assert_eq!(coins_for("jpy", 1500, f("0.04")), Ok(60));
        // 1.234 KWD × 15 = 18.51 → 19.
        assert_eq!(coins_for("kwd", 1234, f("15")), Ok(19));
        // Never zero.
        assert_eq!(coins_for("usd", 1, f("0.01")), Ok(1));
        assert_eq!(
            coins_for("xyz", 1, f("1")),
            Err(AutoPriceError::UnknownCurrency("xyz".into()))
        );
        assert_eq!(
            coins_for("usd", i64::MAX, f("999999999")),
            Err(AutoPriceError::Overflow)
        );
    }
}
