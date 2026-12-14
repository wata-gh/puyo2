//! Exact DFS for IPS conditions that require a clear. The board must be
//! settled with fixed color encodings. Placement preserves those invariants
//! after resolving the entire chain at each intermediate move.

mod board;
mod chain;

use crate::{BitField, Color, Hand, IPSNazoCondition, PuyoSet, RensaResult};
use board::{Moves, count_unrestricted, positions};
use chain::{colored, simulate};

struct Search<'a, F> {
    min_chains: usize,
    min_simultaneous: usize,
    require_all_colors: bool,
    condition: &'a IPSNazoCondition,
    expand: bool,
    hands: Vec<Hand>,
    on_match: F,
    matched: usize,
    cache: Vec<Vec<Entry>>,
    reply_counts: Vec<u16>,
}

#[derive(Clone, Copy, Default)]
struct Entry {
    matrix: [[u64; 2]; 3],
    count: usize,
}

// Bound the cache per search. It pays off where multiple prefixes can
// converge and each hit saves at least two levels of traversal.
fn empty_cache(played: &[PuyoSet], remaining: usize) -> Vec<Entry> {
    if played.len() < 2 || !(2..=6).contains(&remaining) {
        return Vec::new();
    }
    // Short prefixes, in particular same-color pairs, need fewer slots.
    let prefixes = count_unrestricted(&played[..played.len().min(4)], false);
    let size = (2 * prefixes).next_power_of_two().min(1 << 15);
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
            2 => {
                // The axis always lands, even if the child is lost above
                // row 13. Other colors may already be clear on a quiet move.
                if !matches!(self.q1, 0 | 7)
                    && pairs
                        .iter()
                        .any(|p| super::color_to_ips_nazo_index(p.axis) != Some(self.q1))
                {
                    return None;
                }
                1
            }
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
            // With exactly four pieces per link even losing a single
            // child or clearing a group early makes the target impossible.
            require_all_colors: matches!((self.q0, self.q1), (2 | 32 | 33, 0 | 7))
                || colored(&field).popcount() + 2 * pairs.len() == min_chains.saturating_mul(4),
            // Count all erased cells (including garbage) as a cheap upper
            // bound before asking the full judge for colors and groups.
            min_simultaneous: match self.q0 {
                40 | 41 | 44 | 45 => self.q2.saturating_mul(4),
                42 | 43 | 52 | 53 => self.q2,
                _ => 0,
            },
            expand,
            hands: Vec::with_capacity(pairs.len()),
            on_match,
            matched: 0,
            reply_counts: Vec::new(),
            cache: (0..=pairs.len())
                .map(|n| empty_cache(&pairs[..pairs.len() - n], n))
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
            return self.last(&moves);
        }
        if moves.legal == 0 {
            return 0;
        }

        // Even when there are too few pieces left we need the exact path
        // count. If no stack can reach row 12 before the last move, every
        // placement is legal regardless of intermediate clears.
        let possible = moves.can_reach(pairs.len(), self.min_chains)
            && (!self.require_all_colors || moves.can_clear_all(pairs));
        if !possible && moves.unrestricted(pairs.len()) {
            return count_unrestricted(pairs, self.expand);
        }

        let mut count = if self.expand {
            moves.legal.count_ones() as usize
        } else {
            0
        };
        let fires = moves.firing();
        if let [last] = rest {
            if !possible {
                return count + moves.count_replies(*last, fires, &mut self.reply_counts);
            }
            return count + self.last_two(&moves, *last, fires);
        }
        for i in positions(moves.legal) {
            let (placed, hand) = moves.place(i);
            let after = if fires & (1 << i) != 0 {
                self.resolve(&placed, hand, false)
            } else {
                placed
            };
            self.hands.push(hand);
            count += self.visit(after, rest);
            self.hands.pop();
        }
        count
    }

    fn last_two(&mut self, moves: &Moves<'_>, last: PuyoSet, fires: u32) -> usize {
        let required = 4 * self.min_chains;
        let colored = moves.colored_count();
        let exact = colored + 4 == required;
        let shared = moves.shared_triggers(last);
        let quiet = moves.legal & !fires;
        let allowed = moves.continuations(last, quiet, self.min_chains, exact, shared);
        // A clear here spends at least four pieces. If even this move
        // cannot reach the target, only quiet moves can lead to a solution.
        let (mut count, search) = if colored + 2 < required {
            (moves.count_firing_replies(last, fires), quiet)
        } else {
            (0, moves.legal)
        };
        for i in positions(search) {
            if fires & (1 << i) != 0 {
                let (placed, hand) = moves.place(i);
                let after = self.resolve(&placed, hand, false);
                self.hands.push(hand);
                count += self.last(&Moves::new(&after, last));
                self.hands.pop();
            } else {
                let (legal, firing) = moves.quiet_replies(i, last, shared);
                count += legal.count_ones() as usize;
                let candidates = firing & allowed[i];
                if candidates != 0 {
                    let (placed, hand) = moves.place(i);
                    self.hands.push(hand);
                    self.finish(&Moves::new(&placed, last), candidates);
                    self.hands.pop();
                }
            }
        }
        count
    }

    fn last(&mut self, moves: &Moves<'_>) -> usize {
        // Count every legal move, but only simulate moves that start a chain.
        let count = moves.legal.count_ones() as usize;
        if count == 0 || !moves.can_reach(1, self.min_chains) {
            return count;
        }
        self.finish(moves, moves.firing());
        count
    }

    fn finish(&mut self, moves: &Moves<'_>, candidates: u32) {
        for i in positions(candidates) {
            let (before, hand) = moves.place(i);
            self.resolve(&before, hand, true);
        }
    }

    fn resolve(&mut self, before: &BitField, hand: Hand, terminal: bool) -> BitField {
        let mut after = *before;
        let chains = simulate(
            &mut after,
            if terminal { self.min_chains } else { 0 },
            self.min_simultaneous,
        );
        if !(self.expand || terminal) || chains < self.min_chains {
            return after;
        }
        let matched = match (self.condition.q0, self.condition.q1) {
            (2, 0) => colored(&after).is_empty() && after.bits(Color::Ojama).is_empty(),
            (2, 7) => colored(&after).is_empty(),
            (2, _) => after.bits(hand.puyo_set.axis).is_empty(),
            _ => self.condition.matches_outcome(before, chains, Some(&after)),
        };
        if matched {
            self.matched += 1;
            let detail = before.clone_for_simulation().simulate_detail();
            debug_assert_eq!(detail.chains, chains);
            debug_assert_eq!(detail.bit_field, Some(after));
            self.hands.push(hand);
            (self.on_match)(&self.hands, before, &detail);
            self.hands.pop();
        }
        after
    }
}
