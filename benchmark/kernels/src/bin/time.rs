//! Timing driver: each available variant against the reference, interleaved
//! (reference, variant, reference, variant, ...), median of 5 rounds, ns per call,
//! at the given lengths. Prints a Markdown table and the CPU model; numbers from one
//! machine compare only with each other.

use dashu_kernels::add_mul_word_variants;
use std::hint::black_box;
use std::time::Instant;

fn time_one(f: dashu_kernels::AddMulWord, n: usize, reps: usize) -> f64 {
    let mut w: Vec<u64> = (0..n as u64)
        .map(|i| i.wrapping_mul(0x9e37_79b9_7f4a_7c15))
        .collect();
    let b: Vec<u64> = (0..n as u64)
        .map(|i| i.wrapping_mul(0xbf58_476d_1ce4_e5b9) | 1)
        .collect();
    let t = Instant::now();
    let mut acc = 0u64;
    for _ in 0..reps {
        acc = acc.wrapping_add(unsafe {
            f(black_box(&mut w), black_box(0xdead_beef_1234_5679), black_box(&b))
        });
    }
    black_box(acc);
    t.elapsed().as_nanos() as f64 / reps as f64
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
        vec![1, 2, 4, 8, 16, 32, 64, 128, 300]
    } else {
        sizes
    };
    // (every variant passes the differential gate first, or nothing is timed)
    let variants = dashu_kernels::check::gated_or_exit(add_mul_word_variants());
    let cpu = std::fs::read_to_string("/proc/cpuinfo")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("model name"))
                .map(|l| l.split(':').nth(1).unwrap_or("").trim().to_string())
        })
        .unwrap_or_default();
    println!("cpu: {cpu}");
    let reference = variants[0].f;
    print!("| words | reference ns |");
    for v in &variants[1..] {
        print!(" {} ns | ratio |", v.name);
    }
    println!();
    print!("|---:|---:|");
    for _ in &variants[1..] {
        print!("---:|---:|");
    }
    println!();
    for &n in &sizes {
        let reps = (2_000_000 / (n + 4)).max(1000);
        let mut cols = Vec::new();
        let mut ref_all = Vec::new();
        for v in &variants[1..] {
            let (mut r, mut x) = (Vec::new(), Vec::new());
            for _ in 0..5 {
                r.push(time_one(reference, n, reps));
                x.push(time_one(v.f, n, reps));
            }
            let (mr, mx) = (median(r.clone()), median(x));
            ref_all.extend(r);
            cols.push((mx, mx / mr));
        }
        print!("| {n} | {:.1} |", median(ref_all));
        for (mx, ratio) in cols {
            print!(" {mx:.1} | {ratio:.3} |");
        }
        println!();
    }
}
