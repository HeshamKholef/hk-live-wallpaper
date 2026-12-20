//! Deterministic, seedable shuffling with no immediate repeats.
//! Uses a tiny built-in xorshift64* generator — no `rand` dependency,
//! and the same seed always produces the same sequence (testable).

/// xorshift64* pseudo-random generator. Seed 0 is remapped to a fixed
/// non-zero constant (0 is a fixed point of xorshift).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XorShift64 {
    state: u64,
}

impl XorShift64 {
    pub fn new(seed: u64) -> Self {
        XorShift64 {
            state: if seed == 0 {
                0x9E37_79B9_7F4A_7C15
            } else {
                seed
            },
        }
    }

    /// Current raw state; persist this to resume the same sequence later.
    pub fn state(&self) -> u64 {
        self.state
    }

    pub fn next_u64(&mut self) -> u64 {
        let mut x = self.state;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.state = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// Uniform-ish value in `0..bound` (bound must be > 0). Uses the
    /// multiply-high trick to avoid modulo bias for practical bounds.
    pub fn next_usize(&mut self, bound: usize) -> usize {
        debug_assert!(bound > 0);
        ((self.next_u64() as u128 * bound as u128) >> 64) as usize
    }
}

/// Pick the next id at random from `ids`, never repeating `last` when
/// there is more than one candidate. `state` is the caller-owned RNG
/// seed state: pass the same `&mut u64` across calls to advance the
/// sequence. Returns `None` for an empty slice.
pub fn next_shuffled(ids: &[i64], last: Option<i64>, state: &mut u64) -> Option<i64> {
    if ids.is_empty() {
        return None;
    }
    if ids.len() == 1 {
        return Some(ids[0]);
    }
    let mut rng = XorShift64::new(*state);
    let pick = loop {
        let candidate = ids[rng.next_usize(ids.len())];
        if Some(candidate) != last {
            break candidate;
        }
    };
    *state = rng.state();
    Some(pick)
}

/// A shuffle bag: draws every id exactly once per cycle (a random
/// permutation), then refills. The first draw of a new cycle never
/// repeats the last draw of the previous one when `len > 1`, so the
/// wallpaper never visibly "stays the same" across a reshuffle.
#[derive(Debug, Clone)]
pub struct ShuffleBag {
    ids: Vec<i64>,
    bag: Vec<i64>,
    last: Option<i64>,
    rng: XorShift64,
}

impl ShuffleBag {
    pub fn new(ids: Vec<i64>, seed: u64) -> Self {
        let mut bag = ShuffleBag {
            ids,
            bag: Vec::new(),
            last: None,
            rng: XorShift64::new(seed),
        };
        bag.refill();
        bag
    }

    /// Replace the candidate set (e.g. playlist changed). Keeps the RNG
    /// sequence and the last-drawn id, so no-repeat still holds.
    pub fn set_ids(&mut self, ids: Vec<i64>) {
        self.ids = ids;
        self.refill();
    }

    pub fn last(&self) -> Option<i64> {
        self.last
    }

    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }

    pub fn len(&self) -> usize {
        self.ids.len()
    }

    fn refill(&mut self) {
        self.bag = self.ids.clone();
        // Fisher–Yates.
        for i in (1..self.bag.len()).rev() {
            let j = self.rng.next_usize(i + 1);
            self.bag.swap(i, j);
        }
        // Draws pop from the end; make sure the next draw (bag.last())
        // is not an immediate repeat of the previous cycle's last draw.
        if self.bag.len() > 1 {
            if let Some(last) = self.last {
                if self.bag.last() == Some(&last) {
                    let n = self.bag.len();
                    self.bag.swap(n - 1, 0);
                }
            }
        }
    }

    /// Draw the next id, or `None` if the bag has no candidates.
    /// (`Iterator::next` does the same thing.)
    pub fn draw(&mut self) -> Option<i64> {
        if self.ids.is_empty() {
            return None;
        }
        if self.bag.is_empty() {
            self.refill();
        }
        let pick = self.bag.pop()?;
        self.last = Some(pick);
        Some(pick)
    }
}

impl Iterator for ShuffleBag {
    type Item = i64;

    fn next(&mut self) -> Option<i64> {
        self.draw()
    }
}
