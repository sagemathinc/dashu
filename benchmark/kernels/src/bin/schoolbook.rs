//! A whole schoolbook product (n x n words) built on each row kernel: dashu-int's
//! two-word sweep (its BMI2 build), and single-word sweeps by the gated variants.
//! Checks the products agree, then times them interleaved (median of 5, ns per product).

use dashu_kernels::{add_mul_word_variants, reference};
use std::hint::black_box;
use std::time::Instant;

// (dashu-int's two-word sweep as it runs on this target: its BMI2 build on x86-64)
fn dword(c: &mut [u64], a: &[u64], m0: u64, m1: u64) -> (u64, u64) {
    #[cfg(target_arch = "x86_64")]
    if std::is_x86_feature_detected!("bmi2") {
        return unsafe { reference::add_mul_dword_same_len_in_place_bmi2(c, a, m0, m1) };
    }
    reference::add_mul_dword_same_len_in_place(c, a, m0, m1)
}

fn by_dword(c: &mut [u64], a: &[u64], b: &[u64]) {
    let n = a.len();
    c.fill(0);
    let mut i = 0;
    while i + 1 < b.len() {
        let (lo, hi) = dword(&mut c[i..i + n], a, b[i], b[i + 1]);
        let s = (c[i + n] as u128) + ((hi as u128) << 64 | lo as u128);
        c[i + n] = s as u64;
        let carry = reference::add_word_in_place(&mut c[i + n + 1..], (s >> 64) as u64);
        debug_assert_eq!(carry, 0);
        i += 2;
    }
    if i < b.len() {
        let carry = unsafe { reference::add_mul_word_same_len_in_place(&mut c[i..i + n], b[i], a) };
        reference::add_word_in_place(&mut c[i + n..], carry);
    }
}

fn by_rows(f: dashu_kernels::AddMulWord, c: &mut [u64], a: &[u64], b: &[u64]) {
    let n = a.len();
    c.fill(0);
    for (i, &m) in b.iter().enumerate() {
        // (row i: c[i..i+n] += a * m; the carry lands in c[i+n], still zero)
        c[i + n] = unsafe { f(&mut c[i..i + n], m, a) };
    }
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

fn main() {
    let sizes: Vec<usize> = std::env::args()
        .skip(1)
        .filter_map(|a| a.parse().ok())
        .collect();
    let sizes = if sizes.is_empty() {
        vec![2, 4, 8, 16, 24, 32]
    } else {
        sizes
    };
    // (every variant passes the differential gate first, or nothing is timed)
    let variants = dashu_kernels::check::gated_or_exit(add_mul_word_variants());
    print!("| words | two-word ns |");
    for v in &variants {
        print!(" rows {} ns | ratio |", v.name);
    }
    println!();
    for &n in &sizes {
        let a: Vec<u64> = (0..n as u64)
            .map(|i| i.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1)
            .collect();
        let b: Vec<u64> = (0..n as u64)
            .map(|i| !i.wrapping_mul(0xbf58_476d_1ce4_e5b9))
            .collect();
        let mut want = vec![0u64; 2 * n];
        by_dword(&mut want, &a, &b);
        let reps = (4_000_000 / (n * n + 8)).max(200);
        let time = |g: &mut dyn FnMut(&mut [u64])| {
            let mut c = vec![0u64; 2 * n];
            let t = Instant::now();
            for _ in 0..reps {
                g(black_box(&mut c));
            }
            black_box(&c);
            t.elapsed().as_nanos() as f64 / reps as f64
        };
        let mut base_all = Vec::new();
        let mut cols = Vec::new();
        for v in &variants {
            let mut got = vec![0u64; 2 * n];
            by_rows(v.f, &mut got, &a, &b);
            assert_eq!(got, want, "{} at {n} words", v.name);
            let (mut r, mut x) = (Vec::new(), Vec::new());
            for _ in 0..5 {
                r.push(time(&mut |c| by_dword(c, &a, &b)));
                x.push(time(&mut |c| by_rows(v.f, c, &a, &b)));
            }
            let (mr, mx) = (median(r.clone()), median(x));
            base_all.extend(r);
            cols.push((mx, mx / mr));
        }
        print!("| {n} | {:.1} |", median(base_all));
        for (mx, ratio) in cols {
            print!(" {mx:.1} | {ratio:.3} |");
        }
        println!();
    }
}
