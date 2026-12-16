//! Perceptual hashes for the gallery's duplicate finder: a 64-bit dHash and its Hamming distance.
//!
//! A dHash describes the gradients of a picture: it is reduced to a 9 x 8 grey grid and each row gives one bit per
//! horizontal neighbour comparison. Brightness and colour do not change it much, so resized or re-encoded copies of the
//! same shot land close together, while different pictures do not.

use nv_codecs::Image;
use std::collections::{HashMap, HashSet};

/// Number of grey samples across a row (one more than the bits that row contributes).
pub const DHASH_WIDTH: usize = 9;
/// Number of rows; each contributes `DHASH_WIDTH - 1` bits.
pub const DHASH_HEIGHT: usize = 8;
/// Two pictures are "similar" while their dHashes differ in at most this many bits.
pub const SIMILAR_DISTANCE: u32 = 12;
/// The 64-bit dHash is indexed as this many 16-bit blocks (multi-index hashing).
pub const MIH_BLOCKS: usize = 4;
const BLOCK_BITS: u32 = 16;

/// The perceptual hash of `img`: 64 bits from a 9 x 8 grey grid. Deterministic and pure.
pub fn dhash(img: &Image) -> u64 {
    if img.width == 0 || img.height == 0 || img.rgba.len() < img.width as usize * img.height as usize * 4 {
        return 0;
    }
    // The thumbnails are at most 256 px; shrinking first averages away noise and makes the sampling cheap.
    let small = nv_codecs::downscale(img, DHASH_WIDTH as u32);
    let (w, h) = (small.width as usize, small.height as usize);
    let mut bits = 0u64;
    for y in 0..DHASH_HEIGHT {
        let sy = (y * h / DHASH_HEIGHT).min(h - 1);
        let row = sy * w;
        let mut prev = luma(&small.rgba, row * 4);
        for x in 1..DHASH_WIDTH {
            let sx = (x * w / DHASH_WIDTH).min(w - 1);
            let here = luma(&small.rgba, (row + sx) * 4);
            bits = (bits << 1) | (prev > here) as u64;
            prev = here;
        }
    }
    bits
}

/// How many bits two dHashes differ in (0 = identical, 64 = opposite).
pub fn hamming(a: u64, b: u64) -> u32 {
    (a ^ b).count_ones()
}

// ---- grouping ---------------------------------------------------------------

fn find(parent: &mut [u32], mut x: u32) -> u32 {
    while parent[x as usize] != x {
        let up = parent[parent[x as usize] as usize];
        parent[x as usize] = up;
        x = up;
    }
    x
}

const NO_ITEM: u32 = u32::MAX;

/// Near-duplicates as connected components: hashes are added one by one and the ones within `max_distance`
/// of each other are joined (union-find). `max_distance` 0 groups identical hashes.
///
/// The search is multi-index hashing: a 64-bit hash is cut into 4 x 16-bit blocks, and only items whose block
/// values are close are compared. With `d` bits of distance and 4 blocks, at least one block differs in at most
/// `d / 4` bits (if every block differed in more, the total would be more than `d`), so probing every block
/// within that radius finds every pair; the exact Hamming distance then decides. Probing only exact blocks
/// would miss a pair whose differences are spread over all four blocks.
pub struct GroupIndex {
    max_distance: u32,
    /// `max_distance >= 64`: every hash matches every other.
    everything: bool,
    ids: Vec<u64>,
    hashes: Vec<u64>,
    parent: Vec<u32>,
    /// Members of a component, kept at its root (for "has a partner at all").
    size: Vec<u32>,
    /// Per block: the first item of each 16-bit bucket (NO_ITEM when empty) ...
    heads: Vec<Vec<u32>>,
    /// ... and per block and item: the next item in the same bucket.
    next: Vec<Vec<u32>>,
    /// Per block: block values within that block's probe radius of zero. Block 0 gets one bit more when the
    /// distance divides evenly by the block count (see `new`).
    masks: Vec<Vec<u16>>,
    /// Per item: the last `add` that looked at it, so a candidate found through several blocks is checked once.
    seen: Vec<u32>,
    stamp: u32,
}

