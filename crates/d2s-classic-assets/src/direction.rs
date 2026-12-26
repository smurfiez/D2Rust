//! Classic direction lookup tables.
//!
//! Evidence (read-only reference sources):
//!
//! * Actual current d2rs bundle files `d2rs/web/assets/itemArt-C93WoGHZ.js`
//!   (`Ws`, `bae`, `Rc`; verified present) and
//!   `d2rs/web/assets/itemArt--TgRdH_y.js` (`Rc`, `bae`), plus the original
//!   classic extraction worker
//!   `/Users/smurf/games/d2-survivors-web/extracted/desktop/dist/extract-worker.cjs`
//!   (`clockwise`/`cofDirection`), implement the same recursive interleave:
//!   `lut(8) = [4,0,5,1,6,2,7,3]`,
//!   `lut(n) = lut(n/2).flatMap((d, i) => [d, n/2 + i])` for `n` in
//!   `{16, 32, 64}`.
//! * `d2rs/.tools/d2rAI-toolkit/assetkit/formats/monster_sheet.py` documents
//!   the 8-direction file order: `0 down-left, 1 up-left, 2 up-right,
//!   3 down-right, 4 down, 5 left, 6 up, 7 right` and `CLOCKWISE_8`.
//!
//! A direction vector in screen coordinates (`+x` right, `+y` down) is first
//! turned into an angular bucket with the reference formula
//! `atan2(dy - dx/2, dy + dx/2) - PI/4`, then mapped through LUT8/LUT16 to the
//! sprite direction stored in classic sheets. The inverse table maps a sprite
//! direction back to the angular/COF order index used by gear `order` strings
//! (`bae`/`cofDirection`).

use std::f64::consts::PI;

/// 8-direction sheet table: angular bucket -> classic sprite direction.
pub const LUT8: [u8; 8] = [4, 0, 5, 1, 6, 2, 7, 3];

/// 16-direction sheet table: angular bucket -> classic sprite direction.
pub const LUT16: [u8; 16] = [4, 8, 0, 9, 5, 10, 1, 11, 6, 12, 2, 13, 7, 14, 3, 15];

/// Inverse of [`LUT8`]: classic sprite direction -> angular/COF order index.
pub const INVERSE_LUT8: [u8; 8] = [1, 3, 5, 7, 0, 2, 4, 6];

/// Inverse of [`LUT16`]: classic sprite direction -> angular/COF order index.
pub const INVERSE_LUT16: [u8; 16] = [2, 6, 10, 14, 0, 4, 8, 12, 1, 3, 5, 7, 9, 11, 13, 15];

/// Supported direction counts for classic sheet lookup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DirectionLut {
    Eight,
    Sixteen,
}

impl DirectionLut {
    /// Resolve a manifest `directions` value to its lookup table.
    pub fn from_directions(directions: u32) -> Option<Self> {
        match directions {
            8 => Some(Self::Eight),
            16 => Some(Self::Sixteen),
            _ => None,
        }
    }

    /// Number of directions represented by this table.
    pub const fn count(self) -> u32 {
        match self {
            Self::Eight => 8,
            Self::Sixteen => 16,
        }
    }

    /// Forward table: angular bucket -> classic sprite direction.
    pub const fn table(self) -> &'static [u8] {
        match self {
            Self::Eight => &LUT8,
            Self::Sixteen => &LUT16,
        }
    }

    /// Inverse table: classic sprite direction -> angular/COF order index.
    pub const fn inverse_table(self) -> &'static [u8] {
        match self {
            Self::Eight => &INVERSE_LUT8,
            Self::Sixteen => &INVERSE_LUT16,
        }
    }

    /// Map an angular bucket to the classic sprite direction, bounds checked.
    pub fn sprite_direction(self, angular_bucket: u32) -> Option<u8> {
        self.table()
            .get(usize::try_from(angular_bucket).ok()?)
            .copied()
    }

    /// Map a classic sprite direction to the COF/gear order index.
    pub fn order_index(self, sprite_direction: u32) -> Option<u8> {
        self.inverse_table()
            .get(usize::try_from(sprite_direction).ok()?)
            .copied()
    }

    /// Angular bucket for a screen-space facing vector (`+x` right, `+y` down),
    /// matching the reference `Rc` computation. Presentation-only math; never
    /// used by authoritative simulation.
    pub fn facing_bucket(self, dx: f64, dy: f64) -> u32 {
        let n = self.count();
        let mut angle = (dy - dx / 2.0).atan2(dy + dx / 2.0) - PI / 4.0;
        if angle < 0.0 {
            angle += 2.0 * PI;
        }
        let bucket = js_round(angle / (2.0 * PI / f64::from(n))) as i64;
        let n_i = i64::from(n);
        (bucket % n_i).rem_euclid(n_i) as u32
    }

    /// Classic sprite direction for a screen-space facing vector.
    ///
    /// `down = (0, 1)`, `right = (1, 0)`, `up = (0, -1)`, `left = (-1, 0)`
    /// under the screen's y-down coordinates.
    pub fn facing_direction(self, dx: f64, dy: f64) -> u8 {
        let bucket = self.facing_bucket(dx, dy);
        self.table()[bucket as usize]
    }
}

