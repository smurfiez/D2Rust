//! Renderer-independent preparation of the source 48x48 icon box.
//!
//! This module performs no rasterization. It preserves the decoded source
//! page and returns image-down integer crop/destination rectangles, a sampling
//! mode and (for the large item) a clamped, pixel-center bilinear kernel. A
//! renderer can apply those instructions without guessing a resize algorithm.

use crate::geometry::URect;

/// Source skill-icon and shared-item box size in logical pixels.
pub const NORMAL_CARD_ICON_BOX_SIZE: u32 = 48;

/// Filtering behavior established by the Classic UI source.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NormalCardSampling {
    /// `.skill-icon { image-rendering: pixelated }`, also used by skill frames
    /// and native-size small item art.
    Nearest,
    /// `.item-icon.large { image-rendering: auto; background-size: contain }`.
    ///
    /// This requests ordinary smooth bilinear filtering, not a cubic/offline
    /// resize. RGB and alpha remain un-premultiplied in the source buffer.
    Bilinear,
}

/// Source-established fit rule within one 48x48 destination box.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NormalCardFit {
    /// One unscaled 48x48 frame selected from the ten-column Sorceress grid.
    SkillFrame,
    /// An unscaled small inventory picture centered in the 48x48 box.
    NativeItemCentered,
    /// A 56x56 large inventory picture contained in the 48x48 box.
    LargeItemContain,
}

/// Exact presentation-only source-to-destination ratio.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NormalCardScale {
    /// Destination pixels have the same extent as source pixels.
    Native,
    /// `numerator / denominator`; for the 56-to-48 large-item rule this is 6/7.
    Contain { numerator: u32, denominator: u32 },
}

/// A rational interpolation weight, avoiding NaN and float-rounding policy in
/// this asset foundation. `numerator / denominator` is in `[0, 1]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NormalCardFraction {
    pub numerator: u64,
    pub denominator: u64,
}

/// Four clamped source texels and rational x/y weights for smooth filtering.
///
/// Coordinates address the full decoded page. Apply `x_weight` between left
/// and right and `y_weight` between top and bottom. Border texels repeat when
/// necessary; no RGBA border pixels are added. A renderer should interpolate
/// the source's straight RGBA channels (including alpha), preserving zero
/// alpha instead of manufacturing an opaque matte.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NormalCardBilinearKernel {
    pub left: u32,
    pub right: u32,
    pub top: u32,
    pub bottom: u32,
    pub x_weight: NormalCardFraction,
    pub y_weight: NormalCardFraction,
}

/// Complete source/destination preparation for one 48x48 icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NormalCardLayout {
    /// Crop within the full decoded source page.
    pub source: URect,
    /// Destination relative to the top-left of the 48x48 icon box.
    pub destination: URect,
    pub sampling: NormalCardSampling,
    pub fit: NormalCardFit,
    pub scale: NormalCardScale,
}

impl NormalCardLayout {
    /// Pixel-center bilinear texels for a coordinate in the 48x48 box.
    ///
    /// Returns `None` unless this is a bilinear layout, the coordinate lies in
    /// the destination rectangle, and checked arithmetic remains
    /// representable. Source texel coordinates are clamped independently;
    /// rational weights use the pixel-center mapping
    /// `(destination + 0.5) * source / destination - 0.5`.
    ///
    /// This is sampling metadata only: no pixel buffer is read or modified.
    pub fn bilinear_kernel(&self, x: u32, y: u32) -> Option<NormalCardBilinearKernel> {
        if self.sampling != NormalCardSampling::Bilinear {
            return None;
        }
        if x < self.destination.x
            || y < self.destination.y
            || x >= self.destination.right()?
            || y >= self.destination.bottom()?
        {
            return None;
        }
        let horizontal = bilinear_axis(
            x - self.destination.x,
            self.destination.width,
            self.source.width,
            self.source.x,
        )?;
        let vertical = bilinear_axis(
            y - self.destination.y,
            self.destination.height,
            self.source.height,
            self.source.y,
        )?;
        Some(NormalCardBilinearKernel {
            left: horizontal.near,
            right: horizontal.far,
            top: vertical.near,
            bottom: vertical.far,
            x_weight: horizontal.weight,
            y_weight: vertical.weight,
        })
    }
}

