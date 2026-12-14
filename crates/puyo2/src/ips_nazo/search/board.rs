//! Legal placements, landing cells and pruning for the last two moves.
//! `bottom` has one bit per column, at the next free row. A move mask
//! has one bit per entry of SETUP_POSITIONS, preserving traversal order.

use std::sync::OnceLock;

use crate::{BitField, Color, Hand, PuyoSet, SETUP_POSITIONS};

use super::chain::{ROW, VISIBLE, bits, colored, connections, triggers, vanished};

const HIGH: u128 = ROW * 0x6000;
const POSITIONS: usize = SETUP_POSITIONS.len();

// Only the distinction between <=10, 11, 12 and 13 affects reachability.
// Use the same placement rules as the general search to build the masks.
// Most short searches only encounter a few of the 4096 height patterns.
fn legal_mask(index: usize) -> u32 {
    static LEGAL: [OnceLock<u32>; 4096] = [const { OnceLock::new() }; 4096];
    *LEGAL[index].get_or_init(|| {
        let heights = std::array::from_fn(|x| 10 + ((index >> (2 * x)) & 3));
        if heights[2] >= 12 {
            return 0;
        }
        let empty = BitField::new();
        let mut mask = 0;
        for (i, pos) in SETUP_POSITIONS.iter().enumerate() {
            if empty
                .search_placement_for_pos_with_heights(&PuyoSet::default(), *pos, heights)
                .is_some()
            {
                mask |= 1 << i;
            }
        }
        mask
    })
}

fn position_mask(same: bool) -> u32 {
    if same {
        const { same_color_mask() }
    } else {
        (1 << SETUP_POSITIONS.len()) - 1
    }
}

const fn same_color_mask() -> u32 {
    let mut mask = 0;
    let mut i = 0;
    while i < SETUP_POSITIONS.len() {
        if SETUP_POSITIONS[i][1] <= 1 {
            mask |= 1 << i;
        }
        i += 1;
    }
    mask
}

fn legal_moves(bottom: u128, same: bool) -> u32 {
    // All moves fit until a column reaches row 12.
    if bottom & HIGH == 0 {
        return position_mask(same);
    }
    // The first open cell in rows 12, 13, 14 encodes height class 1, 2, 3.
    // Pack the six two-bit classes from 16-bit columns into the table index.
    let classes = ((bottom >> 12) & (ROW * 3)) | (((bottom >> 14) & ROW) * 3);
    let pairs = classes | (classes >> 14);
    let quads = pairs | (pairs >> 28);
    let index = ((quads | (quads >> 56)) & 0xfff) as usize;
    legal_mask(index) & position_mask(same)
}

// Test all eleven same-color placements together. For adjacent cells
// either can touch a pair, or each can touch a different neighbor.
fn same_color_firing(color: u128, bottom: u128) -> u32 {
    let cells = color & VISIBLE;
    let [one, two, three] = connections(cells);
    let open = bottom & VISIBLE;
    let adjacent = |shift: u32| two | (two >> shift) | (one & (one >> shift));
    let vertical = open & (three | (((three >> 1) | adjacent(1)) & (VISIBLE >> 1)));
    let single = open & three;
    let mut horizontal = single | (single >> 16) | (open & (open >> 16) & adjacent(16));

    // With a height difference of one, the two puyos can share a neighbor
    // in the higher column. With a difference of two they need both cells
    // below the higher landing. A longer bridge already fires on its own.
    horizontal |= open & (open >> 17) & (cells >> 16) & (two | (two >> 17));
    horizontal |= open & (open >> 15) & (cells << 1) & (two | (two >> 15));
    horizontal |= open & (open >> 18) & (cells >> 16) & (cells >> 17);
    horizontal |= open & (open >> 14) & (cells << 1) & (cells << 2);

    const SAME_MOVES: [[u32; 2]; 6] = {
        let mut masks = [[0; 2]; 6];
        let mut i = 0;
        while i < SETUP_POSITIONS.len() {
            let [x, dir] = SETUP_POSITIONS[i];
            if dir <= 1 {
                masks[x][dir] = 1 << i;
            }
            i += 1;
        }
        masks
    };
    let mut moves = 0;
    for (dir, mut hits) in [vertical, horizontal].into_iter().enumerate() {
        while hits != 0 {
            moves |= SAME_MOVES[hits.trailing_zeros() as usize / 16][dir];
            hits &= hits - 1;
        }
    }
    moves
}

