//! Exact DFS for IPS conditions that require a clear. The board must be
//! settled with fixed color encodings. Placement preserves those invariants
//! after resolving the entire chain at each intermediate move.

mod board;

use crate::{BitField, Color, Hand, IPSNazoCondition, PuyoSet, RensaResult};
use board::{Moves, Triggers, count_unrestricted, positions, simulate};

struct Search<'a, F> {
    min_chains: usize,
    condition: &'a IPSNazoCondition,
    expand: bool,
    hands: Vec<Hand>,
    on_match: F,
    matched: usize,
    cache: Vec<Vec<Entry>>,
}

#[derive(Clone, Copy, Default)]
struct Entry {
    matrix: [[u64; 2]; 3],
    count: usize,
}

// Bound the cache per search. It pays off where multiple prefixes can
// converge and each hit saves at least two levels of traversal.
fn empty_cache(played: usize, remaining: usize) -> Vec<Entry> {
    let size = match (played, remaining) {
        (2, 2..=6) => 1 << 12, // At most 22² prefixes.
        (3.., 2..=6) => 1 << 15,
        _ => 0,
    };
    vec![Entry::default(); size]
}

fn cache_index(m: &[[u64; 2]; 3], size: usize) -> usize {
    // Mix the planes before taking the high bits of a multiplicative hash.
    let key = m[0][0]
        ^ m[1][0].rotate_left(17)
        ^ m[2][0].rotate_left(37)
        ^ m[0][1].rotate_left(11)
        ^ m[1][1].rotate_left(29)
        ^ m[2][1].rotate_left(53);
    (key.wrapping_mul(0x9e3779b97f4a7c15) >> (64 - size.ilog2())) as usize
}

impl IPSNazoCondition {
    /// Search all legal placements in DFS order, preserving equivalent paths.
    /// With `expand`, count and report matches at every depth. Otherwise count
    /// and report only the final depth. The count includes unsuccessful paths.
    ///
    /// The callback receives the full path, field just after placing the
    /// last pair and the detailed simulation of that placement.
    ///
    /// Returns `None` without invoking the callback when the condition or
    /// field requires general search, or the sequence is empty.
    pub fn try_search_chains(
        &self,
        field: BitField,
        pairs: &[PuyoSet],
        expand: bool,
        on_match: impl FnMut(&[Hand], &BitField, &RensaResult),
    ) -> Option<usize> {
        let min_chains = match self.q0 {
            30..=33 if self.q2 > 0 => self.q2,
            2 if matches!(self.q1, 0 | 7) => 1,
            10..=13 if self.q2 > 0 => 1,
            40..=45 | 52 | 53 => 1,
            _ => return None,
        };
        if pairs.is_empty()
            || !field.has_fixed_palette()
            || pairs
                .iter()
                .any(|p| !field.colors().contains(&p.axis) || !field.colors().contains(&p.child))
            || field.rensa_will_occur()
        {
            return None;
        }
        let occupied = field.bits(Color::Empty).not();
        if field
            .create_heights()
            .into_iter()
            .enumerate()
            .any(|(x, h)| occupied.shifted_col_bits(x) != (2 << h) - 2)
        {
            return None;
        }
        let mut search = Search {
            condition: self,
            min_chains,
            expand,
            hands: Vec::with_capacity(pairs.len()),
            on_match,
            matched: 0,
            cache: (0..=pairs.len())
                .map(|n| empty_cache(pairs.len() - n, n))
                .collect(),
        };
        Some(search.visit(field, pairs))
    }
}

impl<F: FnMut(&[Hand], &BitField, &RensaResult)> Search<'_, F> {
    fn visit(&mut self, field: BitField, pairs: &[PuyoSet]) -> usize {
        let cache = &self.cache[pairs.len()];
        if cache.is_empty() {
            return self.children(field, pairs);
        }
        let m = field.matrix();
        let index = cache_index(m, cache.len());
        let entry = &cache[index];
        if entry.count != 0 && entry.matrix == *m {
            return entry.count;
        }
        let matched = self.matched;
        let count = self.children(field, pairs);
        // Never drop a solution with a different prefix. A hash collision is
        // just a miss because we compare the complete board at the same depth.
        if self.matched == matched {
            self.cache[pairs.len()][index] = Entry { matrix: *m, count };
        }
        count
    }

    fn children(&mut self, field: BitField, pairs: &[PuyoSet]) -> usize {
        let moves = Moves::new(&field, pairs[0]);
        let rest = &pairs[1..];
        if rest.is_empty() {
            return self.last(&moves, None);
        }
        if moves.legal == 0 {
            return 0;
        }

        // Even when there are too few pieces left we need the exact path
        // count. If no stack can reach row 12 before the last move, every
        // placement is legal regardless of intermediate clears.
        let possible = moves.can_reach(pairs.len(), self.min_chains);
        if !possible && moves.unrestricted(pairs.len()) {
            return count_unrestricted(pairs, self.expand);
        }

        let mut count = if self.expand {
            moves.legal.count_ones() as usize
        } else {
            0
        };
        let fires = moves.firing(None);
        let shared = match rest {
            [last] if possible => moves.shared_triggers(*last),
            _ => None,
        };

        for i in positions(moves.legal) {
            let (placed, hand) = moves.place(i);
            self.hands.push(hand);
            let clears = fires & (1 << i) != 0;
            let after = if clears {
                self.resolve(placed, false)
            } else {
                placed
            };
            count += match rest {
                [last] => self.last(
                    &Moves::new(&after, *last),
                    if clears { None } else { shared.as_ref() },
                ),
                _ => self.visit(after, rest),
            };
            self.hands.pop();
        }
        count
    }

    fn last(&mut self, moves: &Moves<'_>, shared: Option<&Triggers>) -> usize {
        // Count every legal move, but only simulate moves that start a chain.
        let count = moves.legal.count_ones() as usize;
        if count == 0 || !moves.can_reach(1, self.min_chains) {
            return count;
        }
        for i in positions(moves.firing(shared)) {
            let (before, hand) = moves.place(i);
            self.hands.push(hand);
            self.resolve(before, true);
            self.hands.pop();
        }
        count
    }

    fn resolve(&mut self, before: BitField, terminal: bool) -> BitField {
        let mut after = before;
        let chains = simulate(&mut after, if terminal { self.min_chains } else { 0 });
        if (self.expand || terminal)
            && chains >= self.min_chains
            && self
                .condition
                .matches_outcome(&before, chains, Some(&after))
        {
            self.matched += 1;
            let detail = before.clone_for_simulation().simulate_detail();
            debug_assert_eq!(detail.chains, chains);
            debug_assert_eq!(detail.bit_field, Some(after));
            (self.on_match)(&self.hands, &before, &detail);
        }
        after
    }
}
