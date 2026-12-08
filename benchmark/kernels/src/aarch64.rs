//! aarch64 variants: MUL/UMULH products, the carry word folded with ADDS/ADC
//! (one flag chain, so each word's two additions are kept local), unrolled.

use crate::{AddMulWord, Variant};
use core::arch::asm;

fn always() -> bool {
    true
}

pub fn add_mul_word_variants() -> Vec<Variant<AddMulWord>> {
    vec![
        Variant {
            name: "a64-u1",
            f: add_mul_word_a64_u1,
            available: always,
        },
        Variant {
            name: "a64-u2",
            f: add_mul_word_a64_u2,
            available: always,
        },
        Variant {
            name: "a64-u4",
            f: add_mul_word_a64_u4,
            available: always,
        },
    ]
}

/// One word per iteration.
///
/// # Safety
/// Equal lengths.
pub unsafe fn add_mul_word_a64_u1(words: &mut [u64], mult: u64, rhs: &[u64]) -> u64 {
    assert_eq!(words.len(), rhs.len());
    let n = words.len();
    let mut carry = 0u64;
    if n == 0 {
        return 0;
    }
    asm!(
        "2:",
        "ldr {b0}, [{b}], #8",
        "ldr {w0}, [{w}]",
        "mul {lo}, {b0}, {m}",
        "umulh {hi}, {b0}, {m}",
        "adds {lo}, {lo}, {c}",
        "adc {hi}, {hi}, xzr",
        "adds {lo}, {lo}, {w0}",
        "adc {c}, {hi}, xzr",
        "str {lo}, [{w}], #8",
        "subs {n}, {n}, #1",
        "b.ne 2b",
        b = inout(reg) rhs.as_ptr() => _,
        w = inout(reg) words.as_mut_ptr() => _,
        n = inout(reg) n => _,
        m = in(reg) mult,
        c = inout(reg) carry,
        b0 = out(reg) _,
        w0 = out(reg) _,
        lo = out(reg) _,
        hi = out(reg) _,
        options(nostack),
    );
    carry
}

macro_rules! unrolled {
    ($name:ident, $k:literal, $body:literal) => {
        /// The leading n mod k words by the one-word loop, then k words per iteration.
        ///
        /// # Safety
        /// Equal lengths.
        pub unsafe fn $name(words: &mut [u64], mult: u64, rhs: &[u64]) -> u64 {
            assert_eq!(words.len(), rhs.len());
            let n = words.len();
            let r = n % $k;
            let mut carry = add_mul_word_a64_u1(&mut words[..r], mult, &rhs[..r]);
            let m = (n - r) / $k;
            if m == 0 {
                return carry;
            }
            asm!(
                "2:",
                $body,
                "subs {n}, {n}, #1",
                "b.ne 2b",
                b = inout(reg) rhs.as_ptr().add(r) => _,
                w = inout(reg) words.as_mut_ptr().add(r) => _,
                n = inout(reg) m => _,
                m = in(reg) mult,
                c = inout(reg) carry,
                b0 = out(reg) _, b1 = out(reg) _, w0 = out(reg) _, w1 = out(reg) _,
                lo0 = out(reg) _, hi0 = out(reg) _, lo1 = out(reg) _, hi1 = out(reg) _,
                options(nostack),
            );
            carry
        }
    };
}

// (two words per step: both products first, then the two carry folds)
unrolled!(
    add_mul_word_a64_u2,
    2,
    "ldp {b0}, {b1}, [{b}], #16
    ldp {w0}, {w1}, [{w}]
    mul {lo0}, {b0}, {m}
    umulh {hi0}, {b0}, {m}
    mul {lo1}, {b1}, {m}
    umulh {hi1}, {b1}, {m}
    adds {lo0}, {lo0}, {c}
    adc {hi0}, {hi0}, xzr
    adds {lo0}, {lo0}, {w0}
    adc {hi0}, {hi0}, xzr
    adds {lo1}, {lo1}, {hi0}
    adc {hi1}, {hi1}, xzr
    adds {lo1}, {lo1}, {w1}
    adc {c}, {hi1}, xzr
    stp {lo0}, {lo1}, [{w}], #16"
);

unrolled!(
    add_mul_word_a64_u4,
    4,
    "ldp {b0}, {b1}, [{b}], #16
    ldp {w0}, {w1}, [{w}]
    mul {lo0}, {b0}, {m}
    umulh {hi0}, {b0}, {m}
    mul {lo1}, {b1}, {m}
    umulh {hi1}, {b1}, {m}
    adds {lo0}, {lo0}, {c}
    adc {hi0}, {hi0}, xzr
    adds {lo0}, {lo0}, {w0}
    adc {hi0}, {hi0}, xzr
    adds {lo1}, {lo1}, {hi0}
    adc {hi1}, {hi1}, xzr
    adds {lo1}, {lo1}, {w1}
    adc {c}, {hi1}, xzr
    stp {lo0}, {lo1}, [{w}], #16
    ldp {b0}, {b1}, [{b}], #16
    ldp {w0}, {w1}, [{w}]
    mul {lo0}, {b0}, {m}
    umulh {hi0}, {b0}, {m}
    mul {lo1}, {b1}, {m}
    umulh {hi1}, {b1}, {m}
    adds {lo0}, {lo0}, {c}
    adc {hi0}, {hi0}, xzr
    adds {lo0}, {lo0}, {w0}
    adc {hi0}, {hi0}, xzr
    adds {lo1}, {lo1}, {hi0}
    adc {hi1}, {hi1}, xzr
    adds {lo1}, {lo1}, {w1}
    adc {c}, {hi1}, xzr
    stp {lo0}, {lo1}, [{w}], #16"
);
