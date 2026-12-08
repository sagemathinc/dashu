//! The differential gate: every variant this CPU can run against the reference, on the
//! corpus in `dashu_kernels::check` (random words, edge words, carry runs at every position,
//! lengths 0-64, 100 and 300). The timing drivers run the same check before timing.

use dashu_kernels::{add_mul_word_variants, check};

#[test]
fn add_mul_word_variants_equal_the_reference() {
    let variants: Vec<_> = add_mul_word_variants()
        .into_iter()
        .filter(|v| (v.available)())
        .collect();
    eprintln!("gated: {:?}", variants.iter().map(|v| v.name).collect::<Vec<_>>());
    for v in &variants {
        if let Err(e) = check::add_mul_word(v.f) {
            panic!("{}: {e}", v.name);
        }
    }
}
