//! Random sequences for the tests. The seeds are the same in every run, so what fails fails again;
//! the one that failed is printed, to be run alone.

use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};

/// Numbers that look random (SplitMix64: Steele, Lea and Flood, "Fast Splittable Pseudorandom
/// Number Generators", 2014).
pub(crate) struct Random(u64);

impl Random {
    pub(crate) fn seeded(seed: u64) -> Random {
        Random(seed)
    }

    pub(crate) fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// A number below `end`.
    pub(crate) fn below(&mut self, end: u64) -> u64 {
        ((u128::from(self.next()) * u128::from(end)) >> 64) as u64
    }

    /// A place in something `len` long.
    pub(crate) fn index(&mut self, len: usize) -> usize {
        self.below(len as u64) as usize
    }

    /// True once in `n` times.
    pub(crate) fn once_in(&mut self, n: u64) -> bool {
        self.below(n) == 0
    }
}

/// Runs a test with so many seeds, and says which one failed.
pub(crate) fn rounds(count: u64, mut test: impl FnMut(&mut Random)) {
    for seed in 0..count {
        let mut random = Random::seeded(seed);
        let run = catch_unwind(AssertUnwindSafe(|| test(&mut random)));
        if let Err(why) = run {
            println!("failed with seed {seed} of {count}");
            resume_unwind(why);
        }
    }
}
