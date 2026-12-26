//! Pure renderer-local coordinate placement for the Classic 2D probe.
//!
//! Two coordinate spaces are kept deliberately distinct and never conflated:
//!
//! * **Logical world space** is the Classic right/down screen convention in
//!   logical pixels (for example `800x600` viewport, tile centers
//!   `(80 * (tx - ty), 40 * (tx + ty))`, actor foot points, source frame
//!   origins). Source `ground.ts` positions a default top-left anchored 160x80
//!   tile sprite at `(80*(tx-ty-1), 40*(tx+ty-1))`; its rendered center is
//!   that plus `(80,40)`, matching this formula. Direction/facing vectors also
//!   use this right/down space.
//! * **Bevy presentation space** is Y-up; [`logical_to_bevy_translation`] is
//!   the single inversion boundary (`bevy_x = logical_x`, `bevy_y = -logical_y`).
//!   An explicit [`ClassicCameraConfig`] eye selects the logical point mapped
//!   to the camera; camera and sprite transforms are both derived from it.
//!
//! Placement follows the evidenced classic sprite geometry:
//!
//! * Full grid cell: the visible center relative to the frame origin is
//!   `cell / 2 - origin` (origin is the frame's `originX`/`originY` anchor).
//! * Packed trimmed rect inside a full cell: the visible center is
//!   `trim + size / 2 - origin`.
//! * Tight composed gear image: the center is
//!   `bounds.offset + bounds.size / 2`; negative offsets (the golden
//!   Sorceress frame is `x=-40, y=-68`) are preserved and never clamped.
//!
//! A sprite transform is computed from the **actor foot point** plus that
//! visible-center offset, with the Bevy sprite anchor at its default center.
//! Nothing here uses Bevy entity IDs, `Time`, or any simulation state.

use std::cmp::Ordering;

use d2s_classic_assets::GearBounds;
use d2s_classic_assets::direction::DirectionLut;
use d2s_classic_assets::geometry::{FrameBox, URect};
use d2s_classic_assets::terrain::tile_center;

/// Logical viewport width in logical pixels.
pub const LOGICAL_VIEWPORT_WIDTH: u32 = 800;
/// Logical viewport height in logical pixels.
pub const LOGICAL_VIEWPORT_HEIGHT: u32 = 600;
/// Logical viewport width as float presentation projection units.
pub const LOGICAL_VIEWPORT_WIDTH_F32: f32 = 800.0;
/// Logical viewport height as float presentation projection units.
pub const LOGICAL_VIEWPORT_HEIGHT_F32: f32 = 600.0;

/// Constant depth for the bounded floor grid (behind all actor sprites).
pub const FLOOR_Z: f32 = -100.0;
/// Base depth for actor sprites at logical world y = 0.
pub const ACTOR_Z_BASE: f32 = 0.0;
/// Depth increase per logical world y pixel (positive y = down = foreground).
pub const DEPTH_Z_PER_WORLD_Y: f32 = 0.001;
/// Clamp applied to the linear actor depth delta so extreme coordinates remain
/// inside the 2D camera clip volume.
pub const MAX_ACTOR_DEPTH_DELTA: f32 = 50.0;

/// Typed placement/coordinate conversion failure.
#[derive(Debug, Clone, PartialEq)]
pub enum PlacementError {
    NonFinite { subject: &'static str },
    TileCenterOverflow { tx: i32, ty: i32 },
    InvalidFacing { reason: String },
}

impl std::fmt::Display for PlacementError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NonFinite { subject } => write!(f, "{subject} must be finite"),
            Self::TileCenterOverflow { tx, ty } => {
                write!(f, "tile center for ({tx}, {ty}) overflowed")
            }
            Self::InvalidFacing { reason } => write!(f, "invalid facing: {reason}"),
        }
    }
}

impl std::error::Error for PlacementError {}

/// Right/down logical world point in logical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct LogicalPoint {
    pub x: f32,
    pub y: f32,
}

impl LogicalPoint {
    pub const ORIGIN: Self = Self { x: 0.0, y: 0.0 };

    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    /// Checked component-wise addition of two offsets.
    pub fn checked_add(self, other: Self) -> Result<Self, PlacementError> {
        let x = self.x + other.x;
        let y = self.y + other.y;
        if !x.is_finite() || !y.is_finite() {
            return Err(PlacementError::NonFinite {
                subject: "logical point",
            });
        }
        Ok(Self { x, y })
    }
}