const fn child_column(x: usize, dir: usize) -> usize {
    match dir {
        1 => x + 1,
        3 => x - 1,
        _ => x,
    }
}

// For each column, map its first and second open cells to moves that
// put the axis or child there. Only vertical pieces can occupy the latter.
const fn moves_by_cell(axis: bool) -> [[u32; 2]; 6] {
    let mut masks = [[0; 2]; 6];
    let mut i = 0;
    while i < SETUP_POSITIONS.len() {
        let [x, dir] = SETUP_POSITIONS[i];
        let (column, upper) = if axis {
            (x, dir == 2)
        } else {
            (child_column(x, dir), dir == 0)
        };
        masks[column][upper as usize] |= 1 << i;
        i += 1;
    }
    masks
}

fn firing_moves(cells: u128, bottom: u128, masks: &[[u32; 2]; 6]) -> u32 {
    let mut candidates = cells & (bottom | bottom << 1);
    let mut moves = 0;
    while candidates != 0 {
        let cell = candidates.trailing_zeros() as usize;
        moves |= masks[cell / 16][usize::from(bottom & (1 << cell) == 0)];
        candidates &= candidates - 1;
    }
    moves
}

// Align both halves of each placement with the first/second free cells.
// The child is clipped at row 13, including a horizontal split over a
// completely full column.
const LANDING: [[u128; 4]; SETUP_POSITIONS.len()] = {
    let mut cells = [[0; 4]; SETUP_POSITIONS.len()];
    let mut i = 0;
    while i < SETUP_POSITIONS.len() {
        let [x, dir] = SETUP_POSITIONS[i];
        let child = child_column(x, dir);
        cells[i][(dir == 2) as usize] = 0xffff << (16 * x);
        cells[i][2 + (dir == 0) as usize] = 0x3ffe << (16 * child);
        i += 1;
    }
    cells
};

#[inline]
fn landing(bottom: u128, index: usize) -> (u128, u128) {
    let [a, a2, b, b2] = LANDING[index];
    (
        bottom & a | (bottom << 1) & a2,
        bottom & b | (bottom << 1) & b2,
    )
}

// A move interferes with the landing of a later move exactly when they
// share a column. The mask includes both orientations of each placement.
const OVERLAP: [u32; POSITIONS] = {
    let axis = moves_by_cell(true);
    let child = moves_by_cell(false);
    let mut overlap = [0; POSITIONS];
    let mut x = 0;
    while x < 6 {
        let column = axis[x][0] | axis[x][1] | child[x][0] | child[x][1];
        let mut i = 0;
        while i < POSITIONS {
            if column & (1 << i) != 0 {
                overlap[i] |= column;
            }
            i += 1;
        }
        x += 1;
    }
    overlap
};

pub(super) fn positions(mut mask: u32) -> impl Iterator<Item = usize> {
    std::iter::from_fn(move || {
        if mask == 0 {
            return None;
        }
        let index = mask.trailing_zeros() as usize;
        mask &= mask - 1;
        Some(index)
    })
}

#[derive(Clone, Copy)]
pub(super) struct Triggers {
    axis: u128,
    child: u128,
}

impl Triggers {
    #[inline]
    fn new(pair: PuyoSet, cells: impl Fn(Color) -> u128) -> Self {
        Self {
            axis: triggers(cells(pair.axis)),
            child: triggers(cells(pair.child)),
        }
    }

