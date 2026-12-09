//! x86-64 word kernels written with inline assembly, selected at run time.
//!
//! Each kernel returns `None` when this CPU lacks the instructions it needs, and the
//! caller then runs its portable loop; the results are identical either way. The
//! portable path stays the reference and is exercised on its own by the `force_bits`
//! test builds (which select the generic architecture modules instead of this one).

use crate::arch::word::Word;
use core::arch::asm;

/// Tests: how many times each assembly kernel ran on this thread, so a test can
/// check that the dispatch takes them (a dispatch that stopped calling one
/// would still give right results through the portable loops).
#[cfg(all(test, feature = "std"))]
pub(crate) mod calls {
    use core::cell::Cell;
    std::thread_local! {
        pub(crate) static ADD_ROW: Cell<u64> = const { Cell::new(0) };
        pub(crate) static SUB_ROW: Cell<u64> = const { Cell::new(0) };
        pub(crate) static ADD_ROWS: Cell<u64> = const { Cell::new(0) };
        pub(crate) static SUB_ROWS: Cell<u64> = const { Cell::new(0) };
        pub(crate) static ADD_DWORD: Cell<u64> = const { Cell::new(0) };
        pub(crate) static SQR_DIAG: Cell<u64> = const { Cell::new(0) };
        pub(crate) static SQR_ROWS: Cell<u64> = const { Cell::new(0) };
    }
    pub(crate) fn bump(c: &'static std::thread::LocalKey<Cell<u64>>) {
        c.with(|x| x.set(x.get() + 1));
    }
    pub(crate) fn get(c: &'static std::thread::LocalKey<Cell<u64>>) -> u64 {
        c.with(|x| x.get())
    }
}

/// Whether this CPU has MULX (BMI2) and ADCX/ADOX (ADX).
///
/// With the `std` feature the answer comes from the standard library's feature
/// detection, which caches it; without `std` the kernels are used only when the
/// crate itself is compiled with both features enabled.
#[inline]
pub(crate) fn has_mulx_adx() -> bool {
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
    #[cfg(all(test, feature = "std"))]
    calls::bump(&calls::ADD_ROW);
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
        b = in(reg) b_end,
        w = in(reg) w_end,
        hi = out(reg) _,
        lo = out(reg) _,
        hip = inout(reg) carry,
        inout("rcx") -(m as isize) => _,
        in("rdx") mult,
        options(nostack),
    );
    carry
}

/// `words -= mult * rhs` over equal lengths, returning the borrow word (the amount
/// to subtract from the word above), when this CPU has MULX and ADX; `None`
/// otherwise.
#[inline]
pub(crate) fn sub_mul_word_same_len_in_place(
    words: &mut [Word],
    mult: Word,
    rhs: &[Word],
) -> Option<Word> {
    if !has_mulx_adx() {
        return None;
    }
    // SAFETY: the CPU has MULX and ADX (checked above); the lengths are equal.
    Some(unsafe { sub_mul_word_same_len_in_place_mulx_adx(words, mult, rhs) })
}

