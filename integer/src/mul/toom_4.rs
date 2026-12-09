//! Toom-Cook-4 multiplication.
//!
//! Each factor is split into four parts, A(x) = a0 + a1 x + a2 x^2 + a3 x^3
//! (x = 2^(WORD_BITS n4)), and the product C(x) = c0 + ... + c6 x^6 is
//! recovered from its values at the seven points 0, 1, -1, 2, -2, 1/2 and
//! infinity (seven recursive products of about n/4 words, against Toom-3's
//! five of n/3: O(n^1.404) against O(n^1.465)).  The point 1/2 enters as
//! 64 C(1/2) = (8 a0 + 4 a1 + 2 a2 + a3)(8 b0 + 4 b1 + 2 b2 + b3), so every
//! evaluation is an integer.  References: Bodrato and Zanoni, "Integer and
//! polynomial multiplication: towards optimal Toom-Cook matrices" (ISSAC
//! 2007), for the choice of points; Brent and Zimmermann, "Modern Computer
//! Arithmetic", section 1.3.3, for Toom-Cook in general.  The interpolation
//! below is derived here from those points.
//!
//! The interpolation works on fixed-length two's complement values of
//! `2 n4 + 3` words: every intermediate value fits with room to spare, the
//! exact divisions by 2 and 4 are arithmetic shifts, and the exact divisions
//! by 3 and 45 are Hensel (low-to-high) divisions, exact in two's complement
//! because the true quotient is an integer.  Each coefficient c_i is a sum of
//! products of nonnegative parts, so it ends nonnegative, and is added into
//! the result at x^i.

use crate::{
    add,
    arch::word::{SignedWord, Word},
    memory::{self, Memory},
    mul::{self, helpers},
    primitive::{extend_word, split_dword, WORD_BITS},
    Sign::{self, *},
};
use alloc::alloc::Layout;

/// Minimum supported length of the factors (the top part is then nonempty
/// and every part has at least 8 words).
pub const MIN_LEN: usize = 32;

/// The length of the interpolation values for parts of n4 words.
#[inline]
fn value_len(n4: usize) -> usize {
    2 * n4 + 3
}

/// Temporary memory required for multiplication, `n` bounding the length of
/// the smaller factor in words.
pub fn memory_requirement_up_to(n: usize) -> Layout {
    // This level: the seven values of value_len(n4) words, live throughout;
    // inside the evaluation block, four evaluation buffers and two copies of
    // n4 + 1 words, with the recursive products below them; after the block,
    // the scratch value t (value_len(n4) < 6 (n4 + 1) words) in the block's
    // released space.
    let n4 = (n + 3) / 4;
    let here = 7 * value_len(n4) + 6 * (n4 + 1);
    memory::add_layout(
        memory::array_layout::<Word>(here),
        mul::memory_requirement_up_to(2 * (n4 + 1), n4 + 1),
    )
}

/// c += sign * a * b
/// Toom-Cook-4 on chunks of the smaller factor's length.
///
/// Returns carry.
#[must_use]
pub fn add_signed_mul(
    c: &mut [Word],
    sign: Sign,
    a: &[Word],
    b: &[Word],
    memory: &mut Memory,
) -> SignedWord {
    assert!(a.len() >= b.len() && b.len() >= MIN_LEN && c.len() == a.len() + b.len());
    helpers::add_signed_mul_split_into_chunks(
        c,
        sign,
        a,
        b,
        b.len(),
        memory,
        add_signed_mul_same_len,
    )
}

// ---- two's complement helpers on fixed-length values

/// x = -x (two's complement).
fn negate(x: &mut [Word]) {
    let mut carry = true;
    for w in x.iter_mut() {
        let (v, c) = (!*w).overflowing_add(Word::from(carry));
        *w = v;
        carry = c;
    }
}

/// x += y (wrapping), both of the same length.
fn add_to(x: &mut [Word], y: &[Word]) {
    debug_assert_eq!(x.len(), y.len());
    let _carry = add::add_same_len_in_place(x, y);
}

/// x -= y (wrapping), both of the same length.
fn sub_from(x: &mut [Word], y: &[Word]) {
    debug_assert_eq!(x.len(), y.len());
    let _carry = add::sub_same_len_in_place(x, y);
}

/// x -= k y (wrapping), both of the same length.
fn sub_mul_word(x: &mut [Word], k: Word, y: &[Word]) {
    debug_assert_eq!(x.len(), y.len());
    let _carry = mul::sub_mul_word_same_len_in_place(x, k, y);
}