/// Bevy presentation point (Y-up) in logical/presentation pixels.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct BevyPoint {
    pub x: f32,
    pub y: f32,
}

impl BevyPoint {
    pub const ORIGIN: Self = Self { x: 0.0, y: 0.0 };

    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
}

/// Explicit camera eye in logical right/down space plus its Bevy z.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClassicCameraConfig {
    pub eye: LogicalPoint,
    pub eye_z: f32,
}

impl ClassicCameraConfig {
    /// Calibration eye: logical `(0, 0)` is the center of the 800x600 viewport.
    pub const fn classic_probe() -> Self {
        Self {
            eye: LogicalPoint::ORIGIN,
            eye_z: 0.0,
        }
    }

    /// Bevy `Transform::translation` placing the camera at the explicit eye.
    pub fn camera_bevy_translation(&self) -> Result<[f32; 3], PlacementError> {
        if !self.eye.x.is_finite() || !self.eye.y.is_finite() || !self.eye_z.is_finite() {
            return Err(PlacementError::NonFinite {
                subject: "camera eye",
            });
        }
        Ok([self.eye.x, -self.eye.y, self.eye_z])
    }

    /// Four logical viewport corners (right/down) seen by the camera at the
    /// fixed logical viewport size. Used by placement tests to prove coverage.
    pub fn logical_viewport_corners(&self) -> Result<[LogicalPoint; 4], PlacementError> {
        if !self.eye.x.is_finite() || !self.eye.y.is_finite() {
            return Err(PlacementError::NonFinite {
                subject: "camera eye",
            });
        }
        let half_w = LOGICAL_VIEWPORT_WIDTH_F32 / 2.0;
        let half_h = LOGICAL_VIEWPORT_HEIGHT_F32 / 2.0;
        Ok([
            LogicalPoint::new(self.eye.x - half_w, self.eye.y - half_h),
            LogicalPoint::new(self.eye.x + half_w, self.eye.y - half_h),
            LogicalPoint::new(self.eye.x + half_w, self.eye.y + half_h),
            LogicalPoint::new(self.eye.x - half_w, self.eye.y + half_h),
        ])
    }
}

/// The single logical right/down -> Bevy Y-up conversion boundary.
pub fn logical_to_bevy_point(point: LogicalPoint) -> Result<BevyPoint, PlacementError> {
    if !point.x.is_finite() || !point.y.is_finite() {
        return Err(PlacementError::NonFinite {
            subject: "logical point",
        });
    }
    Ok(BevyPoint::new(point.x, -point.y))
}

/// Bevy translation for a logical right/down point at presentation depth `z`.
pub fn logical_to_bevy_translation(
    point: LogicalPoint,
    z: f32,
) -> Result<[f32; 3], PlacementError> {
    if !z.is_finite() {
        return Err(PlacementError::NonFinite {
            subject: "sprite z",
        });
    }
    let bevy = logical_to_bevy_point(point)?;
    Ok([bevy.x, bevy.y, z])
}

/// Visible center of a full (untrimmed) grid frame relative to its frame origin,
/// in right/down logical pixels: `frame_box / 2 - origin`.
pub fn grid_frame_center(frame_box: FrameBox) -> Result<LogicalPoint, PlacementError> {
    let x = f64::from(frame_box.width) / 2.0 - f64::from(frame_box.origin_x);
    let y = f64::from(frame_box.height) / 2.0 - f64::from(frame_box.origin_y);
    finite_logical(x, y, "grid frame center")
}

/// Visible center of a trimmed packed frame relative to the full frame origin:
/// `trim.offset + trim.size / 2 - frame_box.origin`. The full frame box width
/// and height are intentionally not used for the center; only the trim offset
/// places the source rect inside the full cell.
pub fn packed_frame_center(
    trim: URect,
    frame_box: FrameBox,
) -> Result<LogicalPoint, PlacementError> {
    let x = f64::from(trim.x) + f64::from(trim.width) / 2.0 - f64::from(frame_box.origin_x);
    let y = f64::from(trim.y) + f64::from(trim.height) / 2.0 - f64::from(frame_box.origin_y);
    finite_logical(x, y, "packed frame center")
}

/// Visible center of a tight composed gear image relative to the actor foot
/// point: `bounds.offset + bounds.size / 2`. Negative offsets are preserved.
pub fn gear_frame_center(bounds: GearBounds) -> Result<LogicalPoint, PlacementError> {
    let x = f64::from(bounds.x) + f64::from(bounds.width) / 2.0;
    let y = f64::from(bounds.y) + f64::from(bounds.height) / 2.0;
    finite_logical(x, y, "gear frame center")
}

