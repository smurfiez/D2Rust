//! Bounded, pure rasterization of prepared Classic Normal-offer icons.
//!
//! The public input is an immutable [`PreparedNormalOfferIcon`]. This module
//! reads no pack, world, clock, RNG or authority and creates no Bevy/GPU asset.
//! It returns only a 48x48 RGBA8 buffer. Initialization is transparent black;
//! only the prepared destination rectangle is written. Nearest mode requires
//! native-size source/destination rectangles and copies exact pixels. Boots is
//! the sole bilinear mode, with the existing complete 56-to-48, 6/7 kernel.
//!
//! Every bilinear channel, including alpha, is independently interpolated in
//! straight (unpremultiplied) RGBA. The two horizontal and vertical weighted
//! products are accumulated in `u128` and divided once, rounded to nearest with
//! exact half-up rational arithmetic. Invalid metadata, layouts, kernels or
//! arithmetic return a typed error; any working buffer is dropped, so callers
//! can never observe a partial success image.

use std::fmt;

use d2s_classic_assets::PixelSize;
use d2s_classic_assets::URect;
use d2s_classic_assets::ui::normal_card_assets::{
    NORMAL_CARD_ICON_BOX_SIZE, NormalCardBilinearKernel, NormalCardFit, NormalCardLayout,
    NormalCardSampling, NormalCardScale,
};
use d2s_client_api::normal_offer::NormalOfferVisualKey;

use super::normal_offer_assets::{
    NormalOfferImagePageId, NormalOfferRgbaDomain, PreparedNormalOfferIcon,
};

pub const NORMAL_OFFER_PIXEL_WIDTH: u32 = NORMAL_CARD_ICON_BOX_SIZE;
pub const NORMAL_OFFER_PIXEL_HEIGHT: u32 = NORMAL_CARD_ICON_BOX_SIZE;
pub const NORMAL_OFFER_PIXEL_RGBA_BYTES: usize =
    (NORMAL_OFFER_PIXEL_WIDTH * NORMAL_OFFER_PIXEL_HEIGHT * 4) as usize;

/// Completed immutable icon pixels. The slice length is guaranteed to be
/// exactly [`NORMAL_OFFER_PIXEL_RGBA_BYTES`] at construction.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RasterizedNormalOfferIcon {
    key: NormalOfferVisualKey,
    page: NormalOfferImagePageId,
    rgba8: Box<[u8]>,
}

impl RasterizedNormalOfferIcon {
    pub const fn key(&self) -> NormalOfferVisualKey {
        self.key
    }

    pub const fn page_id(&self) -> NormalOfferImagePageId {
        self.page
    }

    pub const fn rgba_domain(&self) -> NormalOfferRgbaDomain {
        NormalOfferRgbaDomain::StraightRgba8
    }

    pub fn rgba8(&self) -> &[u8] {
        &self.rgba8
    }

    pub fn into_rgba8(self) -> Box<[u8]> {
        self.rgba8
    }