/// x *= k (wrapping).
fn mul_word(x: &mut [Word], k: Word) {
    let _carry = mul::mul_word_in_place(x, k);
}

/// x >>= s, arithmetic (0 < s < WORD_BITS): an exact division by 2^s.
fn sar(x: &mut [Word], s: u32) {
    debug_assert!(s > 0 && s < WORD_BITS);
    let neg = x[x.len() - 1] >> (WORD_BITS - 1) != 0;
    let mut carry: Word = if neg { Word::MAX << (WORD_BITS - s) } else { 0 };
    for w in x.iter_mut().rev() {
        let v = *w;
        *w = (v >> s) | carry;
        carry = v << (WORD_BITS - s);
    }
}

/// The inverse of an odd word modulo 2^WORD_BITS (Newton's iteration: each
/// step doubles the number of correct low bits, from 3).
const fn inverse_odd(d: Word) -> Word {
    let mut inv = d; // correct to 3 bits: d * d = 1 mod 8 for odd d
    let mut bits = 3;
    while bits < WORD_BITS {
        inv = inv.wrapping_mul((2 as Word).wrapping_sub(d.wrapping_mul(inv)));
        bits *= 2;
    }
    inv
}

/// x /= d for an odd word d that divides x exactly (two's complement):
/// Hensel division, low word to high, computing x d^-1 mod 2^(WORD_BITS len),
/// which is the quotient because it is an integer that fits.
fn div_exact_odd(x: &mut [Word], d: Word, inv: Word) {
    debug_assert!(d & 1 == 1 && d.wrapping_mul(inv) == 1);
    let mut borrow: Word = 0;
    for w in x.iter_mut() {
        let (s, b1) = w.overflowing_sub(borrow);
        let q = s.wrapping_mul(inv);
        *w = q;
        // q d = s + hi 2^WORD_BITS: the next word owes hi, plus the borrow
        let (_, hi) = split_dword(extend_word(q) * extend_word(d));
        borrow = hi + Word::from(b1);
    }
}

const INV_3: Word = inverse_odd(3);
const INV_45: Word = inverse_odd(45);

/// x split into four parts, the first three of n4 words.
fn parts(x: &[Word], n4: usize) -> [&[Word]; 4] {
    let (x0, r) = x.split_at(n4);
    let (x1, r) = r.split_at(n4);
    let (x2, x3) = r.split_at(n4);
    [x0, x1, x2, x3]
}

/// dst = the nonnegative value v (shorter than dst), zero-extended.
fn load(dst: &mut [Word], v: &[Word]) {
    dst[..v.len()].copy_from_slice(v);
    dst[v.len()..].fill(0);
}

/// w = x y into the zero-filled `w` (2 x.len() words), or x^2 when `square`
/// (then y is x).
fn product(w: &mut [Word], x: &[Word], y: &[Word], square: bool, memory: &mut Memory) {
    if square {
        crate::sqr::sqr(w, x, memory);
    } else {
        let carry = mul::add_signed_mul_same_len(w, Positive, x, y, memory);
        debug_assert!(carry == 0);
    }
}

/// Temporary memory required for a Toom-4 square of `n` words.
pub fn sqr_memory_requirement_up_to(n: usize) -> Layout {
    let n4 = (n + 3) / 4;
    let here = 7 * value_len(n4) + 6 * (n4 + 1); // (as memory_requirement_up_to's)
    memory::add_layout(
        memory::array_layout::<Word>(here),
        crate::sqr::memory_requirement_exact(n4 + 1),
    )
}

/// b = a^2 (b zero-filled, 2 a.len() words): Toom-Cook-4 with the seven products
/// squares (the evaluations of a once).
pub fn square(b: &mut [Word], a: &[Word], memory: &mut Memory) {
    let carry = toom_4(b, Positive, a, a, true, memory);
    debug_assert!(carry == 0);
}

/// c += sign * a * b with len(a) == len(b): Toom-Cook-4.
///
/// Returns carry.
#[must_use]
pub fn add_signed_mul_same_len(
    c: &mut [Word],
    sign: Sign,
    a: &[Word],
    b: &[Word],
    memory: &mut Memory,
) -> SignedWord {
    toom_4(c, sign, a, b, false, memory)
}

/// Tests: how many times the Toom-4 body ran on this thread (products and
/// squares), so a test can check the dispatch's thresholds take it.
#[cfg(all(test, feature = "std"))]
pub(crate) mod calls {
    std::thread_local! {
        pub(crate) static TOOM_4: core::cell::Cell<u64> = const { core::cell::Cell::new(0) };
    }
}

