//! Times duplicate grouping on a synthetic set (the Similar pictures view's work).
//!
//! ```text
//! cargo run --release -p nv-core --example dup_bench -- 100000
//! ```
//!
//! The set is deliberately duplicate-heavy (a few thousand centres, each with members a few bit flips away), which is
//! the hard case for the near-duplicate index: real picture hashes of bursts and resized copies look like this.

use nv_core::simhash::{exact_groups, similar_groups, GroupIndex, SIMILAR_DISTANCE};
use std::time::Instant;

fn main() {
    let n: usize = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(100_000);
    let mut seed = 0x9E37_79B9_7F4A_7C15u64;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    let centres: Vec<u64> = (0..(n / 20).max(1)).map(|_| next()).collect();
    let hashes: Vec<(u64, u64)> = (0..n)
        .map(|i| {
            let mut h = centres[i % centres.len()];
            for _ in 0..(i % 5) {
                h ^= 1 << (next() % 64);
            }
            (i as u64, h)
        })
        .collect();

    let t = Instant::now();
    let exact = exact_groups(&hashes);
    println!("exact:   {n} hashes -> {} groups in {:.1} ms", exact.len(), t.elapsed().as_secs_f64() * 1000.0);

    let t = Instant::now();
    let similar = similar_groups(&hashes, SIMILAR_DISTANCE);
    println!("similar: {n} hashes -> {} groups in {:.1} ms", similar.len(), t.elapsed().as_secs_f64() * 1000.0);

    // The incremental path the gallery uses: hashes arrive one at a time, then the kept set is asked for.
    let t = Instant::now();
    let mut index = GroupIndex::new(SIMILAR_DISTANCE);
    for &(id, h) in &hashes {
        index.add(id, h);
    }
    let kept = index.partners().len();
    println!("gallery: {n} hashes added one by one, {kept} have a partner, in {:.1} ms", t.elapsed().as_secs_f64() * 1000.0);
}