    pub fn pixel(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        if x >= NORMAL_OFFER_PIXEL_WIDTH || y >= NORMAL_OFFER_PIXEL_HEIGHT {
            return None;
        }
        let index = ((y as usize * NORMAL_OFFER_PIXEL_WIDTH as usize) + x as usize) * 4;
        self.rgba8
            .get(index..index + 4)
            .map(|pixel| [pixel[0], pixel[1], pixel[2], pixel[3]])
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NormalOfferPixelError {
    WrongSourcePage {
        key: NormalOfferVisualKey,
        expected: NormalOfferImagePageId,
        actual: NormalOfferImagePageId,
    },
    PagePath {
        page: NormalOfferImagePageId,
        expected: &'static str,
        actual: String,
    },
    PageSourceBytes {
        page: NormalOfferImagePageId,
        expected: u64,
        actual: u64,
    },
    PageSourceHash {
        page: NormalOfferImagePageId,
        expected: &'static str,
        actual: String,
    },
    PageDimensions {
        page: NormalOfferImagePageId,
        expected: PixelSize,
        declared: PixelSize,
        decoded: PixelSize,
    },
    PageBufferLength {
        page: NormalOfferImagePageId,
        expected: usize,
        actual: usize,
    },
    SourceOutOfBounds {
        key: NormalOfferVisualKey,
        source: URect,
        page: PixelSize,
    },
    DestinationOutOfBounds {
        key: NormalOfferVisualKey,
        destination: URect,
    },
    SamplingMismatch {
        key: NormalOfferVisualKey,
        sampling: NormalCardSampling,
    },
    NearestGeometry {
        key: NormalOfferVisualKey,
        source: URect,
        destination: URect,
        scale: NormalCardScale,
    },
    BilinearGeometry {
        key: NormalOfferVisualKey,
        source: URect,
        destination: URect,
        scale: NormalCardScale,
        fit: NormalCardFit,
    },
    KernelUnavailable {
        key: NormalOfferVisualKey,
        x: u32,
        y: u32,
    },
    KernelWeight {
        key: NormalOfferVisualKey,
        x: u32,
        y: u32,
        axis: &'static str,
    },
    KernelOrder {
        key: NormalOfferVisualKey,
        x: u32,
        y: u32,
    },
    KernelOutOfBounds {
        key: NormalOfferVisualKey,
        x: u32,
        y: u32,
    },
    PixelUnavailable {
        page: NormalOfferImagePageId,
        x: u32,
        y: u32,
    },
    ArithmeticOverflow {
        operation: &'static str,
    },
    ChannelOutOfRange {
        key: NormalOfferVisualKey,
        x: u32,
        y: u32,
        channel: usize,
        value: u128,
    },
}

impl fmt::Display for NormalOfferPixelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Normal-offer pixel rasterization failed: {self:?}")
    }
}

impl std::error::Error for NormalOfferPixelError {}

/// Rasterize one already-prepared immutable icon. No fallback frame, palette,
/// border texture, placement screen coordinate or source mutation is added.
pub fn rasterize_normal_offer_icon(
    icon: &PreparedNormalOfferIcon,
) -> Result<RasterizedNormalOfferIcon, NormalOfferPixelError> {
    let page = icon.page();
    let input = PageInput {
        id: page.id(),
        path: page.path(),
        declared_size: page.size(),
        decoded_size: page.rgba().size(),
        source_byte_len: page.source_byte_len(),
        source_sha256: page.source_sha256(),
        pixels: page.rgba().pixels(),
    };
    rasterize_inner(icon.key(), &input, icon.layout())
}

#[derive(Clone, Copy)]
struct PageInput<'a> {
    id: NormalOfferImagePageId,
    path: &'a str,
    declared_size: PixelSize,
    decoded_size: PixelSize,
    source_byte_len: u64,
    source_sha256: [u8; 32],
    pixels: &'a [u8],
}