fn toom_4(
    c: &mut [Word],
    sign: Sign,
    a: &[Word],
    b: &[Word],
    square: bool,
    memory: &mut Memory,
) -> SignedWord {
    #[cfg(all(test, feature = "std"))]
    calls::TOOM_4.with(|x| x.set(x.get() + 1));
    let n = a.len();
    debug_assert!(b.len() == n && c.len() == 2 * n);
    debug_assert!(n >= MIN_LEN);

    let n4 = (n + 3) / 4;
    debug_assert!(3 * n4 < n);
    let len = value_len(n4);
    let ap = parts(a, n4);
    let bp = parts(b, n4);

    // The seven values, each `len` words, two's complement:
    // w0 = C(0), w1 = C(1), w2 = C(-1), w3 = C(2), w4 = C(-2),
    // w5 = 64 C(1/2), w6 = C(inf); t is scratch.
    let (w0, mut memory) = memory.allocate_slice_fill::<Word>(len, 0);
    let (w1, mut memory) = memory.allocate_slice_fill::<Word>(len, 0);
    let (w2, mut memory) = memory.allocate_slice_fill::<Word>(len, 0);
    let (w3, mut memory) = memory.allocate_slice_fill::<Word>(len, 0);
    let (w4, mut memory) = memory.allocate_slice_fill::<Word>(len, 0);
    let (w5, mut memory) = memory.allocate_slice_fill::<Word>(len, 0);
    let (w6, mut memory) = memory.allocate_slice_fill::<Word>(len, 0);
    {
        let (ea, mut memory) = memory.allocate_slice_fill::<Word>(n4 + 1, 0);
        let (eb, mut memory) = memory.allocate_slice_fill::<Word>(n4 + 1, 0);
        let (fa, mut memory) = memory.allocate_slice_fill::<Word>(n4 + 1, 0);
        let (fb, mut memory) = memory.allocate_slice_fill::<Word>(n4 + 1, 0);

        // 0 and infinity
        {
            product(&mut w0[..2 * n4], ap[0], bp[0], square, &mut memory);
            let m = ap[3].len();
            product(&mut w6[..2 * m], ap[3], bp[3], square, &mut memory);
        }

        // +-k for k = 1, 2: e = x0 + k^2 x2, f = k x1 + k^3 x3;
        // x(k) = e + f, x(-k) = e - f
        for k in [1 as Word, 2] {
            for (p, e, f) in [(&ap, &mut *ea, &mut *fa), (&bp, &mut *eb, &mut *fb)] {
                load(e, p[0]);
                let o1 = mul::add_mul_word_in_place(e, k * k, p[2]);
                f.fill(0);
                let o2 = mul::add_mul_word_in_place(f, k, p[1]);
                let o3 = mul::add_mul_word_in_place(f, k * k * k, p[3]);
                debug_assert!(o1 == 0 && o2 == 0 && o3 == 0);
            }
            let (wp, wm) = if k == 1 {
                (&mut *w1, &mut *w2)
            } else {
                (&mut *w3, &mut *w4)
            };
            // x(k) into fresh buffers (e + f fits in n4 + 1 words)
            let (pa, mut memory) = memory.allocate_slice_copy::<Word>(ea);
            let (pb, mut memory) = memory.allocate_slice_copy::<Word>(eb);
            let oa = add::add_same_len_in_place(pa, fa);
            let ob = add::add_same_len_in_place(pb, fb);
            debug_assert!(!oa && !ob);
            product(&mut wp[..2 * (n4 + 1)], pa, pb, square, &mut memory);
            // x(-k) = e - f, signed, in place
            let sign_a = add::sub_in_place_with_sign(ea, fa);
            let sign_b = add::sub_in_place_with_sign(eb, fb);
            product(&mut wm[..2 * (n4 + 1)], ea, eb, square, &mut memory);
            if sign_a != sign_b {
                negate(wm);
            }
        }

        // 1/2, scaled: 8 x0 + 4 x1 + 2 x2 + x3
        for (p, e) in [(&ap, &mut *ea), (&bp, &mut *eb)] {
            load(e, p[3]);
            let o1 = mul::add_mul_word_in_place(e, 2, p[2]);
            let o2 = mul::add_mul_word_in_place(e, 4, p[1]);
            let o3 = mul::add_mul_word_in_place(e, 8, p[0]);
            debug_assert!(o1 == 0 && o2 == 0 && o3 == 0);
        }
        product(&mut w5[..2 * (n4 + 1)], ea, eb, square, &mut memory);
    }

    // ---- interpolation, in place (each step's value named after it)
    let (t, _memory) = memory.allocate_slice_fill::<Word>(len, 0);
    // w1 = O1 = (w1 - w2)/2 = c1 + c3 + c5; w2 = E1 = (w1 + w2)/2 = c0 + c2 + c4 + c6
    t.copy_from_slice(w1);
    sub_from(w1, w2);
    add_to(w2, t);
    sar(w1, 1);
    sar(w2, 1);
    // w3 = O2 = (w3 - w4)/4 = c1 + 4 c3 + 16 c5; w4 = E2 = (w3 + w4)/2 = c0 + 4 c2 + 16 c4 + 64 c6
    t.copy_from_slice(w3);
    sub_from(w3, w4);
    add_to(w4, t);
    sar(w3, 2);
    sar(w4, 1);
    // even: w2 = c2 + c4; w4 = (E2 - c0 - 64 c6)/4 = c2 + 4 c4; then c4 = (w4 - w2)/3, c2 = w2 - c4
    sub_from(w2, w0);
    sub_from(w2, w6);
    sub_from(w4, w0);
    sub_mul_word(w4, 64, w6);
    sar(w4, 2);
    sub_from(w4, w2);
    div_exact_odd(w4, 3, INV_3);
    sub_from(w2, w4);
    // odd: w3 = S = (O2 - O1)/3 = c3 + 5 c5;
    // w5 = R = (64 C(1/2) - 64 c0 - 16 c2 - 4 c4 - c6)/2 = 16 c1 + 4 c3 + c5;
    // t = 16 O1 - R = 12 c3 + 15 c5; c5 = (12 S - t)/45; c3 = S - 5 c5; c1 = O1 - c3 - c5
    sub_from(w3, w1);
    div_exact_odd(w3, 3, INV_3);
    sub_mul_word(w5, 64, w0);
    sub_mul_word(w5, 16, w2);
    sub_mul_word(w5, 4, w4);
    sub_from(w5, w6);
    sar(w5, 1);
    t.copy_from_slice(w1);
    mul_word(t, 16);
    sub_from(t, w5);
    w5.copy_from_slice(w3);
    mul_word(w5, 12);
    sub_from(w5, t);
    div_exact_odd(w5, 45, INV_45);
    sub_mul_word(w3, 5, w5);
    sub_from(w1, w3);
    sub_from(w1, w5);

    // ---- c += sign * sum c_i x^i (each c_i nonnegative; c_i x^i fits in c)
    let mut carry: SignedWord = 0;
    for (i, w) in [&*w0, &*w1, &*w2, &*w3, &*w4, &*w5, &*w6]
        .into_iter()
        .enumerate()
    {
        debug_assert!(w[len - 1] >> (WORD_BITS - 1) == 0, "c_{} negative", i);
        let mut l = len;
        while l > 0 && w[l - 1] == 0 {
            l -= 1;
        }
        carry += add::add_signed_in_place(&mut c[i * n4..], sign, &w[..l]);
    }
    debug_assert!(carry.abs() <= 1);
    carry
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory::MemoryAllocation;

    fn words(n: usize, s: &mut u64, kind: u32) -> alloc::vec::Vec<Word> {
        (0..n)
            .map(|i| match kind {
                0 => Word::MAX,
                1 => {
                    if i % 7 == 0 {
                        1
                    } else {
                        0
                    }
                }
                _ => {
                    *s ^= *s << 13;
                    *s ^= *s >> 7;
                    *s ^= *s << 17;
                    *s as Word
                }
            })
            .collect()
    }

    /// c0 + sign a b by Toom-4 equals the same by Toom-3, for both signs,
    /// a nonzero starting c, all-ones, sparse and random operands, balanced
    /// and unbalanced, every length from MIN_LEN to 140 and some larger.
    #[test]
    fn toom_4_equals_toom_3() {
        let mut s = 0x7004_0001u64;
        let mut lens: alloc::vec::Vec<usize> = (MIN_LEN..=140).collect();
        lens.extend([255, 256, 257, 400, 511, 777]);
        for &n in &lens {
            for kind in 0..3 {
                for (la, sign) in [
                    (n, Positive),
                    (n, Negative),
                    (2 * n + 5, Positive),
                    (3 * n, Negative),
                ] {
                    let a = words(la, &mut s, kind);
                    let b = words(n, &mut s, kind);
                    let c0 = words(la + n, &mut s, 2);
                    let layout = memory::max_layout(
                        memory_requirement_up_to(n),
                        crate::mul::toom_3::memory_requirement_up_to(n),
                    );
                    let mut want = c0.clone();
                    let mut got = c0.clone();
                    let cw = {
                        let mut alloc = MemoryAllocation::new(layout);
                        crate::mul::toom_3::add_signed_mul(
                            &mut want,
                            sign,
                            &a,
                            &b,
                            &mut alloc.memory(),
                        )
                    };
                    let cg = {
                        let mut alloc = MemoryAllocation::new(layout);
                        add_signed_mul(&mut got, sign, &a, &b, &mut alloc.memory())
                    };
                    assert_eq!(
                        (cg, &got),
                        (cw, &want),
                        "n = {n}, la = {la}, kind {kind}, {sign:?}"
                    );
                }
            }
        }
    }

    /// The Toom-4 square equals the general product of a with itself (Toom-3, or
    /// whatever the dispatch takes), every length from MIN_LEN to 140 and some
    /// larger, for all-ones, sparse and random words.
    #[test]
    fn toom_4_square_equals_the_product() {
        let mut s = 0x7004_5001u64;
        let mut lens: alloc::vec::Vec<usize> = (MIN_LEN..=140).collect();
        lens.extend([255, 256, 257, 301, 400, 511, 777]);
        for &n in &lens {
            for kind in 0..3 {
                let a = words(n, &mut s, kind);
                let layout = memory::max_layout(
                    sqr_memory_requirement_up_to(n),
                    crate::mul::toom_3::memory_requirement_up_to(n),
                );
                let mut want = alloc::vec![0 as Word; 2 * n];
                let mut got = alloc::vec![0 as Word; 2 * n];
                {
                    let mut alloc = MemoryAllocation::new(layout);
                    let c = crate::mul::toom_3::add_signed_mul_same_len(
                        &mut want,
                        Positive,
                        &a,
                        &a,
                        &mut alloc.memory(),
                    );
                    assert_eq!(c, 0);
                }
                {
                    let mut alloc = MemoryAllocation::new(layout);
                    square(&mut got, &a, &mut alloc.memory());
                }
                assert!(got == want, "n = {n}, kind {kind}");
            }
        }
    }

    /// Through the dispatch, with the dispatch's own memory: products and
    /// squares at 300 words (Toom-3) and 301 (Toom-4, its counter advancing),
    /// and 302 and 600, against an independent u128 schoolbook, for random,
    /// all-ones and sparse words.
    #[test]
    #[cfg(feature = "std")]
    fn the_dispatch_takes_toom_4_from_301_words() {
        fn school(a: &[Word], b: &[Word]) -> alloc::vec::Vec<Word> {
            let mut c = alloc::vec![0 as Word; a.len() + b.len()];
            for (i, &x) in a.iter().enumerate() {
                let mut carry: crate::arch::word::DoubleWord = 0;
                for (j, &y) in b.iter().enumerate() {
                    let t = c[i + j] as crate::arch::word::DoubleWord
                        + x as crate::arch::word::DoubleWord * y as crate::arch::word::DoubleWord
                        + carry;
                    c[i + j] = t as Word;
                    carry = t >> Word::BITS;
                }
                c[i + b.len()] = carry as Word;
            }
            c
        }
        let toom4 = || calls::TOOM_4.with(|x| x.get());
        let mut s = 0x7004_0301u64;
        for n in [300usize, 301, 302, 600] {
            for kind in 0..3 {
                let a = words(n, &mut s, kind);
                let b = words(n, &mut s, kind);
                // the product, with mul's own requirement
                let mut c = alloc::vec![0 as Word; 2 * n];
                let before = toom4();
                {
                    let mut alloc =
                        MemoryAllocation::new(crate::mul::memory_requirement_exact(2 * n, n));
                    crate::mul::multiply(&mut c, &a, &b, &mut alloc.memory());
                }
                let ran = toom4() > before;
                assert!(c == school(&a, &b), "the product at {n} words, kind {kind}");
                assert_eq!(ran, n > 300, "Toom-4 for the product at {n} words");
                // the square, with sqr's own requirement
                let mut q = alloc::vec![0 as Word; 2 * n];
                let before = toom4();
                {
                    let mut alloc = MemoryAllocation::new(crate::sqr::memory_requirement_exact(n));
                    crate::sqr::sqr(&mut q, &a, &mut alloc.memory());
                }
                let ran = toom4() > before;
                assert!(q == school(&a, &a), "the square at {n} words, kind {kind}");
                assert_eq!(ran, n > 300, "Toom-4 for the square at {n} words");
            }
        }
    }

    #[test]
    fn exact_division_by_odd_words() {
        for d in [3 as Word, 45, 1, 7, Word::MAX] {
            let inv = inverse_odd(d);
            assert_eq!(d.wrapping_mul(inv), 1);
            // q d / d = q, for q of either sign
            for q in [0 as Word, 1, 12345, Word::MAX / 3] {
                for neg in [false, true] {
                    let mut x = [q, q ^ 0x55, 0, 0];
                    if neg {
                        negate(&mut x);
                    }
                    let want = x;
                    let _carry = crate::mul::mul_word_in_place(&mut x, d);
                    div_exact_odd(&mut x, d, inv);
                    assert_eq!(x, want, "d = {d}, q = {q}, neg {neg}");
                }
            }
        }
    }

    /// Toom-3 against Toom-4 by length (the crossover):
    ///   cargo test --release -p dashu-int --lib toom_4::tests::crossover -- --ignored --nocapture
    #[test]
    #[ignore]
    #[cfg(feature = "std")]
    fn crossover() {
        use std::time::Instant;
        let mut s = 0x7004_0002u64;
        for n in [
            100usize, 150, 200, 250, 300, 350, 400, 500, 600, 800, 1000, 1500, 2000, 3000, 4000,
        ] {
            let a = words(n, &mut s, 2);
            let b = words(n, &mut s, 2);
            let layout = memory::max_layout(
                memory_requirement_up_to(n),
                crate::mul::toom_3::memory_requirement_up_to(n),
            );
            let mut alloc = MemoryAllocation::new(layout);
            let mut c = alloc::vec![0 as Word; 2 * n];
            let mut time = |f: &mut dyn FnMut(&mut [Word], &mut Memory)| {
                let mut best = f64::MAX;
                for _ in 0..7 {
                    let reps = (2_000_000 / (n * n / 50 + 1)).max(1);
                    let t = Instant::now();
                    for _ in 0..reps {
                        c.fill(0);
                        f(&mut c, &mut alloc.memory());
                    }
                    best = best.min(t.elapsed().as_secs_f64() / reps as f64);
                }
                best
            };
            let t3 = time(&mut |c, m| {
                let _carry = crate::mul::toom_3::add_signed_mul_same_len(c, Positive, &a, &b, m);
            });
            let t4 = time(&mut |c, m| {
                let _carry = add_signed_mul_same_len(c, Positive, &a, &b, m);
            });
            std::println!(
                "{n:>6} toom3 {:>10.1} us  toom4 {:>10.1} us  ratio {:.3}",
                t3 * 1e6,
                t4 * 1e6,
                t4 / t3
            );
        }
    }

    /// The schoolbook kernel's time per word product, n x n for small n:
    ///   cargo test --release -p dashu-int --lib toom_4::tests::basecase -- --ignored --nocapture
    #[test]
    #[ignore]
    #[cfg(feature = "std")]
    fn basecase() {
        use std::time::Instant;
        let mut s = 0x7004_0003u64;
        for n in [2usize, 4, 8, 12, 16, 24, 32, 48, 64, 96] {
            let a = words(n, &mut s, 2);
            let b = words(n, &mut s, 2);
            let layout = crate::mul::memory_requirement_up_to(2 * n, n);
            let mut alloc = MemoryAllocation::new(layout);
            let mut c = alloc::vec![0 as Word; 2 * n];
            let reps = 4_000_000 / (n * n) + 10;
            let mut best = f64::MAX;
            for _ in 0..9 {
                let t = Instant::now();
                for _ in 0..reps {
                    c.fill(0);
                    let _carry = crate::mul::add_signed_mul_same_len(
                        &mut c,
                        Positive,
                        &a,
                        &b,
                        &mut alloc.memory(),
                    );
                    core::hint::black_box(&mut c);
                }
                best = best.min(t.elapsed().as_secs_f64() / reps as f64);
            }
            std::println!(
                "{n:>4} words: {:>9.1} ns, {:.3} ns per word product",
                best * 1e9,
                best * 1e9 / (n * n) as f64
            );
        }
    }
}