impl GroupIndex {
    pub fn new(max_distance: u32) -> GroupIndex {
        let max_distance = max_distance.min(64);
        let everything = max_distance >= 64;
        // With distance 0 one block is enough (identical hashes share it); the similar search uses all four.
        let blocks = if max_distance == 0 { 1 } else { MIH_BLOCKS };
        let q = if everything { 0 } else { max_distance / blocks as u32 };
        // Pigeonhole: some block differs in at most q bits. When d is a multiple of the block count, the only
        // pairs no block at radius q-1 finds have every block at exactly q, so block 0 at radius q is enough for
        // them: that is 4 x ball(q-1) + the rest of ball(q) probes instead of 4 x ball(q) (1108 instead of 2788
        // at d = 12).
        let even = max_distance % blocks as u32 == 0;
        let masks: Vec<Vec<u16>> = (0..blocks)
            .map(|b| {
                let radius = if b == 0 { q } else if even { q.saturating_sub(1) } else { q };
                (0..=u16::MAX).filter(|m| m.count_ones() <= radius).collect()
            })
            .collect();
        GroupIndex {
            max_distance,
            everything,
            ids: Vec::new(),
            hashes: Vec::new(),
            parent: Vec::new(),
            size: Vec::new(),
            heads: (0..blocks).map(|_| vec![NO_ITEM; 1 << BLOCK_BITS]).collect(),
            next: (0..blocks).map(|_| Vec::new()).collect(),
            masks,
            seen: Vec::new(),
            stamp: 0,
        }
    }

    pub fn len(&self) -> usize {
        self.ids.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }

    /// Add one hash (ids are the caller's, e.g. a picture's path id). Callers add an id once.
    pub fn add(&mut self, id: u64, hash: u64) {
        let i = self.ids.len() as u32;
        self.ids.push(id);
        self.hashes.push(hash);
        self.parent.push(i);
        self.size.push(1);
        self.seen.push(0);
        self.stamp = self.stamp.wrapping_add(1);
        if self.stamp == 0 {
            // A stamp is only ever compared with the ones written after it: start the counts over.
            self.seen.iter_mut().for_each(|s| *s = 0);
            self.stamp = 1;
        }
        let stamp = self.stamp;
        if self.everything {
            // Every hash matches every other: one component from the first item on.
            if i > 0 {
                let root = find(&mut self.parent, 0);
                self.parent[i as usize] = root;
                self.size[root as usize] += 1;
            }
        } else {
            let parent = &mut self.parent;
            let size = &mut self.size;
            for block in 0..self.heads.len() {
                let value = ((hash >> (block as u32 * BLOCK_BITS)) & 0xFFFF) as u16;
                for mi in 0..self.masks[block].len() {
                    let key = (value ^ self.masks[block][mi]) as usize;
                    let mut j = self.heads[block][key];
                    while j != NO_ITEM {
                        if self.seen[j as usize] != stamp {
                            self.seen[j as usize] = stamp;
                            if hamming(self.hashes[j as usize], hash) <= self.max_distance {
                                let (ri, rj) = (find(parent, i), find(parent, j));
                                if ri != rj {
                                    let (big, small) = if size[ri as usize] >= size[rj as usize] { (ri, rj) } else { (rj, ri) };
                                    parent[small as usize] = big;
                                    size[big as usize] += size[small as usize];
                                }
                            }
                        }
                        j = self.next[block][j as usize];
                    }
                }
            }
        }
        for block in 0..self.heads.len() {
            let value = ((hash >> (block as u32 * BLOCK_BITS)) & 0xFFFF) as usize;
            self.next[block].push(self.heads[block][value]);
            self.heads[block][value] = i;
        }
    }

    /// The ids that have at least one partner (every member of every matching pair).
    pub fn partners(&mut self) -> HashSet<u64> {
        let mut out = HashSet::new();
        for i in 0..self.ids.len() as u32 {
            let root = find(&mut self.parent, i);
            if self.size[root as usize] > 1 {
                out.insert(self.ids[i as usize]);
            }
        }
        out
    }

    /// Every connected group of two or more, each sorted, the groups ordered by their smallest id.
    pub fn groups(&mut self) -> Vec<Vec<u64>> {
        let mut by_root: HashMap<u32, Vec<u64>> = HashMap::new();
        for i in 0..self.ids.len() as u32 {
            let root = find(&mut self.parent, i);
            by_root.entry(root).or_default().push(self.ids[i as usize]);
        }
        let mut out: Vec<Vec<u64>> = by_root.into_values().filter(|g| g.len() > 1).collect();
        for g in &mut out {
            g.sort_unstable();
        }
        out.sort_unstable_by(|a, b| a[0].cmp(&b[0]));
        out
    }
}

