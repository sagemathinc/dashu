//! x86-64 word kernels written with inline assembly, selected at run time.
//!
//! Each kernel returns `None` when this CPU lacks the instructions it needs, and the
//! caller then runs its portable loop; the results are identical either way. The
//! portable path stays the reference and is exercised on its own by the `force_bits`
//! test builds (which select the generic architecture modules instead of this one).

use crate::arch::word::Word;
use core::arch::asm;

/// Whether this CPU has MULX (BMI2) and ADCX/ADOX (ADX).
///
/// With the `std` feature the answer comes from the standard library's feature
/// detection, which caches it; without `std` the kernels are used only when the
/// crate itself is compiled with both features enabled.
#[inline]
fn has_mulx_adx() -> bool {
    #[cfg(all(target_feature = "bmi2", target_feature = "adx"))]
    {
        true
    }
    #[cfg(all(
        not(all(target_feature = "bmi2", target_feature = "adx")),
        feature = "std"
    ))]
    {
        std::is_x86_feature_detected!("bmi2") && std::is_x86_feature_detected!("adx")
    }
    #[cfg(all(
        not(all(target_feature = "bmi2", target_feature = "adx")),
        not(feature = "std")
    ))]
    {
        false
    }
}

/// `words += mult * rhs` over equal lengths, returning the carry word, when this CPU
/// has MULX and ADX; `None` otherwise.
#[inline]
pub(crate) fn add_mul_word_same_len_in_place(
    words: &mut [Word],
    mult: Word,
    rhs: &[Word],
) -> Option<Word> {
    if !has_mulx_adx() {
        return None;
    }
    // SAFETY: the CPU has MULX and ADX (checked above); the lengths are equal.
    Some(unsafe { add_mul_word_same_len_in_place_mulx_adx(words, mult, rhs) })
}

/// `words += mult * rhs` over equal lengths: the leading `n mod 4` words one at a
/// time with double-word arithmetic, then four words per loop iteration with MULX
/// products and two independent carry chains (ADOX adds the previous product's high
/// word on the overflow flag, ADCX adds the destination word on the carry flag), so
/// the two additions of each word don't wait on each other. The loop counter runs
/// from `-m` up to zero with LEA and JRCXZ, which leave both flags alone.
///
/// # Safety
/// The CPU must have BMI2 and ADX, and `words.len() == rhs.len()`.
#[target_feature(enable = "bmi2,adx")]
unsafe fn add_mul_word_same_len_in_place_mulx_adx(
    words: &mut [Word],
    mult: Word,
    rhs: &[Word],
) -> Word {
    assert!(words.len() == rhs.len());
    let n = words.len();
    let r = n % 4;
    let mut carry: Word = 0;
    for (a, &b) in words[..r].iter_mut().zip(&rhs[..r]) {
        let t = (mult as u128) * (b as u128) + (*a as u128) + (carry as u128);
        *a = t as Word;
        carry = (t >> 64) as Word;
    }
    let m = n - r;
    if m == 0 {
        return carry;
    }
    let w_end = words.as_mut_ptr().add(n);
    let b_end = rhs.as_ptr().add(n);
    asm!(
        // (clears CF and OF; the carry so far rides in `hip`)
        "xor {lo:e}, {lo:e}",
        "2:",
        "mulx {hi}, {lo}, qword ptr [{b} + 8*rcx]",
        "adox {lo}, {hip}",
        "adcx {lo}, qword ptr [{w} + 8*rcx]",
        "mov qword ptr [{w} + 8*rcx], {lo}",
        "mulx {hip}, {lo}, qword ptr [{b} + 8*rcx + 8]",
        "adox {lo}, {hi}",
        "adcx {lo}, qword ptr [{w} + 8*rcx + 8]",
        "mov qword ptr [{w} + 8*rcx + 8], {lo}",
        "mulx {hi}, {lo}, qword ptr [{b} + 8*rcx + 16]",
        "adox {lo}, {hip}",
        "adcx {lo}, qword ptr [{w} + 8*rcx + 16]",
        "mov qword ptr [{w} + 8*rcx + 16], {lo}",
        "mulx {hip}, {lo}, qword ptr [{b} + 8*rcx + 24]",
        "adox {lo}, {hi}",
        "adcx {lo}, qword ptr [{w} + 8*rcx + 24]",
        "mov qword ptr [{w} + 8*rcx + 24], {lo}",
        "lea rcx, [rcx + 4]",
        "jrcxz 3f",
        "jmp 2b",
        "3:",
        // (both pending carries into the high word; the result fits in one word)
        "mov {lo:e}, 0",
        "adox {hip}, {lo}",
        "adcx {hip}, {lo}",
        inout("rcx") -(m as isize) => _,
        in("rdx") mult,
        b = in(reg) b_end,
        w = in(reg) w_end,
        hi = out(reg) _,
        lo = out(reg) _,
        hip = inout(reg) carry,
        options(nostack),
    );
    carry
}