    #[inline]
    fn firing(self, bottom: u128) -> u32 {
        const AXIS: [[u32; 2]; 6] = moves_by_cell(true);
        const CHILD: [[u32; 2]; 6] = moves_by_cell(false);
        firing_moves(self.axis, bottom, &AXIS) | firing_moves(self.child, bottom, &CHILD)
    }
}

#[inline]
fn firing_at(pair: PuyoSet, bottom: u128, cells: impl Fn(Color) -> u128) -> u32 {
    if pair.axis == pair.child {
        same_color_firing(cells(pair.axis), bottom)
    } else {
        Triggers::new(pair, cells).firing(bottom)
    }
}

// Each compact column is a run of ones starting at bit 1. Adding row 1
// yields the next open cell in every column at once.
#[inline]
fn open_cells(field: &BitField) -> u128 {
    bits(field.bits(Color::Empty).not()) + (ROW << 1)
}

pub(super) struct Moves<'a> {
    field: &'a BitField,
    pair: PuyoSet,
    bottom: u128,
    pub(super) legal: u32,
}

impl<'a> Moves<'a> {
    #[inline]
    pub(super) fn new(field: &'a BitField, pair: PuyoSet) -> Self {
        let bottom = open_cells(field);
        let legal = legal_moves(bottom, pair.axis == pair.child);
        Self {
            field,
            pair,
            bottom,
            legal,
        }
    }

    pub(super) fn colored_count(&self) -> usize {
        colored(self.field).popcount()
    }

    pub(super) fn can_reach(&self, remaining: usize, target: usize) -> bool {
        // Each link uses at least four colored pieces. No future move can
        // add more than two, even if none are lost above the ceiling.
        let colored = self.colored_count();
        (colored + 2 * remaining) / 4 >= target
    }

    // A color cannot move between columns. If it has to clear as one
    // group, every gap between its columns needs an incoming piece.
    pub(super) fn can_clear_all(&self, pairs: &[PuyoSet]) -> bool {
        self.field.colors().iter().all(|&color| {
            let cells = bits(self.field.bits(color));
            let n = cells.count_ones() as usize;
            if n == 0 || n >= 8 {
                return true;
            }
            let incoming = pairs
                .iter()
                .map(|pair| usize::from(pair.axis == color) + usize::from(pair.child == color))
                .sum::<usize>();
            let total = n + incoming;
            if total < 4 {
                return false;
            }
            if total >= 8 {
                return true;
            }
            // Carry from each non-empty column into that lane's top bit.
            let occupied = (cells + ROW * 0x7fff) & (ROW << 15);
            let span = 8 - occupied.leading_zeros() / 16 - occupied.trailing_zeros() / 16;
            (span - occupied.count_ones()) as usize <= incoming
        })
    }

    pub(super) fn unrestricted(&self, remaining: usize) -> bool {
        remaining <= 6 && self.bottom & (ROW * (0x7fff >> (2 * remaining))) == self.bottom
    }

    #[inline]
    pub(super) fn place(&self, index: usize) -> (BitField, Hand) {
        let position = SETUP_POSITIONS[index];
        let (a, b) = landing(self.bottom, index);
        let mut placed = *self.field;
        placed.add_pair(self.pair, a, b);
        (
            placed,
            Hand {
                puyo_set: self.pair,
                position,
            },
        )
    }

    #[inline]
    fn replies(&self, index: usize, next: PuyoSet) -> (u128, u32) {
        let (a, b) = landing(self.bottom, index);
        let bottom = self.bottom + a + b;
        (bottom, legal_moves(bottom, next.axis == next.child))
    }

    // For a fixed pair of moves, the total without clears depends only
    // on heights. A column of height <=8 stays in class <=10 after either
    // orientation, so there are just six cases per column.
    fn quiet_count(&self, next: PuyoSet, cache: &mut Vec<u16>) -> usize {
        const CLASS: [usize; 32] = {
            let mut table = [0; 32];
            let mut i = 0;
            while i < 5 {
                table[1 << i] = i + 1;
                i += 1;
            }
            table
        };
        if cache.is_empty() {
            cache.resize(6usize.pow(6), 0);
        }
        let key = (0..6).fold(0, |key, x| {
            key * 6 + CLASS[((self.bottom >> (16 * x + 10)) & 31) as usize]
        });
        if cache[key] == 0 {
            cache[key] = positions(self.legal)
                .map(|i| self.replies(i, next).1.count_ones() as u16)
                .sum();
        }
        cache[key] as usize
    }

