//! The portable kernels as dashu-int has them (a double-word product per word).

/// `words += mult * rhs`, equal lengths; returns the carry word.
///
/// # Safety
/// Safe for any equal-length slices (`unsafe` only to share the variants' type).
pub unsafe fn add_mul_word_same_len_in_place(words: &mut [u64], mult: u64, rhs: &[u64]) -> u64 {
    assert_eq!(words.len(), rhs.len());
    let mut carry = 0u64;
    for (a, &b) in words.iter_mut().zip(rhs) {
        let t = (mult as u128) * (b as u128) + (*a as u128) + (carry as u128);
        *a = t as u64;
        carry = (t >> 64) as u64;
    }
    carry
}

/// `words += rhs * (mult0 + mult1 * B)` over equal lengths (two multiplier words
/// per sweep, as dashu-int's two-word kernel); returns the two carry words.
#[inline(always)]
fn add_mul_dword_body(words: &mut [u64], rhs: &[u64], mult0: u64, mult1: u64) -> (u64, u64) {
    assert_eq!(words.len(), rhs.len());
    let (mut lo, mut hi) = (0u64, 0u64);
    for (x, &y) in words.iter_mut().zip(rhs) {
        let t = (y as u128) * (mult0 as u128) + (*x as u128) + (lo as u128);
        *x = t as u64;
        let u = (y as u128) * (mult1 as u128) + (t >> 64) + (hi as u128);
        lo = u as u64;
        hi = (u >> 64) as u64;
    }
    (lo, hi)
}

/// The two-word kernel, portable build.
pub fn add_mul_dword_same_len_in_place(
    words: &mut [u64],
    rhs: &[u64],
    mult0: u64,
    mult1: u64,
) -> (u64, u64) {
    add_mul_dword_body(words, rhs, mult0, mult1)
}

/// The two-word kernel, BMI2 build (as dashu-int dispatches to at run time).
///
/// # Safety
/// The CPU must have BMI2.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "bmi2")]
pub unsafe fn add_mul_dword_same_len_in_place_bmi2(
    words: &mut [u64],
    rhs: &[u64],
    mult0: u64,
    mult1: u64,
) -> (u64, u64) {
    add_mul_dword_body(words, rhs, mult0, mult1)
}

/// `words += carry` from the lowest word; returns the carry out.
pub fn add_word_in_place(words: &mut [u64], mut carry: u64) -> u64 {
    for w in words {
        if carry == 0 {
            return 0;
        }
        let (s, o) = w.overflowing_add(carry);
        *w = s;
        carry = o as u64;
    }
    carry
}