/// `words -= mult * rhs` as the complement of an addition: `!(!words + mult * rhs)`
/// is `words - mult * rhs` modulo B^n, and the addition's carry out is the
/// subtraction's borrow.  So the loop is `add_mul_word_same_len_in_place_mulx_adx`'s,
/// with each destination word complemented before its ADCX and the sum complemented
/// before its store (NOT leaves the flags alone).  The leading `n mod 4` words go
/// one at a time in the same complement form.
///
/// # Safety
/// The CPU must have BMI2 and ADX, and `words.len() == rhs.len()`.
#[target_feature(enable = "bmi2,adx")]
unsafe fn sub_mul_word_same_len_in_place_mulx_adx(
    words: &mut [Word],
    mult: Word,
    rhs: &[Word],
) -> Word {
    #[cfg(all(test, feature = "std"))]
    calls::bump(&calls::SUB_ROW);
    assert!(words.len() == rhs.len());
    let n = words.len();
    let r = n % 4;
    let mut carry: Word = 0;
    for (a, &b) in words[..r].iter_mut().zip(&rhs[..r]) {
        let t = (mult as u128) * (b as u128) + (!*a as u128) + (carry as u128);
        *a = !(t as Word);
        carry = (t >> 64) as Word;
    }
    let m = n - r;
    if m == 0 {
        return carry;
    }
    // SAFETY: one past the end of `words` (n words), a valid pointer to form.
    let w_end = unsafe { words.as_mut_ptr().add(n) };
    // SAFETY: one past the end of `rhs` (n words: the lengths are equal).
    let b_end = unsafe { rhs.as_ptr().add(n) };
    // SAFETY: the CPU has MULX and ADX (the caller's contract).  The loop reads
    // rhs[r..n] and reads then writes words[r..n] only, through [end + 8*rcx + d] with
    // rcx running from -m up to 0 in steps of 4 (m a multiple of 4); nothing else in
    // memory, and no stack.  Registers: `b`, `w` (inputs, not written), `hi`, `lo`,
    // `t` (scratch outputs), `hip` (the carry in and out), rcx (the index, consumed)
    // and rdx (MULX's implicit multiplier, read only).  LEA, JRCXZ, MOV and NOT leave
    // CF and OF alone, so both chains survive across iterations.
    unsafe {
        asm!(
            // (clears CF and OF; the carry so far rides in `hip`)
            "xor {lo:e}, {lo:e}",
            "2:",
            "mulx {hi}, {lo}, qword ptr [{b} + 8*rcx]",
            "adox {lo}, {hip}",
            "mov {t}, qword ptr [{w} + 8*rcx]",
            "not {t}",
            "adcx {lo}, {t}",
            "not {lo}",
            "mov qword ptr [{w} + 8*rcx], {lo}",
            "mulx {hip}, {lo}, qword ptr [{b} + 8*rcx + 8]",
            "adox {lo}, {hi}",
            "mov {t}, qword ptr [{w} + 8*rcx + 8]",
            "not {t}",
            "adcx {lo}, {t}",
            "not {lo}",
            "mov qword ptr [{w} + 8*rcx + 8], {lo}",
            "mulx {hi}, {lo}, qword ptr [{b} + 8*rcx + 16]",
            "adox {lo}, {hip}",
            "mov {t}, qword ptr [{w} + 8*rcx + 16]",
            "not {t}",
            "adcx {lo}, {t}",
            "not {lo}",
            "mov qword ptr [{w} + 8*rcx + 16], {lo}",
            "mulx {hip}, {lo}, qword ptr [{b} + 8*rcx + 24]",
            "adox {lo}, {hi}",
            "mov {t}, qword ptr [{w} + 8*rcx + 24]",
            "not {t}",
            "adcx {lo}, {t}",
            "not {lo}",
            "mov qword ptr [{w} + 8*rcx + 24], {lo}",
            "lea rcx, [rcx + 4]",
            "jrcxz 3f",
            "jmp 2b",
            "3:",
            // (both pending carries into the high word; the result fits in one word)
            "mov {lo:e}, 0",
            "adox {hip}, {lo}",
            "adcx {hip}, {lo}",
            b = in(reg) b_end,
            w = in(reg) w_end,
            hi = out(reg) _,
            lo = out(reg) _,
            t = out(reg) _,
            hip = inout(reg) carry,
            inout("rcx") -(m as isize) => _,
            in("rdx") mult,
            options(nostack),
        );
    }
    carry
}