    // Only a firing move can change the cached count. Once all columns
    // are below row 12 every reply is legal, even if the chain continues.
    pub(super) fn count_replies(&self, next: PuyoSet, fires: u32, cache: &mut Vec<u16>) -> usize {
        let mut count = self.quiet_count(next, cache);
        for i in positions(fires) {
            let (bottom, legal) = self.replies(i, next);
            if bottom & HIGH == 0 {
                continue;
            }
            count -= legal.count_ones() as usize;
            count += self.after_clear(i, bottom, next);
        }
        count
    }

    fn after_clear(&self, index: usize, mut bottom: u128, next: PuyoSet) -> usize {
        let (mut field, _) = self.place(index);
        while bottom & HIGH != 0 {
            let mask = vanished(&field);
            if mask.is_empty() {
                break;
            }
            field.drop_search_mask(mask);
            bottom = open_cells(&field);
        }
        legal_moves(bottom, next.axis == next.child).count_ones() as usize
    }

    pub(super) fn count_firing_replies(&self, next: PuyoSet, fires: u32) -> usize {
        let full = position_mask(next.axis == next.child).count_ones() as usize;
        if self.unrestricted(2) {
            return fires.count_ones() as usize * full;
        }
        positions(fires)
            .map(|i| {
                let (a, b) = landing(self.bottom, i);
                let bottom = self.bottom + a + b;
                if bottom & HIGH == 0 {
                    full
                } else {
                    self.after_clear(i, bottom, next)
                }
            })
            .sum()
    }

    // A non-clearing move involving neither of the next two colors changes
    // their landing cells, but leaves their trigger sets intact.
    pub(super) fn shared_triggers(&self, next: PuyoSet) -> Option<Triggers> {
        let colors = [self.pair.axis, self.pair.child];
        if next.axis == next.child || colors.contains(&next.axis) || colors.contains(&next.child) {
            return None;
        }
        Some(Triggers::new(next, |color| bits(self.field.bits(color))))
    }

    // A quiet move adds at most two bits to each of the next colors.
    // Only construct a new field for replies that actually need simulation.
    #[inline]
    pub(super) fn quiet_replies(
        &self,
        index: usize,
        next: PuyoSet,
        shared: Option<Triggers>,
    ) -> (u32, u32) {
        let (a, b) = landing(self.bottom, index);
        let bottom = self.bottom + a + b;
        let legal = legal_moves(bottom, next.axis == next.child);
        let fires = if let Some(t) = shared {
            t.firing(bottom)
        } else {
            firing_at(next, bottom, |color| {
                bits(self.field.bits(color))
                    | (if color == self.pair.axis { a } else { 0 })
                    | (if color == self.pair.child { b } else { 0 })
            })
        };
        (legal, fires & legal)
    }