fn rasterize_inner(
    key: NormalOfferVisualKey,
    page: &PageInput<'_>,
    layout: NormalCardLayout,
) -> Result<RasterizedNormalOfferIcon, NormalOfferPixelError> {
    let expected_page = expected_page(key);
    if page.id != expected_page {
        return Err(NormalOfferPixelError::WrongSourcePage {
            key,
            expected: expected_page,
            actual: page.id,
        });
    }
    validate_page(page)?;
    validate_layout(key, page.decoded_size, layout)?;

    let mut rgba8 = vec![0u8; NORMAL_OFFER_PIXEL_RGBA_BYTES];
    match layout.sampling {
        NormalCardSampling::Nearest => {
            for destination_y in
                layout.destination.y..layout.destination.y + layout.destination.height
            {
                for destination_x in
                    layout.destination.x..layout.destination.x + layout.destination.width
                {
                    let source_x = layout
                        .source
                        .x
                        .checked_add(destination_x - layout.destination.x)
                        .ok_or(NormalOfferPixelError::ArithmeticOverflow {
                            operation: "nearest source x",
                        })?;
                    let source_y = layout
                        .source
                        .y
                        .checked_add(destination_y - layout.destination.y)
                        .ok_or(NormalOfferPixelError::ArithmeticOverflow {
                            operation: "nearest source y",
                        })?;
                    let source = pixel_at(page, source_x, source_y)?;
                    write_pixel(&mut rgba8, destination_x, destination_y, source)?;
                }
            }
        }
        NormalCardSampling::Bilinear => {
            for destination_y in
                layout.destination.y..layout.destination.y + layout.destination.height
            {
                for destination_x in
                    layout.destination.x..layout.destination.x + layout.destination.width
                {
                    let kernel = layout.bilinear_kernel(destination_x, destination_y).ok_or(
                        NormalOfferPixelError::KernelUnavailable {
                            key,
                            x: destination_x,
                            y: destination_y,
                        },
                    )?;
                    validate_kernel(
                        key,
                        page,
                        layout.source,
                        destination_x,
                        destination_y,
                        kernel,
                    )?;
                    let top_left = pixel_at(page, kernel.left, kernel.top)?;
                    let top_right = pixel_at(page, kernel.right, kernel.top)?;
                    let bottom_left = pixel_at(page, kernel.left, kernel.bottom)?;
                    let bottom_right = pixel_at(page, kernel.right, kernel.bottom)?;
                    let mut pixel = [0u8; 4];
                    for (channel, output) in pixel.iter_mut().enumerate() {
                        *output = blend_channel(
                            key,
                            destination_x,
                            destination_y,
                            channel,
                            kernel,
                            [
                                top_left[channel],
                                top_right[channel],
                                bottom_left[channel],
                                bottom_right[channel],
                            ],
                        )?;
                    }
                    write_pixel(&mut rgba8, destination_x, destination_y, pixel)?;
                }
            }
        }
    }
    Ok(RasterizedNormalOfferIcon {
        key,
        page: page.id,
        rgba8: rgba8.into_boxed_slice(),
    })
}

fn expected_page(key: NormalOfferVisualKey) -> NormalOfferImagePageId {
    match key {
        NormalOfferVisualKey::FireBolt
        | NormalOfferVisualKey::ChargedBolt
        | NormalOfferVisualKey::IceBolt
        | NormalOfferVisualKey::FrozenArmor
        | NormalOfferVisualKey::Warmth
        | NormalOfferVisualKey::Telekinesis => NormalOfferImagePageId::SharedSorceress,
        NormalOfferVisualKey::SmallCharm => NormalOfferImagePageId::Charm,
        NormalOfferVisualKey::Amulet => NormalOfferImagePageId::Amulet,
        NormalOfferVisualKey::Boots => NormalOfferImagePageId::Boots,
        NormalOfferVisualKey::Ring => NormalOfferImagePageId::Ring,
    }
}

fn validate_page(page: &PageInput<'_>) -> Result<(), NormalOfferPixelError> {
    let source = page.id.source_id();
    let expected_size = source
        .expected_size()
        .ok_or(NormalOfferPixelError::PageDimensions {
            page: page.id,
            expected: PixelSize::new(0, 0),
            declared: page.declared_size,
            decoded: page.decoded_size,
        })?;
    if page.path != source.path() {
        return Err(NormalOfferPixelError::PagePath {
            page: page.id,
            expected: source.path(),
            actual: page.path.to_string(),
        });
    }
    if page.source_byte_len != source.expected_bytes() {
        return Err(NormalOfferPixelError::PageSourceBytes {
            page: page.id,
            expected: source.expected_bytes(),
            actual: page.source_byte_len,
        });
    }
    let actual_hash = d2s_classic_assets::to_hex(&page.source_sha256);
    if actual_hash != source.expected_sha256() {
        return Err(NormalOfferPixelError::PageSourceHash {
            page: page.id,
            expected: source.expected_sha256(),
            actual: actual_hash,
        });
    }
    if page.declared_size != expected_size || page.decoded_size != expected_size {
        return Err(NormalOfferPixelError::PageDimensions {
            page: page.id,
            expected: expected_size,
            declared: page.declared_size,
            decoded: page.decoded_size,
        });
    }
    let expected_len = expected_size
        .rgba_bytes()
        .and_then(|value| usize::try_from(value).ok())
        .ok_or(NormalOfferPixelError::ArithmeticOverflow {
            operation: "page RGBA byte count",
        })?;
    if page.pixels.len() != expected_len {
        return Err(NormalOfferPixelError::PageBufferLength {
            page: page.id,
            expected: expected_len,
            actual: page.pixels.len(),
        });
    }
    Ok(())
}

