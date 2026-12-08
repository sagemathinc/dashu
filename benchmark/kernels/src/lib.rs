//! Variants of dashu-int's word kernels, each with the signature of the portable reference
//! it replaces, checked against that reference by the differential gate (`check`, run by
//! `tests/gate.rs` and by each timing driver before it times anything, so a failing variant
//! is never timed). A variant enters dashu-int only after the gate, a carry sweep, a mutant
//! check and review.

#[cfg(target_arch = "aarch64")]
pub mod aarch64;
pub mod check;
pub mod reference;
#[cfg(target_arch = "x86_64")]
pub mod x86_64;
#[cfg(target_arch = "x86_64")]
pub mod x86_64_gen;

/// `words += mult * rhs` over equal lengths; returns the carry word.
pub type AddMulWord = unsafe fn(&mut [u64], u64, &[u64]) -> u64;

/// One variant of a kernel: its name, the function, and whether this CPU can run it.
pub struct Variant<F> {
    pub name: &'static str,
    pub f: F,
    pub available: fn() -> bool,
}

fn always() -> bool {
    true
}

/// Every add_mul_word_same_len_in_place variant, the reference first.
pub fn add_mul_word_variants() -> Vec<Variant<AddMulWord>> {
    let mut v: Vec<Variant<AddMulWord>> = vec![Variant {
        name: "reference",
        f: reference::add_mul_word_same_len_in_place,
        available: always,
    }];
    #[cfg(target_arch = "aarch64")]
    v.extend(aarch64::add_mul_word_variants());
    #[cfg(target_arch = "x86_64")]
    v.extend(x86_64::add_mul_word_variants());
    #[cfg(target_arch = "x86_64")]
    v.extend(x86_64_gen::add_mul_word_variants());
    v
}