/// Bevy translation for a sprite whose visible center is `actor + center_offset`.
///
/// The Bevy sprite's own anchor stays at its default center; placement never
/// depends on an internal anchor or trim pivot.
pub fn sprite_bevy_translation(
    actor_foot: LogicalPoint,
    center_offset: LogicalPoint,
    z: f32,
) -> Result<[f32; 3], PlacementError> {
    let center = actor_foot.checked_add(center_offset)?;
    logical_to_bevy_translation(center, z)
}

/// Logical tile center `(80 * (tx - ty), 40 * (tx + ty))` shared with the
/// terrain manifest module's checked integer formula. The source `ground.ts`
/// places a default top-left anchored 160x80 sprite at
/// `(80*(tx-ty-1), 40*(tx+ty-1))`; adding half the texture gives this rendered
/// center, which is the Bevy default-centered anchor translation directly.
pub fn tile_center_logical(tx: i32, ty: i32) -> Result<LogicalPoint, PlacementError> {
    let (x, y) = tile_center(tx, ty).map_err(|_| PlacementError::TileCenterOverflow { tx, ty })?;
    Ok(LogicalPoint::new(x as f32, y as f32))
}

/// Deterministic depth sort key. Larger logical world y (further down the
/// screen) is foreground; ties break on the authored stable ordinal, never on
/// a Bevy entity id or insertion address.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClassicDepthKey {
    pub world_y: f32,
    pub stable_order: u32,
}

impl ClassicDepthKey {
    pub fn new(world_y: f32, stable_order: u32) -> Result<Self, PlacementError> {
        if !world_y.is_finite() {
            return Err(PlacementError::NonFinite {
                subject: "depth world_y",
            });
        }
        Ok(Self {
            world_y,
            stable_order,
        })
    }
}

impl Eq for ClassicDepthKey {}

impl Ord for ClassicDepthKey {
    fn cmp(&self, other: &Self) -> Ordering {
        self.world_y
            .total_cmp(&other.world_y)
            .then_with(|| self.stable_order.cmp(&other.stable_order))
    }
}

impl PartialOrd for ClassicDepthKey {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Presentation depth for an actor at logical world y. Higher world y gives a
/// higher Bevy z (foreground in the 2D scene).
pub fn actor_depth_z(world_y: f32) -> Result<f32, PlacementError> {
    if !world_y.is_finite() {
        return Err(PlacementError::NonFinite {
            subject: "actor depth world_y",
        });
    }
    let delta =
        (world_y * DEPTH_Z_PER_WORLD_Y).clamp(-MAX_ACTOR_DEPTH_DELTA, MAX_ACTOR_DEPTH_DELTA);
    Ok(ACTOR_Z_BASE + delta)
}

/// Classic facing result: sheet sprite direction plus COF/gear order index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClassicFacing {
    pub sprite_direction: u8,
    pub order_index: u8,
}

/// Map a logical right/down facing vector onto a classic sheet's direction LUT.
///
/// This is a semantic direction lookup (angular bucket -> sprite direction ->
/// order index); it is separate from sprite placement/Y inversion.
pub fn classic_facing(directions: u32, dx: f64, dy: f64) -> Result<ClassicFacing, PlacementError> {
    if !dx.is_finite() || !dy.is_finite() || (dx == 0.0 && dy == 0.0) {
        return Err(PlacementError::InvalidFacing {
            reason: format!("facing vector ({dx}, {dy}) must be finite and nonzero"),
        });
    }
    let lut =
        DirectionLut::from_directions(directions).ok_or_else(|| PlacementError::InvalidFacing {
            reason: format!("directions {directions} has no direction LUT"),
        })?;
    let sprite_direction = lut.facing_direction(dx, dy);
    let order_index = lut
        .order_index(u32::from(sprite_direction))
        .ok_or_else(|| PlacementError::InvalidFacing {
            reason: "sprite direction has no inverse LUT entry".to_string(),
        })?;
    Ok(ClassicFacing {
        sprite_direction,
        order_index,
    })
}