/// The schoolbook product's rows, `c += a * b` (`c.len() == a.len() + b.len()`):
/// one multiplier word per row by the one-row kernel, all rows in one call, so the
/// row kernel inlines (the same target features) and the feature check is made
/// once per product, not per row.  Returns whether the sum overflowed `c`; `None`
/// when this CPU lacks MULX or ADX.
#[inline]
pub(crate) fn add_mul_rows(c: &mut [Word], a: &[Word], b: &[Word]) -> Option<bool> {
    if !has_mulx_adx() {
        return None;
    }
    assert!(c.len() == a.len() + b.len());
    // SAFETY: the CPU has MULX and ADX (checked above); the lengths are as required.
    Some(unsafe { add_mul_rows_mulx_adx(c, a, b) })
}

/// # Safety
/// The CPU must have BMI2 and ADX, and `c.len() == a.len() + b.len()`.
#[target_feature(enable = "bmi2,adx")]
unsafe fn add_mul_rows_mulx_adx(c: &mut [Word], a: &[Word], b: &[Word]) -> bool {
    #[cfg(all(test, feature = "std"))]
    calls::bump(&calls::ADD_ROWS);
    let n = a.len();
    let mut overflow = false;
    for (i, &m) in b.iter().enumerate() {
        // SAFETY: the caller's contract (the features); the row is n words, as a is.
        let carry = unsafe { add_mul_word_same_len_in_place_mulx_adx(&mut c[i..i + n], m, a) };
        // (the carry into the word above, and on only when that word overflows)
        let (s, o) = c[i + n].overflowing_add(carry);
        c[i + n] = s;
        if o {
            overflow |= crate::add::add_one_in_place(&mut c[i + n + 1..]);
        }
    }
    overflow
}

/// The rows of `c -= a * b`, as [`add_mul_rows`]: returns whether the difference
/// borrowed past the top of `c`; `None` when this CPU lacks MULX or ADX.
#[inline]
pub(crate) fn sub_mul_rows(c: &mut [Word], a: &[Word], b: &[Word]) -> Option<bool> {
    if !has_mulx_adx() {
        return None;
    }
    assert!(c.len() == a.len() + b.len());
    // SAFETY: as in add_mul_rows.
    Some(unsafe { sub_mul_rows_mulx_adx(c, a, b) })
}

/// # Safety
/// The CPU must have BMI2 and ADX, and `c.len() == a.len() + b.len()`.
#[target_feature(enable = "bmi2,adx")]
unsafe fn sub_mul_rows_mulx_adx(c: &mut [Word], a: &[Word], b: &[Word]) -> bool {
    #[cfg(all(test, feature = "std"))]
    calls::bump(&calls::SUB_ROWS);
    let n = a.len();
    let mut borrow_out = false;
    for (i, &m) in b.iter().enumerate() {
        // SAFETY: as in add_mul_rows_mulx_adx.
        let borrow = unsafe { sub_mul_word_same_len_in_place_mulx_adx(&mut c[i..i + n], m, a) };
        let (s, u) = c[i + n].overflowing_sub(borrow);
        c[i + n] = s;
        if u {
            borrow_out |= crate::add::sub_one_in_place(&mut c[i + n + 1..]);
        }
    }
    borrow_out
}

/// The last step of a square: `b = 2 b + sum a[i]^2 B^(2i)` (b holds the
/// off-diagonal triangle, 2n words), in one sweep with two carry chains: ADOX
/// doubles each word (b + b on the overflow flag) and ADCX adds the diagonal
/// square's low or high word (on the carry flag).  The square fits in 2n words,
/// so both chains end with no carry.  `None` when this CPU lacks MULX or ADX.
#[inline]
pub(crate) fn sqr_double_add_diagonal(b: &mut [Word], a: &[Word]) -> Option<()> {
    if !has_mulx_adx() {
        return None;
    }
    assert!(b.len() == 2 * a.len());
    if a.is_empty() {
        return Some(());
    }
    // SAFETY: the CPU has MULX and ADX (checked above); b has 2n words.
    unsafe { sqr_double_add_diagonal_mulx_adx(b, a) };
    Some(())
}

