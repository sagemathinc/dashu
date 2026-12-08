//! x86-64 variants: MULX (BMI2) products with two independent carry chains
//! (ADCX on the carry flag, ADOX on the overflow flag), so the addition of the
//! previous product's high word and the addition of the destination word don't
//! wait on each other. The loop counter runs from -n up to 0 with LEA and JRCXZ,
//! which leave both flags alone.

use crate::{AddMulWord, Variant};
use core::arch::asm;

fn bmi2_adx() -> bool {
    std::is_x86_feature_detected!("bmi2") && std::is_x86_feature_detected!("adx")
}

pub fn add_mul_word_variants() -> Vec<Variant<AddMulWord>> {
    vec![
        Variant {
            name: "adx-u1",
            f: add_mul_word_adx_u1,
            available: bmi2_adx,
        },
        Variant {
            name: "adx-u4",
            f: add_mul_word_adx_u4,
            available: bmi2_adx,
        },
    ]
}

/// One word per iteration.
///
/// # Safety
/// The CPU must have BMI2 and ADX; equal lengths.
pub unsafe fn add_mul_word_adx_u1(words: &mut [u64], mult: u64, rhs: &[u64]) -> u64 {
    assert_eq!(words.len(), rhs.len());
    let n = words.len();
    if n == 0 {
        return 0;
    }
    let w_end = words.as_mut_ptr().add(n);
    let b_end = rhs.as_ptr().add(n);
    let carry: u64;
    asm!(
        // (clears CF and OF)
        "xor {hip:e}, {hip:e}",
        "2:",
        "mulx {hi}, {lo}, qword ptr [{b} + 8*rcx]",
        "adox {lo}, {hip}",
        "adcx {lo}, qword ptr [{w} + 8*rcx]",
        "mov qword ptr [{w} + 8*rcx], {lo}",
        "mov {hip}, {hi}",
        "lea rcx, [rcx + 1]",
        "jrcxz 3f",
        "jmp 2b",
        "3:",
        "mov {lo:e}, 0",
        "adox {hip}, {lo}",
        "adcx {hip}, {lo}",
        inout("rcx") -(n as isize) => _,
        in("rdx") mult,
        b = in(reg) b_end,
        w = in(reg) w_end,
        hi = out(reg) _,
        lo = out(reg) _,
        hip = out(reg) carry,
        options(nostack),
    );
    carry
}

/// Four words per iteration (the remainder of n mod 4 first, one word at a time).
///
/// # Safety
/// The CPU must have BMI2 and ADX; equal lengths.
pub unsafe fn add_mul_word_adx_u4(words: &mut [u64], mult: u64, rhs: &[u64]) -> u64 {
    assert_eq!(words.len(), rhs.len());
    let n = words.len();
    let r = n % 4;
    // (the first r words by the one-word loop, its carry added into the rest)
    let mut carry = add_mul_word_adx_u1(&mut words[..r], mult, &rhs[..r]);
    let m = n - r;
    if m == 0 {
        return carry;
    }
    let w_end = words.as_mut_ptr().add(n);
    let b_end = rhs.as_ptr().add(n);
    asm!(
        // (clears CF and OF; the incoming carry rides in hip)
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
