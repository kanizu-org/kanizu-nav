//! Compact, allocation-free sorts for cold and small-to-moderate slices.
//!
//! Replacing `slice::sort_by` / `slice::sort_unstable_by` on cold or small
//! slices avoids monomorphizing Rust's ~4–10 kB driftsort / ipnsort per
//! `(T, F)` pair into native and Wasm binaries.
//!
//! Dynamic comparator dispatch (`&mut dyn FnMut`) lets every sort over the
//! same element type `T` (e.g. `usize`, `u32`, `(u32, u32)`) share a single
//! compact codegen body across crates.

use std::cmp::Ordering;

/// Stable insertion sort (zero allocations). Best for small or nearly-sorted
/// slices (`N <= ~64`) or whenever stability on equal keys is required.
#[inline]
pub fn insertion_sort_by<T>(slice: &mut [T], mut cmp: impl FnMut(&T, &T) -> Ordering) {
    insertion_sort_lt(slice, &mut |a, b| cmp(a, b).is_lt());
}

/// Stable insertion sort driven by a strict `lt(a, b)` predicate.
#[inline(never)]
pub fn insertion_sort_lt<T>(slice: &mut [T], lt: &mut dyn FnMut(&T, &T) -> bool) {
    for i in 1..slice.len() {
        let mut j = i;
        while j > 0 && lt(&slice[j], &slice[j - 1]) {
            slice.swap(j - 1, j);
            j -= 1;
        }
    }
}

/// Unstable deterministic Ciura Shell sort (zero allocations, sub-quadratic
/// `O(N^1.25)` even on thousands of elements).
#[inline]
pub fn shell_sort_by<T>(slice: &mut [T], mut cmp: impl FnMut(&T, &T) -> Ordering) {
    shell_sort_lt(slice, &mut |a, b| cmp(a, b).is_lt());
}

/// Unstable deterministic Ciura Shell sort driven by a strict `lt(a, b)`
/// predicate.
#[inline(never)]
pub fn shell_sort_lt<T>(slice: &mut [T], lt: &mut dyn FnMut(&T, &T) -> bool) {
    // Extended Ciura gap sequence (sub-quadratic across arbitrary slice sizes).
    const GAPS: [usize; 13] = [44845, 19931, 8858, 3937, 1750, 701, 301, 132, 57, 23, 10, 4, 1];
    for gap in GAPS {
        if gap >= slice.len() {
            continue;
        }
        for i in gap..slice.len() {
            let mut j = i;
            while j >= gap && lt(&slice[j], &slice[j - gap]) {
                slice.swap(j, j - gap);
                j -= gap;
            }
        }
    }
}

/// Unstable deterministic Ciura Shell sort for `Ord` elements.
#[inline]
pub fn shell_sort<T: Ord>(slice: &mut [T]) {
    shell_sort_lt(slice, &mut |a, b| a < b);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn insertion_sort_is_stable_and_exact() {
        let mut empty: Vec<(u32, usize)> = Vec::new();
        insertion_sort_by(&mut empty, |a, b| a.0.cmp(&b.0));
        assert!(empty.is_empty());

        let mut one = vec![(7, 0)];
        insertion_sort_by(&mut one, |a, b| a.0.cmp(&b.0));
        assert_eq!(one, vec![(7, 0)]);

        let mut two = vec![(2, 0), (1, 1)];
        insertion_sort_by(&mut two, |a, b| a.0.cmp(&b.0));
        assert_eq!(two, vec![(1, 1), (2, 0)]);

        let mut two_tied = vec![(2, 0), (2, 1)];
        insertion_sort_by(&mut two_tied, |a, b| a.0.cmp(&b.0));
        assert_eq!(two_tied, vec![(2, 0), (2, 1)]);

        let mut items = vec![(2, 0), (1, 1), (2, 2), (0, 3), (1, 4), (2, 5)];
        insertion_sort_by(&mut items, |a, b| a.0.cmp(&b.0));
        assert_eq!(items, vec![(0, 3), (1, 1), (1, 4), (2, 0), (2, 2), (2, 5)]);
    }

    #[test]
    fn shell_sort_matches_std_sort_across_sizes() {
        let mut seed = 0x1234_5678_9abc_def0u64;
        for len in [0usize, 1, 2, 3, 7, 16, 64, 513] {
            let mut v: Vec<u32> = (0..len)
                .map(|_| {
                    seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                    (seed >> 32) as u32
                })
                .collect();
            let mut expected = v.clone();
            expected.sort_unstable();
            shell_sort(&mut v);
            assert_eq!(v, expected, "len={len}");
        }
    }
}