/// # Safety
/// The CPU must have BMI2 and ADX, `b.len() == 2 * a.len()` and `a` nonempty.
#[target_feature(enable = "bmi2,adx")]
unsafe fn sqr_double_add_diagonal_mulx_adx(b: &mut [Word], a: &[Word]) {
    #[cfg(all(test, feature = "std"))]
    calls::bump(&calls::SQR_DIAG);
    let n = a.len();
    // SAFETY: one past the end of `a` (n words), a valid pointer to form.
    let a_end = unsafe { a.as_ptr().add(n) };
    // SAFETY: one past the end of `b` (2n words), a valid pointer to form.
    let b_end = unsafe { b.as_mut_ptr().add(2 * n) };
    let (of, cf): (Word, Word);
    // SAFETY: the CPU has MULX and ADX (the caller's contract).  The loop reads
    // a[i] and reads then writes b[2i] and b[2i + 1] for i < n only, through
    // [a_end + 8*rcx] and [b_end + 16*rcx + d] (the second as [b_end + 8*r2 + d]
    // with r2 = 2 rcx), rcx running from -n up to 0; no other memory and no
    // stack.  Registers: `a`, `b` (inputs, not written), `lo`, `hi`, `t` (scratch
    // outputs), `r2` (the doubled index, written), rcx (the index, consumed),
    // rdx (MULX's source, written: an output).  LEA, JRCXZ and MOV leave CF and OF
    // alone, so both chains survive across iterations; SETO/SETC read them at
    // the end for the caller's check.
    unsafe {
        asm!(
            // (clears CF and OF)
            "xor {t:e}, {t:e}",
            "2:",
            "mov rdx, qword ptr [{a} + 8*rcx]",
            "mulx {hi}, {lo}, rdx",
            "mov {t}, qword ptr [{b} + 8*{r2}]",
            "adox {t}, {t}",
            "adcx {t}, {lo}",
            "mov qword ptr [{b} + 8*{r2}], {t}",
            "mov {t}, qword ptr [{b} + 8*{r2} + 8]",
            "adox {t}, {t}",
            "adcx {t}, {hi}",
            "mov qword ptr [{b} + 8*{r2} + 8], {t}",
            "lea {r2}, [{r2} + 2]",
            "lea rcx, [rcx + 1]",
            "jrcxz 3f",
            "jmp 2b",
            "3:",
            "seto {lo:l}",
            "setc {hi:l}",
            a = in(reg) a_end,
            b = in(reg) b_end,
            lo = out(reg) of,
            hi = out(reg) cf,
            t = out(reg) _,
            r2 = inout(reg) -(2 * n as isize) => _,
            inout("rcx") -(n as isize) => _,
            out("rdx") _,
            options(nostack),
        );
    }
    debug_assert!(of & 0xff == 0 && cf & 0xff == 0, "a square overflowed 2n words");
}

/// The off-diagonal triangle of a square: `b[2i+1 .. n+i] += a[i] * a[i+1..n]` for
/// each i < n - 1, each row's carry stored at `b[n+i]` (b starts zero, so that word
/// is untouched when the row ends), by the one-row kernel, all rows in one call.
/// `None` when this CPU lacks MULX or ADX.
#[inline]
pub(crate) fn sqr_triangle(b: &mut [Word], a: &[Word]) -> Option<()> {
    if !has_mulx_adx() {
        return None;
    }
    assert!(b.len() == 2 * a.len());
    // SAFETY: the CPU has MULX and ADX (checked above); b has 2n words.
    unsafe { sqr_triangle_mulx_adx(b, a) };
    Some(())
}

