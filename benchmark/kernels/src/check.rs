//! The differential gate's corpus, shared by the test (tests/gate.rs) and the timing drivers,
//! which run it on every variant before timing anything and refuse to time a variant that
//! fails: random words, edge words (0, 1, all ones, 2^63, all ones minus one) for every
//! operand and multiplier, and carry runs started at every position, for lengths 0-64, 100
//! and 300.

use crate::{reference, AddMulWord, Variant};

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

fn same(f: AddMulWord, w: &[u64], mult: u64, b: &[u64], what: &str) -> Result<(), String> {
    let (mut want, mut got) = (w.to_vec(), w.to_vec());
    let c0 = unsafe { reference::add_mul_word_same_len_in_place(&mut want, mult, b) };
    let c1 = unsafe { f(&mut got, mult, b) };
    if c0 == c1 && want == got {
        Ok(())
    } else {
        Err(format!("{what}, n = {}, mult = {mult:#x}", w.len()))
    }
}

/// Whether variant `f` agrees with the reference on the whole corpus; the first difference
/// otherwise.
pub fn add_mul_word(f: AddMulWord) -> Result<(), String> {
    let mut rng = Rng(0x5eed_0001);
    for n in (0..=64).chain([100, 300]) {
        for _ in 0..8 {
            let w: Vec<u64> = (0..n).map(|_| rng.next()).collect();
            let b: Vec<u64> = (0..n).map(|_| rng.next()).collect();
            for mult in EDGE.iter().copied().chain([rng.next()]) {
                same(f, &w, mult, &b, "random words")?;
            }
        }
        for &x in &EDGE {
            for &y in &EDGE {
                for &m in &EDGE {
                    same(f, &vec![x; n], m, &vec![y; n], "edge words")?;
                }
            }
        }
        for p in 0..n {
            let ones = vec![u64::MAX; n];
            let mut single = vec![0u64; n];
            single[p] = u64::MAX;
            let mut hole = vec![u64::MAX; n];
            hole[p] = 0;
            for m in [1u64, u64::MAX, 1 << 63] {
                same(f, &ones, m, &single, "carry run from one word")?;
                same(f, &ones, m, &hole, "all ones but one word")?;
                same(f, &hole, m, &ones, "a zero destination word")?;
            }
        }
    }
    Ok(())
}

/// The variants this CPU can run, each gated; exits the process with status 1, naming the
/// failures, if any variant fails (the timing drivers call this before timing).
pub fn gated_or_exit(variants: Vec<Variant<AddMulWord>>) -> Vec<Variant<AddMulWord>> {
    let v: Vec<_> = variants.into_iter().filter(|v| (v.available)()).collect();
    let failures: Vec<String> = v
        .iter()
        .filter_map(|x| add_mul_word(x.f).err().map(|e| format!("{}: {e}", x.name)))
        .collect();
    if !failures.is_empty() {
        eprintln!("differential gate failed; nothing timed:");
        for f in &failures {
            eprintln!("  {f}");
        }
        std::process::exit(1);
    }
    v
}