/// Recursive interleave construction from the extraction worker `clockwise`.
///
/// Supports 8, 16, 32 and 64 directions. The 8-entry base and the interleave
/// rule are the evidenced game table; this function lets tests (and future
/// 32/64 direction sheets) derive the same tables without transcription.
pub fn clockwise_direction_lut(directions: u32) -> Option<Vec<u8>> {
    match directions {
        8 => Some(LUT8.to_vec()),
        16 | 32 | 64 => {
            let half = clockwise_direction_lut(directions / 2)?;
            let mut out = Vec::with_capacity(directions as usize);
            for (index, value) in half.into_iter().enumerate() {
                out.push(value);
                out.push((directions / 2) as u8 + index as u8);
            }
            Some(out)
        }
        _ => None,
    }
}

fn js_round(value: f64) -> f64 {
    // JavaScript `Math.round` rounds halves toward +infinity; screen angles
    // are normalized non-negative before this call.
    (value + 0.5).floor()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lut_constants_match_reference_tables() {
        assert_eq!(LUT8, [4, 0, 5, 1, 6, 2, 7, 3]);
        assert_eq!(
            LUT16,
            [4, 8, 0, 9, 5, 10, 1, 11, 6, 12, 2, 13, 7, 14, 3, 15]
        );
        assert_eq!(INVERSE_LUT8, [1, 3, 5, 7, 0, 2, 4, 6]);
        assert_eq!(
            INVERSE_LUT16,
            [2, 6, 10, 14, 0, 4, 8, 12, 1, 3, 5, 7, 9, 11, 13, 15]
        );
    }

    #[test]
    fn cardinals_map_down_right_up_left_for_lut8_and_lut16() {
        for lut in [DirectionLut::Eight, DirectionLut::Sixteen] {
            assert_eq!(lut.facing_direction(0.0, 1.0), 4, "down {lut:?}");
            assert_eq!(lut.facing_direction(1.0, 0.0), 7, "right {lut:?}");
            assert_eq!(lut.facing_direction(0.0, -1.0), 6, "up {lut:?}");
            assert_eq!(lut.facing_direction(-1.0, 0.0), 5, "left {lut:?}");
        }
    }

    #[test]
    fn diagonals_match_clock_wise_direction_order() {
        let lut = DirectionLut::Eight;
        assert_eq!(lut.facing_direction(1.0, 1.0), 3, "down-right");
        assert_eq!(lut.facing_direction(-1.0, 1.0), 0, "down-left");
        assert_eq!(lut.facing_direction(-1.0, -1.0), 1, "up-left");
        assert_eq!(lut.facing_direction(1.0, -1.0), 2, "up-right");

        let lut = DirectionLut::Sixteen;
        assert_eq!(lut.facing_direction(1.0, 1.0), 15, "down-right");
        assert_eq!(lut.facing_direction(-1.0, 1.0), 8, "down-left");
        assert_eq!(lut.facing_direction(-1.0, -1.0), 11, "up-left");
        assert_eq!(lut.facing_direction(1.0, -1.0), 12, "up-right");
    }

    #[test]
    fn pascal_recursive_interleave_reproduces_luts() {
        // The study table is the recursive interleave ("Pascal-style" perfect
        // shuffle) of the 8-direction base; verify both directions and the
        // inverse mapping used for COF/gear order.
        assert_eq!(clockwise_direction_lut(8).unwrap(), LUT8.to_vec());
        assert_eq!(clockwise_direction_lut(16).unwrap(), LUT16.to_vec());
        assert_eq!(clockwise_direction_lut(4), None);

        for lut in [DirectionLut::Eight, DirectionLut::Sixteen] {
            let table = lut.table();
            let inverse = lut.inverse_table();
            assert_eq!(table.len(), lut.count() as usize);
            assert_eq!(inverse.len(), table.len());
            for (bucket, &sprite_dir) in table.iter().enumerate() {
                assert_eq!(
                    usize::from(inverse[usize::from(sprite_dir)]),
                    bucket,
                    "inverse LUT mismatch for {lut:?}"
                );
                assert_eq!(lut.sprite_direction(bucket as u32), Some(sprite_dir));
                assert_eq!(lut.order_index(u32::from(sprite_dir)), Some(bucket as u8));
            }
            assert_eq!(lut.sprite_direction(lut.count()), None);
            assert_eq!(lut.order_index(lut.count()), None);
        }
    }

    #[test]
    fn order_index_matches_gear_order_direction_remap() {
        // Game `BCe`/`bae`: order index = inverseLut[sprite direction].
        let lut = DirectionLut::Sixteen;
        assert_eq!(lut.order_index(4), Some(0)); // down is the first order slot
        assert_eq!(lut.order_index(5), Some(4));
        assert_eq!(lut.order_index(6), Some(8));
        assert_eq!(lut.order_index(7), Some(12));
        let lut = DirectionLut::Eight;
        assert_eq!(lut.order_index(4), Some(0));
        assert_eq!(lut.order_index(7), Some(6));
    }
}