    // For a quiet move A and a final move B in other columns, consider
    // B alone. Until A joins a clear it simply rides the top of its columns.
    // If the pieces just suffice, A cannot join any of B's existing clears:
    // that would spend more than four colored pieces in one link. A must
    // instead start another link when B's chain stops.
    pub(super) fn continuations(
        &self,
        next: PuyoSet,
        quiet: u32,
        target: usize,
        exact: bool,
        shared: Option<Triggers>,
    ) -> [u32; POSITIONS] {
        let mut allowed = [u32::MAX; POSITIONS];
        if target <= 1 || quiet == 0 {
            return allowed;
        }
        let last = Moves::new(self.field, next);
        let fires = match shared {
            Some(t) => t.firing(self.bottom) & last.legal,
            None => last.firing(),
        };
        for j in positions(fires) {
            let mut independent = quiet & !OVERLAP[j];
            if independent == 0 {
                continue;
            }
            let (mut field, _) = last.place(j);
            for link in 0..target {
                let mask = vanished(&field);
                // Keep A if it could join or start a group. With disjoint
                // colors A cannot affect the first link of B's chain.
                if mask.is_empty() || (!exact && (link != 0 || shared.is_none())) {
                    // A has already landed, so reachability no longer applies.
                    let hits = firing_at(self.pair, open_cells(&field), |c| bits(field.bits(c)));
                    independent &= !hits;
                }
                if mask.is_empty() || independent == 0 {
                    break;
                }
                if exact && mask.and(colored(&field)).popcount() > 4 {
                    break;
                }
                if link + 1 == target {
                    independent = 0;
                    break;
                }
                field.drop_search_mask(mask);
            }
            for i in positions(independent) {
                allowed[i] &= !(1 << j);
            }
        }
        allowed
    }

    pub(super) fn firing(&self) -> u32 {
        self.legal & firing_at(self.pair, self.bottom, |color| bits(self.field.bits(color)))
    }
}