#[derive(Debug, Clone, Copy)]
struct BilinearAxis {
    near: u32,
    far: u32,
    weight: NormalCardFraction,
}

fn bilinear_axis(
    position: u32,
    destination: u32,
    source: u32,
    offset: u32,
) -> Option<BilinearAxis> {
    if position >= destination || destination == 0 || source == 0 {
        return None;
    }

    // Use signed, exact arithmetic before clamping. The signed numerator can
    // be negative at the leading half-pixel border; Euclidean division gives
    // the mathematical floor while keeping the remainder in [0, 2 * denom).
    let scaled = u128::from(position)
        .checked_mul(2)?
        .checked_add(1)?
        .checked_mul(u128::from(source))?;
    let denominator = u128::from(destination).checked_mul(2)?;
    let coordinate_numerator = i128::try_from(scaled.checked_mul(2)?)
        .ok()?
        .checked_sub(i128::try_from(denominator).ok()?)?;
    let signed_denominator = i128::try_from(denominator.checked_mul(2)?).ok()?;
    let lower_unclamped = coordinate_numerator.div_euclid(signed_denominator);
    let weight_numerator =
        coordinate_numerator.checked_sub(lower_unclamped.checked_mul(signed_denominator)?)?;
    debug_assert!(weight_numerator >= 0);
    debug_assert!(weight_numerator < signed_denominator);

    let upper_unclamped = lower_unclamped.checked_add(1)?;
    let maximum = i128::from(source - 1);
    let lower = lower_unclamped.clamp(0, maximum);
    let upper = upper_unclamped.clamp(0, maximum);
    let near = u32::try_from(lower).ok()?.checked_add(offset)?;
    let far = u32::try_from(upper).ok()?.checked_add(offset)?;
    let numerator = u64::try_from(weight_numerator).ok()?;
    let denominator = u64::try_from(denominator.checked_mul(2)?).ok()?;

    Some(BilinearAxis {
        near,
        far,
        weight: NormalCardFraction {
            numerator,
            denominator,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn large_layout() -> NormalCardLayout {
        NormalCardLayout {
            source: URect::new(0, 0, 56, 56),
            destination: URect::new(0, 0, 48, 48),
            sampling: NormalCardSampling::Bilinear,
            fit: NormalCardFit::LargeItemContain,
            scale: NormalCardScale::Contain {
                numerator: 6,
                denominator: 7,
            },
        }
    }

    #[test]
    fn large_item_kernel_uses_pixel_centers_and_clamps_borders() {
        let layout = large_layout();
        let first = layout.bilinear_kernel(0, 0).unwrap();
        assert_eq!((first.left, first.top), (0, 0));
        assert_eq!((first.right, first.bottom), (1, 1));
        assert_eq!(first.x_weight.numerator * 12, first.x_weight.denominator);
        assert_eq!(first.y_weight, first.x_weight);

        let last = layout.bilinear_kernel(47, 47).unwrap();
        assert_eq!((last.left, last.top), (54, 54));
        assert_eq!((last.right, last.bottom), (55, 55));
        assert!(last.x_weight.numerator <= last.x_weight.denominator);
        assert!(last.y_weight.numerator <= last.y_weight.denominator);
        assert_ne!(last.x_weight.denominator, 0);

        for y in 0..48 {
            for x in 0..48 {
                let kernel = layout.bilinear_kernel(x, y).unwrap();
                assert!(kernel.left <= kernel.right && kernel.right < 56);
                assert!(kernel.top <= kernel.bottom && kernel.bottom < 56);
                for weight in [kernel.x_weight, kernel.y_weight] {
                    assert_ne!(weight.denominator, 0);
                    assert!(weight.numerator <= weight.denominator);
                }
            }
        }
        assert!(layout.bilinear_kernel(48, 0).is_none());
        assert!(layout.bilinear_kernel(0, 48).is_none());
    }

    #[test]
    fn non_bilinear_layout_does_not_invent_a_resize_path() {
        let layout = NormalCardLayout {
            sampling: NormalCardSampling::Nearest,
            ..large_layout()
        };
        assert!(layout.bilinear_kernel(0, 0).is_none());
    }
}