/// # Safety
/// The CPU must have BMI2 and ADX, and `b.len() == 2 * a.len()`.
#[target_feature(enable = "bmi2,adx")]
unsafe fn sqr_triangle_mulx_adx(b: &mut [Word], a: &[Word]) {
    #[cfg(all(test, feature = "std"))]
    calls::bump(&calls::SQR_ROWS);
    let n = a.len();
    for i in 0..n.saturating_sub(1) {
        let rhs = &a[i + 1..];
        // SAFETY: the caller's contract (the features); the row is n - 1 - i words, as rhs is.
        let carry =
            unsafe { add_mul_word_same_len_in_place_mulx_adx(&mut b[2 * i + 1..n + i], a[i], rhs) };
        debug_assert!(b[n + i] == 0);
        b[n + i] = carry;
    }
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
    #[cfg(all(test, feature = "std"))]
    calls::bump(&calls::ADD_DWORD);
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
            inout("rcx") -(m as isize) => _,
            out("rdx") _,
            options(nostack),
        );
    } else {
        (of, cf) = (0, 0);
    }
    // column n: the two flag carries, hi0[n-1], lo1[n-1], hi1[n-2]; column n + 1: hi1[n-1]
    let s = (of as u128) + (cf as u128) + (h0p as u128) + (l1p as u128) + (h1pp as u128);
    (s as Word, h1p.wrapping_add((s >> 64) as Word))
}

