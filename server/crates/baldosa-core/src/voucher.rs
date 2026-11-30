//! Voucher rules (`docs/05-coins-and-rentals.md` §4): code normalisation and generation, creation
//! checks and redeemability. Times are Unix seconds, passed in by the caller.

use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum VoucherError {
    #[error("a code has {min} to {max} letters, digits and single hyphens")]
    BadCode { min: u32, max: u32 },
    #[error("the amount must be 1 to {max} coins")]
    BadAmount { max: i64 },
    #[error("the maximum number of redemptions must be 1 to {max}")]
    BadMaxRedemptions { max: i32 },
    #[error("the expiry must be in the future")]
    ExpiryInPast,
    #[error("this voucher has been disabled")]
    Disabled,
    #[error("this voucher has expired")]
    Expired,
    #[error("this voucher has been used up")]
    Exhausted,
}

/// Normalises a typed code: surrounding space dropped, upper case, runs of spaces, underscores and
/// hyphens become one hyphen (`" sol teja_4821 "` → `"SOL-TEJA-4821"`). Codes are compared after this.
pub fn normalise_code(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut pending_sep = false;
    for c in raw.trim().chars() {
        if c.is_whitespace() || c == '_' || c == '-' {
            pending_sep = true;
            continue;
        }
        if pending_sep && !out.is_empty() {
            out.push('-');
        }
        pending_sep = false;
        out.extend(c.to_uppercase());
    }
    out
}

/// Checks a normalised code: `A-Z`, `0-9` and single inner hyphens, `min..=max` characters.
pub fn check_code(code: &str, min: u32, max: u32) -> Result<(), VoucherError> {
    let len = code.chars().count();
    let ok = len >= min as usize
        && len <= max as usize
        && !code.starts_with('-')
        && !code.ends_with('-')
        && !code.contains("--")
        && code
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '-');
    if ok {
        Ok(())
    } else {
        Err(VoucherError::BadCode { min, max })
    }
}

/// Short, easy-to-read words for generated codes (no look-alikes, no offensive combinations).
const WORDS: [&str; 64] = [
    "SOL", "LUNA", "TEJA", "MAR", "RIO", "SAL", "PAN", "MIEL", "OLA", "NUBE", "ROCA", "FARO",
    "PINO", "ROSA", "LIMA", "COCO", "KIWI", "MANGO", "PERA", "UVA", "HIGO", "OLIVO", "TRIGO",
    "MAIZ", "CAFE", "TE", "AZUL", "ROJO", "VERDE", "ORO", "PLATA", "COBRE", "BRISA", "LLUVIA",
    "NIEVE", "ISLA", "PUERTO", "CAMPO", "MONTE", "VALLE", "LAGO", "PLAYA", "DUNA", "BOSQUE",
    "PALMA", "CEDRO", "ROBLE", "ARCO", "TORRE", "PATIO", "PLAZA", "CALLE", "PUENTE", "FUENTE",
    "JARDIN", "HUERTO", "CASA", "MESA", "SILLA", "LIBRO", "PAPEL", "LAPIZ", "TINTA", "VELA",
];

/// Digits at the end of a generated code.
const CODE_DIGITS: usize = 4;
/// Exclusive upper bound of the digits part (`10^CODE_DIGITS`).
const CODE_DIGITS_RANGE: u64 = 10_000;

/// Shortest (`false`) or longest (`true`) word in [`WORDS`].
const fn word_len(longest: bool) -> usize {
    let mut best = WORDS[0].len();
    let mut i = 1;
    while i < WORDS.len() {
        let l = WORDS[i].len();
        if (longest && l > best) || (!longest && l < best) {
            best = l;
        }
        i += 1;
    }
    best
}

/// Length of a generated code whose two words are `word` characters long each: two words, two
/// hyphens and the digits.
const fn generated_len(word: usize) -> u32 {
    (2 * word + 2 + CODE_DIGITS) as u32
}