pub(super) fn count_unrestricted(pairs: &[PuyoSet], expand: bool) -> usize {
    let mut count = 0;
    let mut paths = 1;
    for (i, pair) in pairs.iter().enumerate() {
        paths *= position_mask(pair.axis == pair.child).count_ones() as usize;
        if expand || i + 1 == pairs.len() {
            count += paths;
        }
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_single_group_must_bridge_all_empty_columns() {
        let red = PuyoSet {
            axis: Color::Red,
            child: Color::Red,
        };
        let field = BitField::from_mattulwan("a72ba4b");
        let moves = Moves::new(&field, red);
        assert!(!moves.can_clear_all(&[red]));
        assert!(moves.can_clear_all(&[red, red]));
        // With eight pieces, each side may clear as its own group.
        let field = BitField::from_mattulwan("a66ba4bba4b");
        assert!(Moves::new(&field, red).can_clear_all(&[red, red]));
    }

    #[test]
    fn same_color_firing_matches_split_landings_and_row_13() {
        // Vary three cells at the top of each stack, including the two
        // neighboring columns across the boundary of the two words.
        let pair = PuyoSet {
            axis: Color::Red,
            child: Color::Red,
        };
        for left in 8..=13 {
            for right in 8..=13 {
                for pattern in 0..4096 {
                    let mut field = BitField::new();
                    for (j, height) in [10, left, right, 12].into_iter().enumerate() {
                        for y in 1..=height {
                            let bit = 3 * j + height - y;
                            let red = height - y < 3 && pattern & (1 << bit) != 0;
                            field.set_color(if red { Color::Red } else { Color::Ojama }, j + 2, y);
                        }
                    }
                    if field.rensa_will_occur() {
                        continue;
                    }
                    let moves = Moves::new(&field, pair);
                    let fires = moves.firing();
                    for i in positions(moves.legal) {
                        let (placed, hand) = moves.place(i);
                        assert_eq!(
                            fires & (1 << i) != 0,
                            placed.rensa_will_occur(),
                            "{field} {hand:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn two_move_counts_and_pruning_agree_with_full_simulation() {
        use Color::{Blue, Green, Ojama, Red, Yellow};

        let mut seed = 43_u64;
        let mut next = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            seed >> 32
        };
        let pair = |axis, child| PuyoSet { axis, child };
        for (first, last) in [
            (pair(Red, Green), pair(Yellow, Blue)),
            (pair(Red, Green), pair(Red, Green)),
            (pair(Red, Green), pair(Green, Blue)),
            (pair(Red, Red), pair(Green, Blue)),
            (pair(Red, Red), pair(Blue, Blue)),
        ] {
            let mut skipped = 0;
            let mut cache = Vec::new();
            for _ in 0..300 {
                let mut field = BitField::new();
                for x in 0..6 {
                    for y in 1..=6 + next() as usize % 8 {
                        let color = [Red, Blue, Yellow, Green, Ojama][next() as usize % 5];
                        field.set_color(color, x, y);
                    }
                }
                field.simulate();
                let moves = Moves::new(&field, first);
                let fires = moves.firing();
                let shared = moves.shared_triggers(last);
                let exact = moves.colored_count().is_multiple_of(4);
                let target = if exact {
                    moves.colored_count() / 4 + 1
                } else {
                    2 + next() as usize % 4
                };
                let allowed =
                    moves.continuations(last, moves.legal & !fires, target, exact, shared);
                let mut total = 0;
                let mut after_clear = 0;
                for i in positions(moves.legal) {
                    let (mut placed, _) = moves.place(i);
                    let result = placed.simulate();
                    let replies = Moves::new(&placed, last);
                    total += replies.legal.count_ones() as usize;
                    if result.chains != 0 {
                        after_clear += replies.legal.count_ones() as usize;
                        continue;
                    }
                    let (bottom, legal) = moves.replies(i, last);
                    assert_eq!(legal, replies.legal);
                    assert_eq!(bottom, replies.bottom);
                    assert_eq!(
                        moves.quiet_replies(i, last, shared),
                        (legal, replies.firing())
                    );
                    for j in positions(legal & !allowed[i]) {
                        skipped += 1;
                        assert!(
                            replies.place(j).0.simulate().chains < target,
                            "{field} {i} {j}"
                        );
                    }
                }
                assert_eq!(
                    moves.count_replies(last, fires, &mut cache),
                    total,
                    "{field}"
                );
                assert_eq!(
                    moves.count_firing_replies(last, fires),
                    after_clear,
                    "{field}"
                );
            }
            assert!(skipped > 0);
        }
    }

    #[test]
    fn moves_and_landings_match_placement_near_the_ceiling() {
        let pair = PuyoSet {
            axis: Color::Red,
            child: Color::Green,
        };
        // Also exercise the maximum chigiri (empty column beside a full one).
        for mut index in 0..5usize.pow(6) {
            let heights: [usize; 6] = std::array::from_fn(|_| {
                let h = [0, 10, 11, 12, 13][index % 5];
                index /= 5;
                h
            });
            let mut field = BitField::new();
            for (x, h) in heights.iter().enumerate() {
                for y in 1..=*h {
                    field.set_color(Color::Ojama, x, y);
                }
            }
            let moves = Moves::new(&field, pair);
            for (i, pos) in SETUP_POSITIONS.into_iter().enumerate() {
                let placement = field.search_placement_for_pos(&pair, pos);
                let valid = heights[2] < 12 && placement.is_some();
                assert_eq!(moves.legal & (1 << i) != 0, valid, "{heights:?} {pos:?}");
                if valid {
                    let mut expected = field;
                    assert!(expected.place_puyo_with_placement(&placement.unwrap()));
                    let (actual, _) = moves.place(i);
                    assert_eq!(actual, expected, "{heights:?} {pos:?}");
                }
            }
        }
    }

    #[test]
    fn firing_moves_match_simulation_for_both_pair_types() {
        let mut field = BitField::new();
        let mut seed = 7_u64;
        for _ in 0..1000 {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            let pair = crate::ALL_PUYO_SETS[(seed >> 60) as usize];
            let moves = Moves::new(&field, pair);
            if moves.legal == 0 {
                field = BitField::new();
                continue;
            }
            let hits = moves.firing();
            for i in positions(moves.legal) {
                let (placed, hand) = moves.place(i);
                assert_eq!(
                    hits & (1 << i) != 0,
                    placed.rensa_will_occur(),
                    "{field} {hand:?}"
                );
            }
            let n = (seed >> 32) as usize % moves.legal.count_ones() as usize;
            let i = positions(moves.legal).nth(n).unwrap();
            field = moves.place(i).0;
            field.simulate();
        }
    }
}
