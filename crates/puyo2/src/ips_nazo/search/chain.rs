//! Masks for connected groups and chain simulation on settled boards.
//! A 16-bit SIMD lane holds one column. Colored pieces on row 13 can
//! fall but do not participate in groups until they reach row 12.

use wide::{bytemuck::cast, u16x8};

use crate::{BitField, Color, FieldBits};

pub(super) const ROW: u128 = 0x0001_0001_0001_0001_0001_0001;
pub(super) const VISIBLE: u128 = ROW * 0x1ffe;

#[inline]
pub(super) fn colored(field: &BitField) -> FieldBits {
    FieldBits::with_matrix(field.matrix()[2])
}

// One SIMD lane per column. On big-endian targets the lanes of each
// 64-bit word are in reverse order. The same permutation undoes the cast.
#[inline]
fn column_order(v: u16x8) -> u16x8 {
    if cfg!(target_endian = "little") {
        v
    } else {
        v.shuffle(u16x8::from_array([3, 2, 1, 0, 7, 6, 5, 4]))
    }
}

#[inline]
fn shift_left(v: u16x8) -> u16x8 {
    let [_, b, c, d, e, f, g, h] = v.to_array();
    u16x8::from_array([b, c, d, e, f, g, h, 0])
}

#[inline]
fn shift_right(v: u16x8) -> u16x8 {
    let [a, b, c, d, e, f, g, _] = v.to_array();
    u16x8::from_array([0, a, b, c, d, e, f, g])
}

// Packing both words makes columns 3 and 4 adjacent for the shifts below.
// The unused rows at each end of a column prevent vertical wraparound.
pub(super) fn bits(mask: FieldBits) -> u128 {
    u128::from(mask.m[0]) | (u128::from(mask.m[1]) << 64)
}

fn neighbors(cells: u16x8) -> u16x8 {
    (cells << 1u32) | (cells >> 1u32) | shift_left(cells) | shift_right(cells)
}

// Empty cells that connect to at least one, two or three existing puyos.
// A new puyo can join a triple, a pair and another neighbor, or three
// single neighbors. Two neighbors cannot belong to the same pair.
#[inline]
pub(super) fn connections(cells: u128) -> [u128; 3] {
    let cells = column_order(cast([cells as u64, (cells >> 64) as u64]));
    let (up, down, left, right) = (
        cells << 1u32,
        cells >> 1u32,
        shift_left(cells),
        shift_right(cells),
    );
    let vertical = up | down;
    let horizontal = left | right;
    let two = (up & down) | (left & right) | (vertical & horizontal);
    let three = (up & down & horizontal) | (left & right & vertical);
    let pairs = cells & (vertical | horizontal);
    let centers = cells & two;
    let triples = centers | (cells & neighbors(centers));
    let pair_neighbors = neighbors(pairs);
    [
        vertical | horizontal,
        two | pair_neighbors,
        neighbors(triples) | (two & pair_neighbors) | three,
    ]
    .map(|v| bits(FieldBits::with_matrix(cast(column_order(v)))))
}

pub(super) fn triggers(color: u128) -> u128 {
    connections(color & VISIBLE)[2] & VISIBLE
}

// Build equal-color edges for all four encodings at once. Plane 2 marks
// colored pieces. The two low planes distinguish their colors.
#[inline]
pub(super) fn vanished(field: &BitField) -> FieldBits {
    let [p0, p1, p2] = field.matrix().map(|p| column_order(cast(p)));
    let visible = p2 & u16x8::splat(0x1ffe);
    let up = visible & (visible << 1u32) & !((p0 ^ (p0 << 1u32)) | (p1 ^ (p1 << 1u32)));
    let down = up >> 1u32;
    let right = visible & shift_right(visible) & !((p0 ^ shift_right(p0)) | (p1 ^ shift_right(p1)));
    let left = shift_left(right);

    // A component of size >=4 has a branch point or an edge between
    // two cells of degree >=2. Include both ends, then their neighbors.
    let two = (up & down) | (right & left) | ((up | down) & (right | left));
    let three = (up & down & (right | left)) | (right & left & (up | down));
    let v = two & (two << 1u32) & up;
    let h = two & shift_right(two) & right;
    let centers = three | v | (v >> 1u32) | h | shift_left(h);
    if centers == u16x8::ZERO {
        return FieldBits::new();
    }
    let group = centers
        | ((centers << 1u32) & up)
        | ((centers >> 1u32) & down)
        | (shift_right(centers) & right)
        | (shift_left(centers) & left);
    let garbage = p0 & !(p1 | p2) & neighbors(group);
    FieldBits::with_matrix(cast(column_order(group | garbage)))
}

// Always settle intermediate boards. A zero return also rejects chains
// which fell short of a necessary simultaneous-erasure bound.
pub(super) fn simulate(
    field: &mut BitField,
    terminal_target: usize,
    min_simultaneous: usize,
) -> usize {
    let mut chains = 0;
    let mut possible = min_simultaneous == 0;
    loop {
        let mask = vanished(field);
        if mask.is_empty() {
            return if possible { chains } else { 0 };
        }
        chains += 1;
        let erased = bits(mask);
        if !possible && mask.popcount() >= min_simultaneous {
            possible = true;
        }
        // Only the last move may stop without a settled field. Another
        // link needs something to fall, and four colored pieces per link.
        if chains < terminal_target {
            let occupied = bits(field.bits(Color::Empty).not());
            let remaining = bits(colored(field)) & !erased;
            if (erased << 1) & occupied & !erased == 0
                || (remaining.count_ones() as usize) / 4 < terminal_target - chains
            {
                return chains;
            }
        }
        field.drop_search_mask(mask);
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
            let mask = vanished(&field);
            assert_eq!(mask, field.find_vanishing_bits(), "{field}");
            let mut reference = field;
            let mut actual = field;
            reference.drop_vanished(mask);
            actual.drop_search_mask(mask);
            assert_eq!(actual, reference, "{field}");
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
            let mask = triggers(bits(color));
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