/// Groups of ids with exactly the same hash (singletons left out), each group sorted.
pub fn exact_groups(hashes: &[(u64, u64)]) -> Vec<Vec<u64>> {
    let mut by_hash: HashMap<u64, Vec<u64>> = HashMap::new();
    for &(id, h) in hashes {
        by_hash.entry(h).or_default().push(id);
    }
    let mut out: Vec<Vec<u64>> = by_hash.into_values().filter(|g| g.len() > 1).collect();
    for g in &mut out {
        g.sort_unstable();
    }
    out.sort_unstable_by(|a, b| a[0].cmp(&b[0]));
    out
}

/// Groups of ids connected by a chain of hashes at most `max_distance` apart (0 = identical), each group
/// sorted. Transitive by construction: A~B and B~C put A, B and C in one group even when A is not~C.
pub fn similar_groups(hashes: &[(u64, u64)], max_distance: u32) -> Vec<Vec<u64>> {
    let mut index = GroupIndex::new(max_distance);
    for &(id, h) in hashes {
        index.add(id, h);
    }
    index.groups()
}

#[inline]
fn luma(rgba: &[u8], at: usize) -> f32 {
    0.2126 * rgba[at] as f32 + 0.7152 * rgba[at + 1] as f32 + 0.0722 * rgba[at + 2] as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(w: u32, h: u32, f: impl Fn(u32, u32) -> [u8; 4]) -> Image {
        let mut rgba = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                rgba.extend_from_slice(&f(x, y));
            }
        }
        Image::new(w, h, rgba)
    }

    /// A horizontal ramp (the same gradient on every row).
    fn ramp(w: u32, h: u32, scale: f32) -> Image {
        image(w, h, |x, _| {
            let v = (((x * 200 / w.max(1)) as f32) * scale + 25.0).clamp(0.0, 255.0) as u8;
            [v, v, v, 255]
        })
    }

    #[test]
    fn the_same_picture_has_the_same_hash() {
        let a = ramp(300, 200, 1.0);
        assert_eq!(dhash(&a), dhash(&a));
        assert_eq!(hamming(dhash(&a), dhash(&a)), 0);
    }

    #[test]
    fn a_brightness_change_does_not_change_the_gradients() {
        let a = ramp(300, 200, 1.0);
        let b = ramp(300, 200, 1.1);
        assert_eq!(hamming(dhash(&a), dhash(&b)), 0, "dHash is gradient-based, not a brightness check");
    }

    #[test]
    fn a_horizontal_flip_moves_the_gradients_the_other_way() {
        let a = ramp(300, 200, 1.0);
        let flipped = nv_editor::raster::flip_horizontal(&nv_editor::Pixels::new(a.width, a.height, a.rgba.clone()));
        let b = Image::new(flipped.w, flipped.h, flipped.rgba);
        assert!(hamming(dhash(&a), dhash(&b)) > 32, "a mirrored ramp must not look like the original");
    }

    #[test]
    fn unrelated_pictures_are_far_apart() {
        let flat = image(200, 150, |_, _| [128, 128, 128, 255]);
        // A deterministic block pattern: enough structure that the gradients are not all the same.
        let noise = image(200, 150, |x, y| {
            let v = (((x * 73 + y * 151) ^ (x * y)) % 256) as u8;
            [v, v.wrapping_mul(3), v.wrapping_mul(7), 255]
        });
        assert!(hamming(dhash(&flat), dhash(&noise)) > 16, "{}", hamming(dhash(&flat), dhash(&noise)));
    }

    #[test]
    fn a_tiny_picture_is_accepted() {
        let a = image(9, 10, |x, y| [x as u8 * 20, y as u8 * 20, 0, 255]);
        let b = image(9, 10, |x, y| [x as u8 * 20, y as u8 * 20, 0, 255]);
        assert_eq!(dhash(&a), dhash(&b));
        // A one-pixel picture has no gradients at all and must not panic.
        assert_eq!(dhash(&image(1, 1, |_, _| [10, 20, 30, 255])), 0);
    }

    #[test]
    fn hamming_is_a_popcount() {
        assert_eq!(hamming(0, 0), 0);
        assert_eq!(hamming(0, u64::MAX), 64);
        assert_eq!(hamming(0b1011, 0b0010), 2);
        assert_eq!(hamming(0xAAAA, 0x5555), 16);
    }

    fn brute_groups(hashes: &[(u64, u64)], d: u32) -> Vec<Vec<u64>> {
        let mut parent: Vec<usize> = (0..hashes.len()).collect();
        fn root(p: &mut [usize], x: usize) -> usize {
            if p[x] != x {
                p[x] = root(p, p[x]);
            }
            p[x]
        }
        for i in 0..hashes.len() {
            for j in i + 1..hashes.len() {
                if hamming(hashes[i].1, hashes[j].1) <= d {
                    let (a, b) = (root(&mut parent, i), root(&mut parent, j));
                    parent[a] = b;
                }
            }
        }
        let mut by: HashMap<usize, Vec<u64>> = HashMap::new();
        for (i, &(id, _)) in hashes.iter().enumerate() {
            let r = root(&mut parent, i);
            by.entry(r).or_default().push(id);
        }
        let mut out: Vec<Vec<u64>> = by.into_values().filter(|g| g.len() > 1).collect();
        for g in &mut out {
            g.sort_unstable();
        }
        out.sort_unstable_by(|a, b| a[0].cmp(&b[0]));
        out
    }

    #[test]
    fn exact_groups_gather_identical_hashes() {
        let hashes = [(10, 7u64), (20, 7), (30, 9), (40, 7), (50, 1)];
        assert_eq!(exact_groups(&hashes), vec![vec![10, 20, 40]]);
        assert!(exact_groups(&[]).is_empty());
        assert!(exact_groups(&[(1, 1), (2, 2)]).is_empty(), "no duplicates, no groups");
    }

    #[test]
    fn similar_groups_are_transitive_even_when_the_ends_are_not() {
        // A~B and B~C are 12 bits each; A and C are 24 apart.
        let (a, b, c) = (0u64, 0x003F_003Fu64, 0x0FFF_0FFFu64);
        assert_eq!(hamming(a, b), 12);
        assert_eq!(hamming(b, c), 12);
        assert_eq!(hamming(a, c), 24);
        let groups = similar_groups(&[(1, a), (2, b), (3, c)], SIMILAR_DISTANCE);
        assert_eq!(groups, vec![vec![1, 2, 3]], "a chain is one group, the old filter's connected sets");
    }

    #[test]
    fn a_close_pair_with_no_identical_block_is_still_found() {
        // 3 differing bits in every one of the four 16-bit blocks: 12 in all, no block equal.
        let x = 0x0007_0007_0007_0007u64;
        assert_eq!(hamming(0, x), 12);
        for b in 0..4 {
            assert_ne!((0u64 >> (b * 16)) & 0xFFFF, (x >> (b * 16)) & 0xFFFF, "block {b} differs");
        }
        assert_eq!(similar_groups(&[(1, 0), (2, x)], SIMILAR_DISTANCE), vec![vec![1, 2]]);
        assert!(similar_groups(&[(1, 0), (2, x)], 11).is_empty(), "one bit over the limit is no match");
    }

    #[test]
    fn multi_index_hashing_agrees_with_comparing_every_pair() {
        // A deterministic scatter of hashes, and one built from clusters, at several distances.
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let mut scatter: Vec<(u64, u64)> = (0..250).map(|i| (i, next() & 0xFFF0_FF0F_FFF0_FF0F)).collect();
        let centres: Vec<u64> = (0..8).map(|_| next()).collect();
        for i in 0..120 {
            let c = centres[i % centres.len()];
            let flips = (next() & 0x7).count_ones() as usize + 1;
            let mut h = c;
            for _ in 0..flips {
                h ^= 1 << (next() % 64);
            }
            scatter.push((1000 + i as u64, h));
        }
        for d in [0, 1, 2, 3, 4, 7, 8, 12] {
            assert_eq!(similar_groups(&scatter, d), brute_groups(&scatter, d), "distance {d}");
        }
    }

    #[test]
    fn every_member_of_a_matching_pair_is_kept_and_loners_are_not() {
        let mut index = GroupIndex::new(SIMILAR_DISTANCE);
        for (id, h) in [(1, 0u64), (2, 0), (3, 0b1111), (4, u64::MAX), (5, 0x0FFF)] {
            index.add(id, h);
        }
        assert_eq!(index.partners(), HashSet::from([1, 2, 3, 5]));
        assert_eq!(index.groups(), vec![vec![1, 2, 3, 5]]);
        let mut empty = GroupIndex::new(SIMILAR_DISTANCE);
        assert!(empty.partners().is_empty() && empty.groups().is_empty());
        assert_eq!(empty.len(), 0);
    }

    #[test]
    fn the_widest_distance_groups_everything() {
        let hashes = [(1, 0u64), (2, u64::MAX), (3, 0x1234)];
        assert_eq!(similar_groups(&hashes, 64), vec![vec![1, 2, 3]]);
        let mut index = GroupIndex::new(64);
        for (id, h) in hashes {
            index.add(id, h);
        }
        assert_eq!(index.partners(), HashSet::from([1, 2, 3]));
    }
}