/// The shortest code [`generate_code`] can produce. `limits.coins.voucher_code_min` must not exceed it.
pub const GENERATED_CODE_MIN_LEN: u32 = generated_len(word_len(false));
/// The longest code [`generate_code`] can produce. `limits.coins.voucher_code_max` must be at least it.
pub const GENERATED_CODE_MAX_LEN: u32 = generated_len(word_len(true));

/// A human-friendly code `WORD-WORD-NNNN` from 64 bits of entropy (the caller supplies randomness).
pub fn generate_code(entropy: u64) -> String {
    let words = WORDS.len() as u64;
    let first = WORDS[(entropy % words) as usize];
    let second = WORDS[((entropy / words) % words) as usize];
    let digits = (entropy / (words * words)) % CODE_DIGITS_RANGE;
    format!("{first}-{second}-{digits:0width$}", width = CODE_DIGITS)
}

/// Caps on new vouchers (`limits.coins`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VoucherCaps {
    pub amount_max: i64,
    pub max_redemptions_max: i32,
}

/// Checks the terms of a new voucher at `now`.
pub fn check_new(
    amount: i64,
    max_redemptions: i32,
    expires_at: Option<i64>,
    now: i64,
    caps: VoucherCaps,
) -> Result<(), VoucherError> {
    if amount < 1 || amount > caps.amount_max {
        return Err(VoucherError::BadAmount {
            max: caps.amount_max,
        });
    }
    if max_redemptions < 1 || max_redemptions > caps.max_redemptions_max {
        return Err(VoucherError::BadMaxRedemptions {
            max: caps.max_redemptions_max,
        });
    }
    if expires_at.is_some_and(|e| e <= now) {
        return Err(VoucherError::ExpiryInPast);
    }
    Ok(())
}

/// What decides whether a voucher can be redeemed now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VoucherState {
    pub max_redemptions: i32,
    pub redeemed_count: i32,
    pub expires_at: Option<i64>,
    pub disabled: bool,
}