fn finite_logical(x: f64, y: f64, subject: &'static str) -> Result<LogicalPoint, PlacementError> {
    let (x, y) = (x as f32, y as f32);
    if !x.is_finite() || !y.is_finite() {
        return Err(PlacementError::NonFinite { subject });
    }
    Ok(LogicalPoint::new(x, y))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_approx(actual: f32, expected: f32) {
        assert!(
            (actual - expected).abs() < 1e-4,
            "expected {expected}, got {actual}"
        );
    }

    #[test]
    fn logical_to_bevy_inverts_y_and_camera_eye_is_explicit() {
        let camera = ClassicCameraConfig::classic_probe();
        assert_eq!(camera.camera_bevy_translation().unwrap(), [0.0, 0.0, 0.0]);
        let corners = camera.logical_viewport_corners().unwrap();
        assert_eq!((corners[0].x, corners[0].y), (-400.0, -300.0));
        assert_eq!((corners[1].x, corners[1].y), (400.0, -300.0));
        assert_eq!((corners[2].x, corners[2].y), (400.0, 300.0));
        assert_eq!((corners[3].x, corners[3].y), (-400.0, 300.0));

        let point = LogicalPoint::new(12.0, 34.0);
        let bevy = logical_to_bevy_point(point).unwrap();
        assert_eq!((bevy.x, bevy.y), (12.0, -34.0));
        assert_eq!(
            logical_to_bevy_translation(point, -5.0).unwrap(),
            [12.0, -34.0, -5.0]
        );

        let moved = ClassicCameraConfig {
            eye: LogicalPoint::new(100.0, 40.0),
            eye_z: 7.0,
        };
        assert_eq!(
            moved.camera_bevy_translation().unwrap(),
            [100.0, -40.0, 7.0]
        );
        assert!(logical_to_bevy_point(LogicalPoint::new(f32::NAN, 0.0)).is_err());
    }

    #[test]
    fn frame_centers_use_full_cell_trim_and_gear_bounds_without_clamping() {
        // Full grid frame: 88x91 cell, origin (44,84) -> (0, -38.5).
        let grid_box = FrameBox::new(88, 91, 44, 84).unwrap();
        let center = grid_frame_center(grid_box).unwrap();
        assert_approx(center.x, 0.0);
        assert_approx(center.y, -38.5);
        // Full grid frame never subtracts a trim rect.
        let source = d2s_classic_assets::geometry::SourceRef {
            page: 0,
            source: URect::new(0, 0, 88, 91),
            trim: URect::new(0, 0, 88, 91),
            frame_box: grid_box,
        };
        let full = grid_frame_center(source.frame_box).unwrap();
        assert_eq!(full, center);

        // Packed frame: Fallen1 NU d4 f0 cell 54x62 origin (27,57),
        // trim offset (9,6) size 34x55 -> (9+17-27, 6+27.5-57) = (-1, -23.5).
        let packed_box = FrameBox::new(54, 62, 27, 57).unwrap();
        let trim = URect::new(9, 6, 34, 55);
        let packed = packed_frame_center(trim, packed_box).unwrap();
        assert_approx(packed.x, -1.0);
        assert_approx(packed.y, -23.5);
        // A different trim offset moves the visible center; full box stays fixed.
        let other = packed_frame_center(URect::new(0, 0, 54, 62), packed_box).unwrap();
        assert_approx(other.x, 0.0);
        assert_approx(other.y, -26.0);

        // Gear golden tight image: bounds offset (-40,-68), size 54x72
        // -> center (-13, -32). Negative offsets are preserved exactly.
        let bounds = GearBounds {
            x: -40,
            y: -68,
            width: 54,
            height: 72,
        };
        let gear = gear_frame_center(bounds).unwrap();
        assert_eq!((gear.x, gear.y), (-13.0, -32.0));
        // Clamping to the frame cell (0,0) would have produced (27,36); prove
        // that negative gear bounds are preserved rather than denied.
        assert!(gear.x < 0.0 && gear.y < 0.0);

        // Actor foot at logical (0,0): the gear sprite center is (-13,-32)
        // in logical right/down, and (+ -13, +32) in Bevy Y-up.
        let translation =
            sprite_bevy_translation(LogicalPoint::ORIGIN, gear, ACTOR_Z_BASE).unwrap();
        assert_eq!(translation, [-13.0, 32.0, 0.0]);

        // Fallen1 foot at logical (140,40): center (139,16.5) -> Bevy (139,-16.5).
        let fallen_actor = LogicalPoint::new(140.0, 40.0);
        let fallen_translation = sprite_bevy_translation(fallen_actor, packed, 0.04).unwrap();
        assert_approx(fallen_translation[0], 139.0);
        assert_approx(fallen_translation[1], -16.5);
        assert_approx(fallen_translation[2], 0.04);
    }

    #[test]
    fn tile_centers_follow_evidenced_formula() {
        // Unshifted rendered center: reference top-left position plus (80,40).
        assert_eq!(
            tile_center_logical(0, 0).unwrap(),
            LogicalPoint::new(0.0, 0.0)
        );
        assert_eq!(
            tile_center_logical(1, 0).unwrap(),
            LogicalPoint::new(80.0, 40.0)
        );
        assert_eq!(
            tile_center_logical(0, 1).unwrap(),
            LogicalPoint::new(-80.0, 40.0)
        );
        assert_eq!(
            tile_center_logical(1, 1).unwrap(),
            LogicalPoint::new(0.0, 80.0)
        );
        assert_eq!(
            tile_center_logical(-1, 0).unwrap(),
            LogicalPoint::new(-80.0, -40.0)
        );
        assert_eq!(
            tile_center_logical(2, -1).unwrap(),
            LogicalPoint::new(240.0, 40.0)
        );
        assert_eq!(
            tile_center_logical(-2, 3).unwrap(),
            LogicalPoint::new(-400.0, 40.0)
        );
        // Centered Bevy translation for tile (0,0) sits at the camera eye.
        let origin = tile_center_logical(0, 0).unwrap();
        assert_eq!(
            logical_to_bevy_translation(origin, FLOOR_Z).unwrap(),
            [0.0, 0.0, FLOOR_Z]
        );
        assert!(tile_center_logical(i32::MAX, i32::MIN).is_err());
    }

    #[test]
    fn direction_lookup_is_separate_from_placement_projection() {
        for directions in [8u32, 16u32] {
            assert_eq!(
                classic_facing(directions, 0.0, 1.0)
                    .unwrap()
                    .sprite_direction,
                4
            );
            assert_eq!(
                classic_facing(directions, 1.0, 0.0)
                    .unwrap()
                    .sprite_direction,
                7
            );
            assert_eq!(
                classic_facing(directions, 0.0, -1.0)
                    .unwrap()
                    .sprite_direction,
                6
            );
            assert_eq!(
                classic_facing(directions, -1.0, 0.0)
                    .unwrap()
                    .sprite_direction,
                5
            );
        }
        let down16 = classic_facing(16, 0.0, 1.0).unwrap();
        assert_eq!(down16.sprite_direction, 4);
        assert_eq!(down16.order_index, 0);
        assert!(classic_facing(8, 0.0, 0.0).is_err());
        assert!(classic_facing(7, 0.0, 1.0).is_err());
        // Y inversion does not change direction semantics: down in logical
        // right/down is still sprite direction 4 even though Bevy y is -1.
        let point = LogicalPoint::new(0.0, 1.0);
        let bevy = logical_to_bevy_point(point).unwrap();
        assert_eq!(bevy.y, -1.0);
        assert_eq!(classic_facing(16, 0.0, 1.0).unwrap().sprite_direction, 4);
    }

    #[test]
    fn depth_orders_higher_world_y_in_front_with_stable_ties() {
        let back = actor_depth_z(0.0).unwrap();
        let front = actor_depth_z(40.0).unwrap();
        assert!(front > back);
        assert_eq!(back, ACTOR_Z_BASE);
        assert!(back > FLOOR_Z);
        assert!(actor_depth_z(f32::INFINITY).is_err());
        // Clamped extremes stay behind/within the camera clip range.
        let extreme = actor_depth_z(1_000_000.0).unwrap();
        assert!(extreme.is_finite());
        assert!(extreme - ACTOR_Z_BASE <= MAX_ACTOR_DEPTH_DELTA + 1e-3);

        let a = ClassicDepthKey::new(10.0, 1).unwrap();
        let b = ClassicDepthKey::new(10.0, 2).unwrap();
        let c = ClassicDepthKey::new(11.0, 0).unwrap();
        assert!(a < b);
        assert!(b < c);
        let mut keys = vec![c, b, a];
        keys.sort();
        assert_eq!(keys, vec![a, b, c]);
        assert!(ClassicDepthKey::new(f32::NAN, 0).is_err());
    }

    #[test]
    fn viewport_matches_logical_800_by_600_without_extra_bevy_dpi_math() {
        assert_eq!(LOGICAL_VIEWPORT_WIDTH, 800);
        assert_eq!(LOGICAL_VIEWPORT_HEIGHT, 600);
        assert_eq!(LOGICAL_VIEWPORT_WIDTH_F32, 800.0);
        assert_eq!(LOGICAL_VIEWPORT_HEIGHT_F32, 600.0);
    }
}
