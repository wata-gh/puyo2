use std::sync::LazyLock;

use crate::{BitField, Color, FieldBits, Hand, PuyoSet, SETUP_POSITIONS};

// Only the distinction between <=10, 11, 12 and 13 affects reachability.
// Use the same placement rules as the general search to build the masks.
static LEGAL: LazyLock<[u32; 4096]> = LazyLock::new(|| {
    let empty = BitField::new();
    std::array::from_fn(|index| {
        let heights = std::array::from_fn(|x| 10 + ((index >> (2 * x)) & 3));
        if heights[2] >= 12 {
            return 0;
        }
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
});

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

fn legal_moves(heights: [usize; 6], same: bool) -> u32 {
    let mut index = 0;
    for (x, h) in heights.into_iter().enumerate() {
        index |= h.saturating_sub(10) << (2 * x);
    }
    // A low field needs no lookup or table initialization.
    if index == 0 {
        return position_mask(same);
    }
    LEGAL[index] & position_mask(same)
}

// Packing both words makes columns 3 and 4 adjacent for the shifts below.
// The unused rows at each end of a column prevent vertical wraparound.
fn bits(mask: FieldBits) -> u128 {
    u128::from(mask.m[0]) | (u128::from(mask.m[1]) << 64)
}

fn neighbors(cells: u128) -> u128 {
    (cells << 1) | (cells >> 1) | (cells << 16) | (cells >> 16)
}

// On a settled field a single new puyo can join a triple, a pair and
// another neighbor, or at least three single neighbors. Neighbors of an
// empty cell cannot already belong to the same pair.
fn triggers(color: FieldBits) -> u128 {
    let cells = bits(color.mask_field12());
    let (up, down, left, right) = (cells << 1, cells >> 1, cells << 16, cells >> 16);
    let vertical = up | down;
    let horizontal = left | right;
    let two = (up & down) | (left & right) | (vertical & horizontal);
    let three = (up & down & horizontal) | (left & right & vertical);
    let pairs = cells & (vertical | horizontal);
    let centers = cells & two;
    let triples = centers | (cells & neighbors(centers));
    (neighbors(triples) | (two & neighbors(pairs)) | three)
        & bits(FieldBits::with_matrix([!0; 2]).mask_field12())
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
            (
                match dir {
                    1 => x + 1,
                    3 => x - 1,
                    _ => x,
                },
                dir == 0,
            )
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

fn landing(heights: &[usize; 6], [x, dir]: [usize; 2]) -> (u128, u128) {
    let bottom = |x: usize| 1u128 << (16 * x + heights[x] + 1);
    let a = bottom(x);
    let (axis, child) = match dir {
        0 => (a, a << 1),
        1 => (a, bottom(x + 1)),
        2 => (a << 1, a),
        3 => (a, bottom(x - 1)),
        _ => unreachable!(),
    };
    (
        axis,
        child & bits(FieldBits::with_matrix([!0; 2]).mask_field13()),
    )
}

/// A bit per entry of SETUP_POSITIONS, in the same order as the callback search.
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

pub(super) struct Moves<'a> {
    field: &'a BitField,
    pair: PuyoSet,
    heights: [usize; 6],
    pub(super) legal: u32,
}

impl<'a> Moves<'a> {
    pub(super) fn new(field: &'a BitField, pair: PuyoSet) -> Self {
        let heights = field.create_heights();
        let legal = legal_moves(heights, pair.axis == pair.child);
        Self {
            field,
            pair,
            heights,
            legal,
        }
    }

    pub(super) fn can_reach(&self, remaining: usize, target: usize) -> bool {
        // Each link uses at least four colored pieces. No future move can
        // add more than two, even if none are lost above the ceiling.
        let colored = FieldBits::with_matrix(self.field.matrix()[2]).popcount();
        (colored + 2 * remaining) / 4 >= target
    }

    pub(super) fn unrestricted(&self, remaining: usize) -> bool {
        self.heights.iter().all(|&h| h + 2 * (remaining - 1) <= 11)
    }

    pub(super) fn place(&self, index: usize) -> (BitField, Hand) {
        let position = SETUP_POSITIONS[index];
        let (a, b) = landing(&self.heights, position);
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

    fn triggers(&self, pair: PuyoSet) -> Triggers {
        Triggers {
            axis: triggers(self.field.bits(pair.axis)),
            child: triggers(self.field.bits(pair.child)),
        }
    }

    // A non-clearing move involving neither of the next two colors changes
    // their landing cells, but leaves their trigger sets intact.
    pub(super) fn shared_triggers(&self, next: PuyoSet) -> Option<Triggers> {
        let colors = [self.pair.axis, self.pair.child];
        if next.axis == next.child || colors.contains(&next.axis) || colors.contains(&next.child) {
            return None;
        }
        Some(self.triggers(next))
    }

    pub(super) fn firing(&self, shared: Option<&Triggers>) -> u32 {
        if self.pair.axis == self.pair.child {
            // Two new puyos of the same color can join one another.
            let color = bits(self.field.bits(self.pair.axis));
            let mut hits = 0;
            for i in positions(self.legal) {
                let (a, b) = landing(&self.heights, SETUP_POSITIONS[i]);
                let cells = color | a | b;
                if FieldBits::with_matrix([cells as u64, (cells >> 64) as u64])
                    .mask_field12()
                    .has_vanishing_bits()
                {
                    hits |= 1 << i;
                }
            }
            return hits;
        }

        const AXIS: [[u32; 2]; 6] = moves_by_cell(true);
        const CHILD: [[u32; 2]; 6] = moves_by_cell(false);
        let hits = shared.copied().unwrap_or_else(|| self.triggers(self.pair));
        // Each compact column is a run of ones starting at bit 1. Adding the
        // bottom row yields one bit at the next empty cell in each column.
        let bottom = bits(self.field.bits(Color::Empty).not()) + 0x0002_0002_0002_0002_0002_0002;
        self.legal
            & (firing_moves(hits.axis, bottom, &AXIS) | firing_moves(hits.child, bottom, &CHILD))
    }
}

// Build equal-color edges for all four encodings at once. Plane 2 marks
// colored pieces. The two low planes distinguish their colors.
fn vanished(field: &BitField) -> FieldBits {
    let [p0, p1, p2] = field
        .matrix()
        .map(|word| bits(FieldBits::with_matrix(word)));
    let visible = p2 & bits(FieldBits::with_matrix([!0; 2]).mask_field12());
    let equal =
        |shift: u32| visible & (visible << shift) & !((p0 ^ (p0 << shift)) | (p1 ^ (p1 << shift)));
    let up = equal(1);
    let down = up >> 1;
    let right = equal(16);
    let left = right >> 16;

    // A component of size >=4 has a branch point or an edge between
    // two cells of degree >=2. Include both ends, then their neighbors.
    let two = (up & down) | (right & left) | ((up | down) & (right | left));
    let three = (up & down & (right | left)) | (right & left & (up | down));
    let v = two & (two << 1) & up;
    let h = two & (two << 16) & right;
    let centers = three | v | (v >> 1) | h | (h >> 16);
    if centers == 0 {
        return FieldBits::new();
    }
    let group = centers
        | ((centers << 1) & up)
        | ((centers >> 1) & down)
        | ((centers << 16) & right)
        | ((centers >> 16) & left);
    let garbage = p0 & !(p1 | p2) & neighbors(group);
    let mask = group | garbage;
    FieldBits::with_matrix([mask as u64, (mask >> 64) as u64])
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

pub(super) fn simulate(field: &mut BitField, terminal_target: usize) -> usize {
    let mut chains = 0;
    loop {
        let mask = vanished(field);
        if mask.is_empty() {
            return chains;
        }
        chains += 1;
        // Only the last move may stop without a settled field. Another
        // link needs something to fall, and four colored pieces per link.
        if chains < terminal_target {
            let erased = bits(mask);
            let occupied = bits(field.bits(Color::Empty).not());
            let remaining = bits(FieldBits::with_matrix(field.matrix()[2])) & !erased;
            if (erased << 1) & occupied & !erased == 0
                || (remaining.count_ones() as usize) / 4 < terminal_target - chains
            {
                return chains;
            }
        }
        field.drop_vanished(mask);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simultaneous_groups_match_the_per_color_simulation() {
        let mut seed = 0xaf8e_17b2_321b_590b_u64;
        let mut random = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            seed
        };
        for _ in 0..10_000 {
            let mut matrix = [[0; 2]; 3];
            for plane in &mut matrix {
                *plane = FieldBits::with_matrix([random(), random()])
                    .mask_field13()
                    .m;
            }
            let field = BitField::with_matrix(matrix);
            assert_eq!(vanished(&field), field.find_vanishing_bits(), "{field}");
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
            let hits = moves.firing(None);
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

    #[test]
    fn single_puyo_triggers_agree_with_full_vanish_check() {
        // All stable 4x4 patterns across the word boundary and against row 13.
        for pattern in 0..=u16::MAX {
            let mut color = FieldBits::new();
            for i in 0..16 {
                if pattern & (1 << i) != 0 {
                    color.set_onebit(2 + i % 4, 9 + i / 4);
                }
            }
            if color.has_vanishing_bits() {
                continue;
            }
            let mask = triggers(color);
            for x in 1..6 {
                for y in 8..=13 {
                    if color.onebit(x, y) != 0 {
                        continue;
                    }
                    let mut placed = color;
                    placed.set_onebit(x, y);
                    assert_eq!(
                        mask & (1 << (x * 16 + y)) != 0,
                        placed.mask_field12().has_vanishing_bits(),
                        "{color} ({x}, {y})"
                    );
                }
            }
        }
    }
}