fn validate_layout(
    key: NormalOfferVisualKey,
    page: PixelSize,
    layout: NormalCardLayout,
) -> Result<(), NormalOfferPixelError> {
    if !layout.source.is_within(page) {
        return Err(NormalOfferPixelError::SourceOutOfBounds {
            key,
            source: layout.source,
            page,
        });
    }
    if !layout.destination.is_within(PixelSize::new(
        NORMAL_OFFER_PIXEL_WIDTH,
        NORMAL_OFFER_PIXEL_HEIGHT,
    )) {
        return Err(NormalOfferPixelError::DestinationOutOfBounds {
            key,
            destination: layout.destination,
        });
    }
    match (key, layout.sampling) {
        (NormalOfferVisualKey::Boots, NormalCardSampling::Bilinear) => {
            if layout.source != URect::new(0, 0, 56, 56)
                || layout.destination != URect::new(0, 0, 48, 48)
                || layout.scale
                    != (NormalCardScale::Contain {
                        numerator: 6,
                        denominator: 7,
                    })
                || layout.fit != NormalCardFit::LargeItemContain
            {
                return Err(NormalOfferPixelError::BilinearGeometry {
                    key,
                    source: layout.source,
                    destination: layout.destination,
                    scale: layout.scale,
                    fit: layout.fit,
                });
            }
        }
        (NormalOfferVisualKey::Boots, NormalCardSampling::Nearest)
        | (_, NormalCardSampling::Bilinear) => {
            return Err(NormalOfferPixelError::SamplingMismatch {
                key,
                sampling: layout.sampling,
            });
        }
        (_, NormalCardSampling::Nearest) => {
            if layout.source.width != layout.destination.width
                || layout.source.height != layout.destination.height
                || layout.scale != NormalCardScale::Native
            {
                return Err(NormalOfferPixelError::NearestGeometry {
                    key,
                    source: layout.source,
                    destination: layout.destination,
                    scale: layout.scale,
                });
            }
        }
    }
    Ok(())
}

fn validate_kernel(
    key: NormalOfferVisualKey,
    page: &PageInput<'_>,
    source: URect,
    destination_x: u32,
    destination_y: u32,
    kernel: NormalCardBilinearKernel,
) -> Result<(), NormalOfferPixelError> {
    for (axis, weight) in [("x", kernel.x_weight), ("y", kernel.y_weight)] {
        if weight.denominator == 0 || weight.numerator > weight.denominator {
            return Err(NormalOfferPixelError::KernelWeight {
                key,
                x: destination_x,
                y: destination_y,
                axis,
            });
        }
    }
    if kernel.left > kernel.right || kernel.top > kernel.bottom {
        return Err(NormalOfferPixelError::KernelOrder {
            key,
            x: destination_x,
            y: destination_y,
        });
    }
    let right = source
        .right()
        .ok_or(NormalOfferPixelError::ArithmeticOverflow {
            operation: "kernel source right",
        })?;
    let bottom = source
        .bottom()
        .ok_or(NormalOfferPixelError::ArithmeticOverflow {
            operation: "kernel source bottom",
        })?;
    if [kernel.left, kernel.right]
        .into_iter()
        .any(|x| x < source.x || x >= right)
        || [kernel.top, kernel.bottom]
            .into_iter()
            .any(|y| y < source.y || y >= bottom)
        || [kernel.left, kernel.right]
            .into_iter()
            .any(|x| x >= page.decoded_size.width)
        || [kernel.top, kernel.bottom]
            .into_iter()
            .any(|y| y >= page.decoded_size.height)
    {
        return Err(NormalOfferPixelError::KernelOutOfBounds {
            key,
            x: destination_x,
            y: destination_y,
        });
    }
    Ok(())
}