static ZERO: Word = 0;

/// `words += rhs * (mult0 + mult1 * B) + carry_in` over equal lengths, returning the two carry
/// words (columns n and n + 1), when this CPU has MULX and ADX; `None` otherwise.
#[inline]
pub(crate) fn add_mul_dword_same_len_in_place(
    words: &mut [Word],
    rhs: &[Word],
    mult0: Word,
    mult1: Word,
    carry_in: Word,
) -> Option<(Word, Word)> {
    if !has_mulx_adx() {
        return None;
    }
    // SAFETY: the CPU has MULX and ADX (checked above); the lengths are equal.
    Some(unsafe { add_mul_dword_same_len_in_place_mulx_adx(words, rhs, mult0, mult1, carry_in) })
}

/// Two multiplier words per pass. Column c of the sum is
/// `w[c] + lo0[c] + hi0[c-1] + lo1[c-1] + hi1[c-2]` (low and high words of `rhs[k] * mult0`
/// and `rhs[k] * mult1`): four additions per column, with two carry flags. Each chain (ADOX
/// on the overflow flag, ADCX on the carry flag) makes two of them: after its first addition
/// the chain's carry is added into a high word of weight c + 1, which can take it without
/// overflow (a product's high word is at most B - 2), leaving the flag clear for the second
/// addition, whose carry goes on to column c + 1. The overflow chain parks in `hi0[c]`, the
/// carry chain in `hi1[c-1]`. Two columns per loop iteration, the registers renamed across
/// the pair; an odd first column is done before the loop. `carry_in` enters at column 0 as
/// the pending `hi1[-2]` term (the schoolbook product passes zero).
///
/// # Safety
/// The CPU must have BMI2 and ADX, and `words.len() == rhs.len()`.
#[target_feature(enable = "bmi2,adx")]
unsafe fn add_mul_dword_same_len_in_place_mulx_adx(
    words: &mut [Word],
    rhs: &[Word],
    mult0: Word,
    mult1: Word,
    carry_in: Word,
) -> (Word, Word) {
    assert!(words.len() == rhs.len());
    let n = words.len();
    // the pending words of the next column: hi0[c-1], lo1[c-1], hi1[c-1], hi1[c-2]
    let (mut h0p, mut l1p, mut h1p, mut h1pp): (Word, Word, Word, Word) = (0, 0, 0, carry_in);
    if n % 2 == 1 {
        let p0 = (rhs[0] as u128) * (mult0 as u128);
        let p1 = (rhs[0] as u128) * (mult1 as u128);
        let s = (words[0] as u128) + ((p0 as Word) as u128) + (carry_in as u128);
        words[0] = s as Word;
        h1pp = (s >> 64) as Word;
        h0p = (p0 >> 64) as Word;
        l1p = p1 as Word;
        h1p = (p1 >> 64) as Word;
    }
    let m = n - n % 2;
    let (of, cf): (Word, Word);
    if m > 0 {
        let mults = [mult0, mult1];
        let base = n - m;
        asm!(
            // (clears CF and OF)
            "xor edx, edx",
            "2:",
            "mov rdx, qword ptr [{y} + 8*rcx]",
            "mulx {r4}, {r5}, qword ptr [{mp}]",
            "mulx {r6}, {r7}, qword ptr [{mp} + 8]",
            "adox {r5}, qword ptr [{w} + 8*rcx]",
            "adox {r4}, qword ptr [rip + {zero}]",
            "adcx {r5}, {r3}",
            "adcx {r2}, qword ptr [rip + {zero}]",
            "adox {r5}, {r0}",
            "adcx {r5}, {r1}",
            "mov qword ptr [{w} + 8*rcx], {r5}",
            "mov rdx, qword ptr [{y} + 8*rcx + 8]",
            "mulx {r0}, {r1}, qword ptr [{mp}]",
            "mulx {r3}, {r5}, qword ptr [{mp} + 8]",
            "adox {r1}, qword ptr [{w} + 8*rcx + 8]",
            "adox {r0}, qword ptr [rip + {zero}]",
            "adcx {r1}, {r2}",
            "adcx {r6}, qword ptr [rip + {zero}]",
            "adox {r1}, {r4}",
            "adcx {r1}, {r7}",
            "mov qword ptr [{w} + 8*rcx + 8], {r1}",
            // (back to the starting names: r0 = hi0, r1 = lo1, r2 = hi1, r3 = hi1 of the column before)
            "mov {r1}, {r5}",
            "mov {r2}, {r3}",
            "mov {r3}, {r6}",
            "lea rcx, [rcx + 2]",
            "jrcxz 3f",
            "jmp 2b",
            "3:",
            "seto dl",
            "movzx {of}, dl",
            "setc dl",
            "movzx {cf}, dl",
            inout("rcx") -(m as isize) => _,
            out("rdx") _,
            mp = in(reg) mults.as_ptr(),
            y = in(reg) rhs.as_ptr().add(base + m),
            w = in(reg) words.as_mut_ptr().add(base + m),
            zero = sym ZERO,
            r0 = inout(reg) h0p,
            r1 = inout(reg) l1p,
            r2 = inout(reg) h1p,
            r3 = inout(reg) h1pp,
            r4 = out(reg) _,
            r5 = out(reg) _,
            r6 = out(reg) _,
            r7 = out(reg) _,
            of = lateout(reg) of,
            cf = lateout(reg) cf,
            options(nostack),
        );
    } else {
        (of, cf) = (0, 0);
    }
    // column n: the two flag carries, hi0[n-1], lo1[n-1], hi1[n-2]; column n + 1: hi1[n-1]
    let s = (of as u128) + (cf as u128) + (h0p as u128) + (l1p as u128) + (h1pp as u128);
    (s as Word, h1p.wrapping_add((s >> 64) as Word))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn portable(words: &mut [Word], mult: Word, rhs: &[Word]) -> Word {
        let mut carry: Word = 0;
        for (a, &b) in words.iter_mut().zip(rhs) {
            let t = (mult as u128) * (b as u128) + (*a as u128) + (carry as u128);
            *a = t as Word;
            carry = (t >> 64) as Word;
        }
        carry
    }

    fn same(w: &[Word], mult: Word, b: &[Word]) {
        let (mut want, mut got) = (w.to_vec(), w.to_vec());
        let c0 = portable(&mut want, mult, b);
        let c1 =
            add_mul_word_same_len_in_place(&mut got, mult, b).expect("the MULX/ADX kernel ran");
        assert!(c0 == c1 && want == got, "n = {}, mult = {:#x}", w.len(), mult);
    }

    fn portable_dword(w: &mut [Word], b: &[Word], m0: Word, m1: Word, cin: Word) -> (Word, Word) {
        let (mut lo, mut hi) = (cin, 0 as Word);
        for (x, &y) in w.iter_mut().zip(b) {
            let t = (y as u128) * (m0 as u128) + (*x as u128) + (lo as u128);
            *x = t as Word;
            let u = (y as u128) * (m1 as u128) + (t >> 64) + (hi as u128);
            lo = u as Word;
            hi = (u >> 64) as Word;
        }
        (lo, hi)
    }

    #[test]
    fn add_mul_dword_matches_the_portable_loop() {
        if !has_mulx_adx() {
            assert!(add_mul_dword_same_len_in_place(&mut [1], &[1], 1, 1, 0).is_none());
            return;
        }
        const EDGE: [Word; 4] = [0, 1, Word::MAX, 1 << 63];
        let check = |w: &[Word], b: &[Word], m0: Word, m1: Word, cin: Word| {
            let (mut want, mut got) = (w.to_vec(), w.to_vec());
            let c0 = portable_dword(&mut want, b, m0, m1, cin);
            let c1 = add_mul_dword_same_len_in_place(&mut got, b, m0, m1, cin).expect("ran");
            assert!(
                c0 == c1 && want == got,
                "n = {}, m0 = {:#x}, m1 = {:#x}, cin = {:#x}",
                w.len(),
                m0,
                m1,
                cin
            );
        };
        // both parities and several loop counts, edge words, every carry-in edge
        for n in 0..=11 {
            for &x in &EDGE {
                for &y in &EDGE {
                    for &m0 in &EDGE {
                        for &m1 in &EDGE {
                            for &cin in &EDGE {
                                check(&[x; 11][..n], &[y; 11][..n], m0, m1, cin);
                            }
                        }
                    }
                }
            }
            // a carry run from each position through an all-ones destination
            for p in 0..n {
                let mut single = [0; 11];
                single[p] = Word::MAX;
                check(&[Word::MAX; 11][..n], &single[..n], Word::MAX, Word::MAX, Word::MAX);
            }
        }
    }

    #[test]
    fn add_mul_word_matches_the_portable_loop() {
        if !has_mulx_adx() {
            assert!(add_mul_word_same_len_in_place(&mut [1], 1, &[1]).is_none());
            return;
        }
        // every remainder of n mod 4 and several loop counts, with edge words
        const EDGE: [Word; 4] = [0, 1, Word::MAX, 1 << 63];
        for n in 0..=13 {
            for &x in &EDGE {
                for &y in &EDGE {
                    for &m in &EDGE {
                        same(&[x; 13][..n], m, &[y; 13][..n]);
                    }
                }
            }
            // a carry run from each position through an all-ones destination
            for p in 0..n {
                let mut single = [0; 13];
                single[p] = Word::MAX;
                same(&[Word::MAX; 13][..n], Word::MAX, &single[..n]);
            }
        }
    }
}