/// Checks that one more member may redeem the voucher at `now` (the per-member rule is the caller's:
/// one redemption per member, enforced by the database's primary key).
pub fn check_redeemable(v: &VoucherState, now: i64) -> Result<(), VoucherError> {
    if v.disabled {
        Err(VoucherError::Disabled)
    } else if v.expires_at.is_some_and(|e| now >= e) {
        Err(VoucherError::Expired)
    } else if v.redeemed_count >= v.max_redemptions {
        Err(VoucherError::Exhausted)
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CAPS: VoucherCaps = VoucherCaps {
        amount_max: 1_000_000,
        max_redemptions_max: 10_000,
    };

    #[test]
    fn codes_are_normalised() {
        assert_eq!(normalise_code(" sol-teja-4821 "), "SOL-TEJA-4821");
        assert_eq!(normalise_code("sol teja 4821"), "SOL-TEJA-4821");
        assert_eq!(normalise_code("Sol__Teja--4821"), "SOL-TEJA-4821");
        assert_eq!(normalise_code("--sol-"), "SOL");
        assert_eq!(normalise_code(""), "");
        assert_eq!(normalise_code("   "), "");
        assert_eq!(
            normalise_code("año"),
            "AÑO",
            "non-ASCII is kept, then refused"
        );
    }

    #[test]
    fn codes_are_checked() {
        assert_eq!(check_code("SOL-TEJA-4821", 4, 32), Ok(()));
        assert_eq!(check_code("ABCD", 4, 32), Ok(()));
        let bad = VoucherError::BadCode { min: 4, max: 32 };
        for code in [
            "ABC",
            "",
            "-ABCD",
            "ABCD-",
            "AB--CD",
            "abcd",
            "AÑOS",
            "AB CD",
            &"A".repeat(33),
        ] {
            assert_eq!(check_code(code, 4, 32), Err(bad.clone()), "{code}");
        }
    }

    #[test]
    fn generated_codes_are_valid_and_varied() {
        let mut seen = std::collections::BTreeSet::new();
        for e in [0u64, 1, 63, 64, 4095, 4096, u64::MAX, 0x0123_4567_89ab_cdef] {
            let code = generate_code(e);
            assert_eq!(check_code(&code, 4, 32), Ok(()), "{code}");
            assert_eq!(normalise_code(&code), code);
            let parts: Vec<&str> = code.split('-').collect();
            assert_eq!(parts.len(), 3);
            assert_eq!(parts[2].len(), 4);
            seen.insert(code);
        }
        assert_eq!(seen.len(), 8);
        assert_eq!(generate_code(0), "SOL-SOL-0000");
        assert_eq!(generate_code(2), "TEJA-SOL-0000");
    }

    #[test]
    fn generated_code_lengths_are_bounded() {
        assert_eq!(GENERATED_CODE_MIN_LEN, 10, "TE-TE-NNNN");
        assert_eq!(GENERATED_CODE_MAX_LEN, 18, "LLUVIA-PUERTO-NNNN");
        assert_eq!(generate_code(25 * 65).len(), 10, "TE-TE-0000");
        let long = WORDS.iter().position(|w| w.len() == 6).unwrap() as u64;
        assert_eq!(generate_code(long * 65 + 9_999 * 64 * 64).len(), 18);
        for e in (0..200_000u64).map(|i| i.wrapping_mul(0x9E37_79B9_7F4A_7C15)) {
            let len = generate_code(e).len() as u32;
            assert!((GENERATED_CODE_MIN_LEN..=GENERATED_CODE_MAX_LEN).contains(&len));
        }
        assert_eq!(
            check_code(
                &generate_code(long * 65),
                GENERATED_CODE_MIN_LEN,
                GENERATED_CODE_MAX_LEN
            ),
            Ok(())
        );
    }

    #[test]
    fn word_list_is_well_formed() {
        for w in WORDS {
            assert!(w.chars().all(|c| c.is_ascii_uppercase()), "{w}");
        }
        let unique: std::collections::BTreeSet<_> = WORDS.iter().collect();
        assert_eq!(unique.len(), WORDS.len());
    }

    #[test]
    fn new_vouchers_are_checked() {
        assert_eq!(check_new(100, 20, None, 1_000, CAPS), Ok(()));
        assert_eq!(check_new(100, 20, Some(1_001), 1_000, CAPS), Ok(()));
        assert_eq!(check_new(1_000_000, 10_000, None, 0, CAPS), Ok(()));
        assert_eq!(
            check_new(0, 20, None, 0, CAPS),
            Err(VoucherError::BadAmount { max: 1_000_000 })
        );
        assert_eq!(
            check_new(1_000_001, 20, None, 0, CAPS),
            Err(VoucherError::BadAmount { max: 1_000_000 })
        );
        assert_eq!(
            check_new(1, 0, None, 0, CAPS),
            Err(VoucherError::BadMaxRedemptions { max: 10_000 })
        );
        assert_eq!(
            check_new(1, 10_001, None, 0, CAPS),
            Err(VoucherError::BadMaxRedemptions { max: 10_000 })
        );
        assert_eq!(
            check_new(1, 1, Some(1_000), 1_000, CAPS),
            Err(VoucherError::ExpiryInPast)
        );
    }

    fn state() -> VoucherState {
        VoucherState {
            max_redemptions: 2,
            redeemed_count: 1,
            expires_at: Some(2_000),
            disabled: false,
        }
    }

    #[test]
    fn redeemability() {
        assert_eq!(check_redeemable(&state(), 1_999), Ok(()));
        assert_eq!(
            check_redeemable(&state(), 2_000),
            Err(VoucherError::Expired),
            "expiry is exclusive"
        );
        let used = VoucherState {
            redeemed_count: 2,
            ..state()
        };
        assert_eq!(check_redeemable(&used, 0), Err(VoucherError::Exhausted));
        let off = VoucherState {
            disabled: true,
            ..used
        };
        assert_eq!(
            check_redeemable(&off, 9_999),
            Err(VoucherError::Disabled),
            "disabled wins"
        );
        let forever = VoucherState {
            expires_at: None,
            ..state()
        };
        assert_eq!(check_redeemable(&forever, i64::MAX), Ok(()));
    }
}