fn pixel_at(page: &PageInput<'_>, x: u32, y: u32) -> Result<[u8; 4], NormalOfferPixelError> {
    if x >= page.decoded_size.width || y >= page.decoded_size.height {
        return Err(NormalOfferPixelError::PixelUnavailable {
            page: page.id,
            x,
            y,
        });
    }
    let offset = (u64::from(y) * u64::from(page.decoded_size.width) + u64::from(x))
        .checked_mul(4)
        .ok_or(NormalOfferPixelError::ArithmeticOverflow {
            operation: "pixel buffer offset",
        })?;
    let start = usize::try_from(offset).map_err(|_| NormalOfferPixelError::ArithmeticOverflow {
        operation: "pixel offset usize conversion",
    })?;
    let end = start
        .checked_add(4)
        .ok_or(NormalOfferPixelError::ArithmeticOverflow {
            operation: "pixel slice end",
        })?;
    let pixel = page
        .pixels
        .get(start..end)
        .ok_or(NormalOfferPixelError::PixelUnavailable {
            page: page.id,
            x,
            y,
        })?;
    Ok([pixel[0], pixel[1], pixel[2], pixel[3]])
}

fn write_pixel(
    output: &mut [u8],
    x: u32,
    y: u32,
    pixel: [u8; 4],
) -> Result<(), NormalOfferPixelError> {
    if x >= NORMAL_OFFER_PIXEL_WIDTH || y >= NORMAL_OFFER_PIXEL_HEIGHT {
        return Err(NormalOfferPixelError::ArithmeticOverflow {
            operation: "destination pixel coordinate",
        });
    }
    let offset = ((y as usize * NORMAL_OFFER_PIXEL_WIDTH as usize) + x as usize) * 4;
    let end = offset
        .checked_add(4)
        .ok_or(NormalOfferPixelError::ArithmeticOverflow {
            operation: "destination pixel slice",
        })?;
    output
        .get_mut(offset..end)
        .ok_or(NormalOfferPixelError::ArithmeticOverflow {
            operation: "destination pixel bounds",
        })?
        .copy_from_slice(&pixel);
    Ok(())
}

