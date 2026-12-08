//! The differential gate: every available variant against the reference, on random
//! words, edge words (0, 1, all ones, 2^63), and structured carry runs at every
//! position, for lengths 0-64, 100 and 300. A variant that differs in any word or
//! in the returned carry fails the gate and is never timed.

use dashu_kernels::{add_mul_word_variants, reference};

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        // (splitmix64)
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut x = self.0;
        x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        x ^ (x >> 31)
    }
}

const EDGE: [u64; 5] = [0, 1, u64::MAX, 1 << 63, u64::MAX - 1];

fn lengths() -> impl Iterator<Item = usize> {
    (0..=64).chain([100, 300])
}

fn check(name: &str, f: dashu_kernels::AddMulWord, w: &[u64], mult: u64, b: &[u64], what: &str) {
    let (mut want, mut got) = (w.to_vec(), w.to_vec());
    let c0 = unsafe { reference::add_mul_word_same_len_in_place(&mut want, mult, b) };
    let c1 = unsafe { f(&mut got, mult, b) };
    assert!(c0 == c1 && want == got, "{name}: {what}, n = {}, mult = {mult:#x}", w.len());
}

#[test]
fn add_mul_word_variants_equal_the_reference() {
    let variants: Vec<_> = add_mul_word_variants().into_iter().filter(|v| (v.available)()).collect();
    eprintln!("gated: {:?}", variants.iter().map(|v| v.name).collect::<Vec<_>>());
    let mut rng = Rng(0x5eed_0001);
    for v in &variants {
        for n in lengths() {
            // random words, random and edge multipliers
            for _ in 0..8 {
                let w: Vec<u64> = (0..n).map(|_| rng.next()).collect();
                let b: Vec<u64> = (0..n).map(|_| rng.next()).collect();
                for mult in EDGE.iter().copied().chain([rng.next()]) {
                    check(v.name, v.f, &w, mult, &b, "random words");
                }
            }
            // every word an edge value, every combination of the three operands' edges
            for &x in &EDGE {
                for &y in &EDGE {
                    for &m in &EDGE {
                        check(v.name, v.f, &vec![x; n], m, &vec![y; n], "edge words");
                    }
                }
            }
            // carry runs: an all-ones destination, a single nonzero word of rhs at each
            // position (the carry ripples through every word above it), and its
            // complement (a single zero among all-ones)
            for p in 0..n {
                let ones = vec![u64::MAX; n];
                let mut single = vec![0u64; n];
                single[p] = u64::MAX;
                let mut hole = vec![u64::MAX; n];
                hole[p] = 0;
                for m in [1u64, u64::MAX, 1 << 63] {
                    check(v.name, v.f, &ones, m, &single, "carry run from one word");
                    check(v.name, v.f, &ones, m, &hole, "all ones but one word");
                    check(v.name, v.f, &hole, m, &ones, "a zero destination word");
                }
            }
        }
    }
}