// (the tests need std: its CPU detection, and the env and allocation the tests use)
#[cfg(all(test, feature = "std"))]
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

    fn portable_sub(words: &mut [Word], mult: Word, rhs: &[Word]) -> Word {
        let mut borrow: u128 = 0;
        for (a, &b) in words.iter_mut().zip(rhs) {
            let p = (mult as u128) * (b as u128) + borrow;
            let (d, under) = a.overflowing_sub(p as Word);
            *a = d;
            borrow = (p >> 64) + under as u128;
        }
        borrow as Word
    }

    /// The subtracting row equals the portable one: every length to 70 (every
    /// remainder mod 4 and several loop counts), all-ones, sparse and pseudo-random
    /// words, multipliers 0, 1, B - 1, 2^63 and random; and the portable
    /// `sub_mul_word_same_len_in_place` gives the same as well.
    #[test]
    fn sub_mul_word_matches_the_portable_loop() {
        if !has_mulx_adx() {
            assert!(sub_mul_word_same_len_in_place(&mut [1], 1, &[1]).is_none());
            return;
        }
        let mut s: u64 = 0x5ab0_0001;
        let mut next = move || {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            s as Word
        };
        for n in 0..=70usize {
            for kind in 0..4 {
                let mut gen = |i: usize| match kind {
                    0 => Word::MAX,
                    1 => (i % 5 == 0) as Word,
                    2 => 0,
                    _ => next(),
                };
                let b: Vec<Word> = (0..n).map(&mut gen).collect();
                let w: Vec<Word> = (0..n).map(|i| gen(i + 1)).collect();
                for mult in [0, 1, Word::MAX, 1 << 63, 0x9e37_79b9_7f4a_7c15] {
                    let (mut want, mut got) = (w.clone(), w.clone());
                    let c0 = portable_sub(&mut want, mult, &b);
                    let c1 = sub_mul_word_same_len_in_place(&mut got, mult, &b).expect("ran");
                    assert!(c0 == c1 && want == got, "n = {n}, kind {kind}, mult = {mult:#x}");
                    let mut lib = w.clone();
                    let c2 = crate::mul::sub_mul_word_same_len_in_place(&mut lib, mult, &b);
                    assert!(
                        c2 == c0 && lib == want,
                        "the dispatching row, n = {n}, mult = {mult:#x}"
                    );
                }
            }
        }
    }

    /// The dispatch takes every kernel on a CPU with MULX and ADX: the schoolbook
    /// product's rows (adding and, for a negative sign, subtracting), the
    /// one-row kernels through the crate's row functions, and the two-row
    /// kernel through its row function.  (On another CPU, only that none ran;
    /// the CI leg that needs them sets DASHU_REQUIRE_MULX_ADX=1, which
    /// `mulx_adx_present_where_required` enforces.)
    #[test]
    fn the_dispatch_takes_the_kernels() {
        use crate::Sign::{Negative, Positive};
        let n = 20; // (a schoolbook product: below the Karatsuba threshold)
        let a: Vec<Word> = (0..n as u64)
            .map(|i| i.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1)
            .collect();
        let b: Vec<Word> = (0..n as u64)
            .map(|i| i.wrapping_mul(0xc2b2_ae3d_27d4_eb4f) | 1)
            .collect();
        let mut alloc =
            crate::memory::MemoryAllocation::new(crate::mul::memory_requirement_up_to(2 * n, n));
        let mut c = vec![0 as Word; 2 * n];
        let mut w = a.clone();
        // each counter read around its own entry point only (the row functions
        // also run the one-row kernels)
        let ran = |counter: &'static std::thread::LocalKey<core::cell::Cell<u64>>,
                   f: &mut dyn FnMut()| {
            let before = calls::get(counter);
            f();
            calls::get(counter) > before
        };
        let mut mem = alloc.memory();
        let t0 = ran(&calls::ADD_ROWS, &mut || {
            let _carry = crate::mul::add_signed_mul(&mut c, Positive, &a, &b, &mut mem);
        });
        let t1 = ran(&calls::SUB_ROWS, &mut || {
            let _carry = crate::mul::add_signed_mul(&mut c, Negative, &a, &b, &mut mem);
        });
        let t2 = ran(&calls::ADD_ROW, &mut || {
            let _carry = crate::mul::add_mul_word_same_len_in_place(&mut w, 3, &b);
        });
        let t3 = ran(&calls::SUB_ROW, &mut || {
            let _carry = crate::mul::sub_mul_word_same_len_in_place(&mut w, 3, &b);
        });
        let t4 = ran(&calls::ADD_DWORD, &mut || {
            let _carry = crate::mul::add_mul_dword_same_len_in_place(&mut w, &b, 5, 7);
        });
        let mut sq = vec![0 as Word; 2 * n];
        // (a 20-word square: the triangle's rows from 20 words, then the fused pass)
        let rows_before = calls::get(&calls::SQR_ROWS);
        let t5 = ran(&calls::SQR_DIAG, &mut || {
            crate::sqr::sqr(&mut sq, &a, &mut mem);
        });
        let t6 = calls::get(&calls::SQR_ROWS) > rows_before;
        let mut want = vec![0 as Word; 2 * n];
        let _carry = crate::mul::add_signed_mul(&mut want, Positive, &a, &a, &mut mem);
        assert_eq!(sq, want, "the square by the kernels against a a");
        let took = [
            ("sqr_double_add_diagonal", t5),
            ("sqr_triangle", t6),
            ("add_mul_rows", t0),
            ("sub_mul_rows", t1),
            ("add_mul_word", t2),
            ("sub_mul_word", t3),
            ("add_mul_dword", t4),
        ];
        assert!(c.iter().all(|&x| x == 0), "a b - a b");
        for (name, took) in took {
            assert_eq!(took, has_mulx_adx(), "{name}: the kernel ran: {took}");
        }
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

    /// Operands placed flush against inaccessible pages, on both sides: a load or store
    /// outside the slices faults (SIGSEGV) instead of reading or corrupting neighbouring
    /// memory unnoticed. (Sanitizers don't instrument inline assembly; page protection does.)
    #[cfg(unix)]
    #[test]
    fn kernels_touch_only_their_operands() {
        if !has_mulx_adx() {
            return;
        }
        struct Guarded {
            base: *mut u8,
            len: usize,
            page: usize,
        }
        impl Guarded {
            // three pages: inaccessible, accessible, inaccessible
            fn new() -> Self {
                // SAFETY: sysconf has no preconditions.
                let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as usize;
                let len = 3 * page;
                // SAFETY: a fresh anonymous private mapping; the result is checked below.
                let base = unsafe {
                    libc::mmap(
                        core::ptr::null_mut(),
                        len,
                        libc::PROT_NONE,
                        libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
                        -1,
                        0,
                    )
                } as *mut u8;
                assert!(base as isize != -1);
                // SAFETY: page < len, inside the mapping.
                let mid = unsafe { base.add(page) } as *mut libc::c_void;
                assert_eq!(
                    // SAFETY: the middle page of our own mapping.
                    unsafe { libc::mprotect(mid, page, libc::PROT_READ | libc::PROT_WRITE) },
                    0
                );
                Guarded { base, len, page }
            }
            // n words ending at the upper guard page, or starting at the lower one
            fn slice(&mut self, n: usize, at_end: bool) -> &mut [Word] {
                let words = self.page / 8;
                let start = if at_end { words - n } else { 0 };
                // SAFETY: the n words lie in the accessible middle page (n <= page / 8), mapped until drop.
                unsafe {
                    core::slice::from_raw_parts_mut(
                        (self.base.add(self.page) as *mut Word).add(start),
                        n,
                    )
                }
            }
        }
        impl Drop for Guarded {
            fn drop(&mut self) {
                // SAFETY: the mapping made in new(), unmapped once.
                unsafe { libc::munmap(self.base as *mut libc::c_void, self.len) };
            }
        }
        let (mut gw, mut gb) = (Guarded::new(), Guarded::new());
        for n in 0..=40 {
            for (ew, eb) in [(true, true), (false, false), (true, false), (false, true)] {
                let w = gw.slice(n, ew);
                let b = gb.slice(n, eb);
                for (i, x) in w.iter_mut().enumerate() {
                    *x = Word::MAX - i as Word;
                }
                for (i, x) in b.iter_mut().enumerate() {
                    *x = (i as Word).wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
                }
                let (mut want, bb) = (w.to_vec(), b.to_vec());
                let c0 = portable_dword(&mut want, &bb, Word::MAX, 3, 5);
                let c1 = add_mul_dword_same_len_in_place(w, b, Word::MAX, 3, 5).unwrap();
                assert!(c0 == c1 && want == *w, "two-word kernel, n = {}", n);
                let mut want = w.to_vec();
                let c0 = portable(&mut want, Word::MAX, &bb);
                let c1 = add_mul_word_same_len_in_place(w, Word::MAX, b).unwrap();
                assert!(c0 == c1 && want == *w, "one-word kernel, n = {}", n);
            }
        }
    }

    #[test]
    fn add_mul_dword_matches_the_portable_loop_on_random_words() {
        if !has_mulx_adx() {
            return;
        }
        // random words at the lengths the schoolbook product uses (12..=24) and beyond
        let mut s: u64 = 0x2545_f491_4f6c_dd1d;
        let mut next = move || {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            s as Word
        };
        for n in 12..=64 {
            for _ in 0..64 {
                let w: Vec<Word> = (0..n).map(|_| next()).collect();
                let b: Vec<Word> = (0..n).map(|_| next()).collect();
                let (m0, m1, cin) = (next(), next(), next());
                let (mut want, mut got) = (w.clone(), w.clone());
                let c0 = portable_dword(&mut want, &b, m0, m1, cin);
                let c1 = add_mul_dword_same_len_in_place(&mut got, &b, m0, m1, cin).unwrap();
                assert!(c0 == c1 && want == got, "n = {}", n);
            }
        }
    }

    /// The kernel tests above return early on a CPU without MULX/ADX; a CI job that must
    /// exercise the assembly sets `DASHU_REQUIRE_MULX_ADX=1`, and this fails if it can't.
    #[test]
    fn mulx_adx_present_where_required() {
        if std::env::var("DASHU_REQUIRE_MULX_ADX").map_or(false, |v| v == "1") {
            assert!(has_mulx_adx(), "DASHU_REQUIRE_MULX_ADX=1, but this CPU lacks BMI2 or ADX");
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