fn blend_channel(
    key: NormalOfferVisualKey,
    x: u32,
    y: u32,
    channel: usize,
    kernel: NormalCardBilinearKernel,
    values: [u8; 4],
) -> Result<u8, NormalOfferPixelError> {
    let x_denominator = u128::from(kernel.x_weight.denominator);
    let y_denominator = u128::from(kernel.y_weight.denominator);
    let x_weight = u128::from(kernel.x_weight.numerator);
    let y_weight = u128::from(kernel.y_weight.numerator);
    let x_inverse =
        x_denominator
            .checked_sub(x_weight)
            .ok_or(NormalOfferPixelError::KernelWeight {
                key,
                x,
                y,
                axis: "x",
            })?;
    let y_inverse =
        y_denominator
            .checked_sub(y_weight)
            .ok_or(NormalOfferPixelError::KernelWeight {
                key,
                x,
                y,
                axis: "y",
            })?;
    let top = u128::from(values[0])
        .checked_mul(x_inverse)
        .and_then(|value| {
            u128::from(values[1])
                .checked_mul(x_weight)
                .and_then(|right| value.checked_add(right))
        })
        .ok_or(NormalOfferPixelError::ArithmeticOverflow {
            operation: "top horizontal interpolation",
        })?;
    let bottom = u128::from(values[2])
        .checked_mul(x_inverse)
        .and_then(|value| {
            u128::from(values[3])
                .checked_mul(x_weight)
                .and_then(|right| value.checked_add(right))
        })
        .ok_or(NormalOfferPixelError::ArithmeticOverflow {
            operation: "bottom horizontal interpolation",
        })?;
    let numerator = top
        .checked_mul(y_inverse)
        .and_then(|value| {
            bottom
                .checked_mul(y_weight)
                .and_then(|bottom_part| value.checked_add(bottom_part))
        })
        .ok_or(NormalOfferPixelError::ArithmeticOverflow {
            operation: "vertical RGBA interpolation",
        })?;
    let denominator = x_denominator.checked_mul(y_denominator).ok_or(
        NormalOfferPixelError::ArithmeticOverflow {
            operation: "bilinear denominator",
        },
    )?;
    if denominator == 0 || x_weight > x_denominator || y_weight > y_denominator {
        return Err(NormalOfferPixelError::KernelWeight {
            key,
            x,
            y,
            axis: if x_denominator == 0 || x_weight > x_denominator {
                "x"
            } else {
                "y"
            },
        });
    }
    let rounded = numerator.checked_add(denominator / 2).ok_or(
        NormalOfferPixelError::ArithmeticOverflow {
            operation: "bilinear rounding",
        },
    )? / denominator;
    u8::try_from(rounded).map_err(|_| NormalOfferPixelError::ChannelOutOfRange {
        key,
        x,
        y,
        channel,
        value: rounded,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use d2s_classic_assets::ui::normal_card_assets::NormalCardFraction;

    fn hash(id: NormalOfferImagePageId) -> [u8; 32] {
        let text = id.source_id().expected_sha256();
        let mut result = [0u8; 32];
        for (index, output) in result.iter_mut().enumerate() {
            *output = u8::from_str_radix(&text[index * 2..index * 2 + 2], 16).unwrap();
        }
        result
    }

    fn page<'a>(id: NormalOfferImagePageId, pixels: &'a [u8]) -> PageInput<'a> {
        PageInput {
            id,
            path: id.source_id().path(),
            declared_size: id.source_id().expected_size().unwrap(),
            decoded_size: id.source_id().expected_size().unwrap(),
            source_byte_len: id.source_id().expected_bytes(),
            source_sha256: hash(id),
            pixels,
        }
    }

    fn small_layout() -> NormalCardLayout {
        NormalCardLayout {
            source: URect::new(0, 0, 28, 28),
            destination: URect::new(10, 10, 28, 28),
            sampling: NormalCardSampling::Nearest,
            fit: NormalCardFit::NativeItemCentered,
            scale: NormalCardScale::Native,
        }
    }

    #[test]
    fn corrupt_page_metadata_geometry_and_lengths_fail_typed() {
        let id = NormalOfferImagePageId::Charm;
        let mut pixels = vec![0x5au8; 28 * 28 * 4];
        let valid = page(id, &pixels);
        let mut bad = valid;
        bad.path = "ui/amulet.png";
        assert!(matches!(
            validate_page(&bad),
            Err(NormalOfferPixelError::PagePath { .. })
        ));
        let mut bad = valid;
        bad.source_byte_len += 1;
        assert!(matches!(
            validate_page(&bad),
            Err(NormalOfferPixelError::PageSourceBytes { .. })
        ));
        let mut bad = valid;
        bad.source_sha256[0] ^= 1;
        assert!(matches!(
            validate_page(&bad),
            Err(NormalOfferPixelError::PageSourceHash { .. })
        ));
        let mut bad = valid;
        bad.declared_size = PixelSize::new(27, 28);
        assert!(matches!(
            validate_page(&bad),
            Err(NormalOfferPixelError::PageDimensions { .. })
        ));
        let mut bad = valid;
        bad.decoded_size = PixelSize::new(28, 27);
        assert!(matches!(
            validate_page(&bad),
            Err(NormalOfferPixelError::PageDimensions { .. })
        ));
        pixels.pop();
        assert!(matches!(
            validate_page(&page(id, &pixels)),
            Err(NormalOfferPixelError::PageBufferLength { .. })
        ));

        let pixels = vec![0u8; 28 * 28 * 4];
        let valid = page(id, &pixels);
        let mut layout = small_layout();
        layout.source = URect::new(1, 0, 28, 28);
        assert!(matches!(
            rasterize_inner(NormalOfferVisualKey::SmallCharm, &valid, layout),
            Err(NormalOfferPixelError::SourceOutOfBounds { .. })
        ));
        layout = small_layout();
        layout.destination = URect::new(21, 10, 28, 28);
        assert!(matches!(
            rasterize_inner(NormalOfferVisualKey::SmallCharm, &valid, layout),
            Err(NormalOfferPixelError::DestinationOutOfBounds { .. })
        ));
    }

    #[test]
    fn wrong_page_sampling_shift_and_nearest_scale_fail_without_success() {
        let pixels = vec![0u8; 28 * 28 * 4];
        let wrong = page(NormalOfferImagePageId::Amulet, &pixels);
        assert!(matches!(
            rasterize_inner(NormalOfferVisualKey::SmallCharm, &wrong, small_layout(),),
            Err(NormalOfferPixelError::WrongSourcePage { .. })
        ));

        let pixels = vec![0u8; 56 * 56 * 4];
        let boots = page(NormalOfferImagePageId::Boots, &pixels);
        let mut layout = boots_layout();
        layout.sampling = NormalCardSampling::Nearest;
        assert!(matches!(
            rasterize_inner(NormalOfferVisualKey::Boots, &boots, layout),
            Err(NormalOfferPixelError::SamplingMismatch { .. })
        ));

        let pixels = vec![0u8; 28 * 28 * 4];
        let charm = page(NormalOfferImagePageId::Charm, &pixels);
        let mut layout = small_layout();
        layout.scale = NormalCardScale::Contain {
            numerator: 6,
            denominator: 7,
        };
        assert!(matches!(
            rasterize_inner(NormalOfferVisualKey::SmallCharm, &charm, layout),
            Err(NormalOfferPixelError::NearestGeometry { .. })
        ));
    }

    fn boots_layout() -> NormalCardLayout {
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
    fn kernel_weights_coordinates_and_channel_conversion_are_typed() {
        let pixels = vec![0u8; 56 * 56 * 4];
        let page = page(NormalOfferImagePageId::Boots, &pixels);
        let source = URect::new(0, 0, 56, 56);
        let kernel = NormalCardBilinearKernel {
            left: 0,
            right: 1,
            top: 0,
            bottom: 1,
            x_weight: NormalCardFraction {
                numerator: 1,
                denominator: 0,
            },
            y_weight: NormalCardFraction {
                numerator: 1,
                denominator: 2,
            },
        };
        assert!(matches!(
            validate_kernel(NormalOfferVisualKey::Boots, &page, source, 0, 0, kernel),
            Err(NormalOfferPixelError::KernelWeight { axis: "x", .. })
        ));
        let kernel = NormalCardBilinearKernel {
            left: 55,
            right: 56,
            top: 0,
            bottom: 1,
            x_weight: NormalCardFraction {
                numerator: 0,
                denominator: 1,
            },
            y_weight: NormalCardFraction {
                numerator: 0,
                denominator: 1,
            },
        };
        assert!(matches!(
            validate_kernel(NormalOfferVisualKey::Boots, &page, source, 0, 0, kernel),
            Err(NormalOfferPixelError::KernelOutOfBounds { .. })
        ));
        let error = blend_channel(
            NormalOfferVisualKey::Boots,
            0,
            0,
            3,
            NormalCardBilinearKernel {
                left: 0,
                right: 1,
                top: 0,
                bottom: 1,
                x_weight: NormalCardFraction {
                    numerator: 0,
                    denominator: 0,
                },
                y_weight: NormalCardFraction {
                    numerator: 0,
                    denominator: 1,
                },
            },
            [0, 0, 0, 0],
        );
        assert!(matches!(
            error,
            Err(NormalOfferPixelError::KernelWeight { .. })
        ));
    }

    #[test]
    fn blend_preserves_straight_rgba_weights_without_alpha_special_casing() {
        let kernel = NormalCardBilinearKernel {
            left: 0,
            right: 1,
            top: 0,
            bottom: 1,
            x_weight: NormalCardFraction {
                numerator: 1,
                denominator: 2,
            },
            y_weight: NormalCardFraction {
                numerator: 1,
                denominator: 2,
            },
        };
        for channel in 0..4 {
            assert_eq!(
                blend_channel(
                    NormalOfferVisualKey::Boots,
                    0,
                    0,
                    channel,
                    kernel,
                    [0, 100, 150, 250],
                )
                .unwrap(),
                125
            );
            assert_eq!(
                blend_channel(
                    NormalOfferVisualKey::Boots,
                    0,
                    0,
                    channel,
                    kernel,
                    [255, 0, 255, 0],
                )
                .unwrap(),
                128
            );
        }
    }
}
