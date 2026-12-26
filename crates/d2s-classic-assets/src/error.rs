//! Typed failures for classic asset loading and validation.
//!
//! No failure silently substitutes another page, sprite, palette or asset:
//! every missing hash, unretained file, dimension mismatch, unsupported PNG
//! encoding or unsupported gear layout is explicit and visible at the load
//! boundary.

use std::fmt;

use crate::gear_metadata::GearComponent;
use crate::geometry::{FrameEvents, PixelSize, URect};
use crate::path::{AssetPathError, AssetRelPath};

/// Geometry/indexing failures for grid and packed sheets.
#[derive(Debug, Clone, PartialEq)]
pub enum GeometryError {
    ZeroDirections,
    ZeroFramesPerDirection,
    ZeroFrameWidth,
    ZeroFrameHeight,
    FrameCountOverflow,
    FrameCountMismatch {
        expected: usize,
        actual: usize,
    },
    DirectionOutOfBounds {
        direction: u32,
        directions: u32,
    },
    FrameOutOfBounds {
        frame: u32,
        frames_per_direction: u32,
    },
    PagesEmpty,
    PageOutOfBounds {
        page: u32,
        pages: usize,
    },
    PageCountMismatch {
        expected: usize,
        actual: usize,
    },
    PageZeroSize {
        page: usize,
    },
    InvalidFps {
        fps: f64,
    },
    InvalidEventFrame {
        frame: u32,
        frames_per_direction: u32,
    },
    InvalidEventValue {
        frame: u32,
        value: u16,
    },
    InvalidFrameRecord {
        index: usize,
        reason: String,
    },
    SourceOutOfBounds {
        frame_index: usize,
        page: u32,
        source: URect,
        page_size: PixelSize,
    },
    TrimOutOfBounds {
        frame_index: usize,
        trim: URect,
        frame_width: u32,
        frame_height: u32,
    },
    TimingFramesPerDirectionMismatch {
        sheet: u32,
        timing: u32,
    },
    TimingFpsMismatch {
        sheet: Option<f64>,
        timing: f64,
    },
    TimingEventsMismatch {
        sheet: FrameEvents,
        timing: FrameEvents,
    },
    DimensionOverflow,
    EdgeOverflow,
    AreaOverflow,
}

impl fmt::Display for GeometryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ZeroDirections => write!(f, "sheet has zero directions"),
            Self::ZeroFramesPerDirection => write!(f, "sheet has zero framesPerDirection"),
            Self::ZeroFrameWidth => write!(f, "frameWidth must be non-zero"),
            Self::ZeroFrameHeight => write!(f, "frameHeight must be non-zero"),
            Self::FrameCountOverflow => write!(f, "direction x frame count overflows"),
            Self::FrameCountMismatch { expected, actual } => {
                write!(f, "frame record count {actual} != expected {expected}")
            }
            Self::DirectionOutOfBounds {
                direction,
                directions,
            } => write!(
                f,
                "direction {direction} out of bounds for {directions} directions"
            ),
            Self::FrameOutOfBounds {
                frame,
                frames_per_direction,
            } => write!(
                f,
                "frame {frame} out of bounds for framesPerDirection {frames_per_direction}"
            ),
            Self::PagesEmpty => write!(f, "packed sheet has no pages"),
            Self::PageOutOfBounds { page, pages } => {
                write!(f, "page {page} out of bounds for {pages} pages")
            }
            Self::PageCountMismatch { expected, actual } => {
                write!(f, "page count {actual} != declared {expected}")
            }
            Self::PageZeroSize { page } => write!(f, "page {page} has zero width or height"),
            Self::InvalidFps { fps } => write!(f, "fps must be finite and positive, got {fps}"),
            Self::InvalidEventFrame {
                frame,
                frames_per_direction,
            } => write!(
                f,
                "event frame {frame} out of bounds for framesPerDirection {frames_per_direction}"
            ),
            Self::InvalidEventValue { frame, value } => {
                write!(f, "event at frame {frame} has invalid value {value}")
            }
            Self::InvalidFrameRecord { index, reason } => {
                write!(f, "frame record {index} is invalid: {reason}")
            }
            Self::SourceOutOfBounds {
                frame_index,
                page,
                source,
                page_size,
            } => write!(
                f,
                "frame {frame_index} source rect {}x{}+{},{} leaves page {page} {}x{}",
                source.width, source.height, source.x, source.y, page_size.width, page_size.height
            ),
            Self::TrimOutOfBounds {
                frame_index,
                trim,
                frame_width,
                frame_height,
            } => write!(
                f,
                "frame {frame_index} trim rect {}x{}+{},{} leaves frame box {frame_width}x{frame_height}",
                trim.width, trim.height, trim.x, trim.y
            ),
            Self::TimingFramesPerDirectionMismatch { sheet, timing } => write!(
                f,
                "framesPerDirection mismatch: sheet {sheet}, timings {timing}"
            ),
            Self::TimingFpsMismatch { sheet, timing } => {
                write!(f, "fps mismatch: sheet {sheet:?}, timings {timing}")
            }
            Self::TimingEventsMismatch { sheet, timing } => {
                write!(
                    f,
                    "timing events mismatch: sheet {sheet:?}, timings {timing:?}"
                )
            }
            Self::DimensionOverflow => write!(f, "sheet dimensions overflow u32"),
            Self::EdgeOverflow => write!(f, "rectangle edge overflows u32"),
            Self::AreaOverflow => write!(f, "sheet RGBA area total overflows"),
        }
    }
}

impl std::error::Error for GeometryError {}

/// Manifest shape/validation failures.
#[derive(Debug, Clone, PartialEq)]
pub enum ManifestError {
    Json(String),
    NotAnObject {
        subject: &'static str,
    },
    MissingField {
        subject: &'static str,
        field: String,
    },
    InvalidField {
        subject: &'static str,
        field: String,
        reason: String,
    },
    UnsupportedVersion {
        subject: &'static str,
        version: u32,
    },
    Path {
        field: String,
        source: AssetPathError,
    },
    Geometry(GeometryError),
}

impl fmt::Display for ManifestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Json(reason) => write!(f, "manifest JSON is invalid: {reason}"),
            Self::NotAnObject { subject } => write!(f, "{subject} must be a JSON object"),
            Self::MissingField { subject, field } => {
                write!(f, "{subject} is missing required field {field}")
            }
            Self::InvalidField {
                subject,
                field,
                reason,
            } => write!(f, "{subject}.{field} is invalid: {reason}"),
            Self::UnsupportedVersion { subject, version } => {
                write!(f, "{subject} version {version} is not supported")
            }
            Self::Path { field, source } => write!(f, "{field} path is invalid: {source}"),
            Self::Geometry(error) => write!(f, "sheet geometry is invalid: {error}"),
        }
    }
}

impl std::error::Error for ManifestError {}

impl From<GeometryError> for ManifestError {
    fn from(value: GeometryError) -> Self {
        Self::Geometry(value)
    }
}

/// Errors in the decompressed gear `.bin` layout parser.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GearBinError {
    TruncatedHeader,
    TruncatedPages {
        page: usize,
    },
    TruncatedRecord {
        index: usize,
    },
    DirectionOutOfBounds {
        direction: u8,
        directions: u8,
    },
    FrameOutOfBounds {
        frame: u16,
        frames_per_direction: u16,
    },
    ZeroDirections,
    ZeroFramesPerDirection,
    ZeroPages,
    ZeroPageSize {
        page: usize,
    },
    TooManyRecords {
        count: usize,
    },
    TooManyPixels {
        limit: u64,
        actual: u64,
    },
    PageOutOfBounds {
        index: usize,
        page: u16,
        pages: usize,
    },
    ZeroRecordSize {
        index: usize,
        page: u16,
    },
    SourceOutOfBounds {
        index: usize,
        page: u16,
        source: URect,
        page_size: PixelSize,
    },
    PayloadSizeMismatch {
        expected: usize,
        actual: usize,
    },
    TrailingBytes {
        expected: usize,
        actual: usize,
    },
    Decompress {
        reason: String,
    },
    TrailingCompressedBytes {
        count: usize,
    },
    FramePixelLimit {
        index: usize,
        width: u32,
        height: u32,
        limit: u64,
    },
    InvalidFrameTable {
        expected: usize,
        actual: usize,
    },
}

impl fmt::Display for GearBinError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TruncatedHeader => write!(f, "gear bin header is truncated"),
            Self::TruncatedPages { page } => write!(f, "gear bin page {page} header is truncated"),
            Self::TruncatedRecord { index } => {
                write!(f, "gear bin 13-byte record {index} is truncated")
            }
            Self::DirectionOutOfBounds {
                direction,
                directions,
            } => write!(
                f,
                "gear bin direction {direction} out of bounds for {directions} directions"
            ),
            Self::FrameOutOfBounds {
                frame,
                frames_per_direction,
            } => write!(
                f,
                "gear bin frame {frame} out of bounds for framesPerDirection {frames_per_direction}"
            ),
            Self::ZeroDirections => write!(f, "gear bin directions is zero"),
            Self::ZeroFramesPerDirection => write!(f, "gear bin framesPerDirection is zero"),
            Self::ZeroPages => write!(f, "gear bin page count is zero"),
            Self::ZeroPageSize { page } => write!(f, "gear bin page {page} has zero size"),
            Self::TooManyRecords { count } => {
                write!(f, "gear bin record count {count} is too large")
            }
            Self::TooManyPixels { limit, actual } => {
                write!(f, "gear bin pixel count {actual} exceeds limit {limit}")
            }
            Self::PageOutOfBounds { index, page, pages } => write!(
                f,
                "gear bin record {index} references page {page} of {pages}"
            ),
            Self::ZeroRecordSize { index, page } => write!(
                f,
                "gear bin record {index} has zero width/height on page {page}"
            ),
            Self::SourceOutOfBounds {
                index,
                page,
                source,
                page_size,
            } => write!(
                f,
                "gear bin record {index} source {}x{}+{},{} leaves page {page} {}x{}",
                source.width, source.height, source.x, source.y, page_size.width, page_size.height
            ),
            Self::PayloadSizeMismatch { expected, actual } => write!(
                f,
                "gear bin pixel payload is {actual} bytes, expected {expected}"
            ),
            Self::TrailingBytes { expected, actual } => {
                write!(f, "gear bin has {actual} bytes, expected {expected}")
            }
            Self::Decompress { reason } => {
                write!(f, "gear bin zlib stream is invalid: {reason}")
            }
            Self::TrailingCompressedBytes { count } => {
                write!(f, "gear bin zlib stream has {count} trailing bytes")
            }
            Self::FramePixelLimit {
                index,
                width,
                height,
                limit,
            } => write!(
                f,
                "gear bin record {index} rect {width}x{height} exceeds per-frame pixel limit {limit}"
            ),
            Self::InvalidFrameTable { expected, actual } => write!(
                f,
                "gear bin frame table has {actual} entries, expected {expected}; sheet state is inconsistent"
            ),
        }
    }
}

impl std::error::Error for GearBinError {}

/// Strict gear metadata parse/validation failures.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GearMetadataError {
    Json {
        reason: String,
    },
    Schema {
        subject: &'static str,
        reason: String,
    },
    MissingField {
        subject: &'static str,
        field: String,
    },
    InvalidField {
        subject: &'static str,
        field: String,
        reason: String,
    },
    DuplicateJsonKey {
        subject: &'static str,
        key: String,
    },
    OrderLengthMismatch {
        animation: String,
        expected: usize,
        actual: usize,
    },
    OrderLengthOverflow {
        animation: String,
    },
    InvalidOrderToken {
        animation: String,
        offset: usize,
        token: char,
    },
    OrderIndexOutOfBounds {
        animation: String,
        offset: usize,
        index: u8,
        layers: usize,
    },
    InvalidBase64 {
        field: String,
        reason: String,
    },
    WrongByteLength {
        field: String,
        expected: usize,
        actual: usize,
    },
}

impl fmt::Display for GearMetadataError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Json { reason } => write!(f, "gear metadata JSON is invalid: {reason}"),
            Self::Schema { subject, reason } => {
                write!(
                    f,
                    "{subject} does not match the gear metadata schema: {reason}"
                )
            }
            Self::MissingField { subject, field } => {
                write!(f, "{subject} is missing required field {field}")
            }
            Self::InvalidField {
                subject,
                field,
                reason,
            } => write!(f, "{subject}.{field} is invalid: {reason}"),
            Self::DuplicateJsonKey { subject, key } => {
                write!(f, "{subject} contains duplicate JSON key {key:?}")
            }
            Self::OrderLengthMismatch {
                animation,
                expected,
                actual,
            } => write!(
                f,
                "animation {animation} order has {actual} hex digits, expected {expected}"
            ),
            Self::OrderLengthOverflow { animation } => {
                write!(f, "animation {animation} order length overflows")
            }
            Self::InvalidOrderToken {
                animation,
                offset,
                token,
            } => write!(
                f,
                "animation {animation} order token {token:?} at offset {offset} is not a hex nibble"
            ),
            Self::OrderIndexOutOfBounds {
                animation,
                offset,
                index,
                layers,
            } => write!(
                f,
                "animation {animation} order token at offset {offset} selects layer {index} of {layers}"
            ),
            Self::InvalidBase64 { field, reason } => {
                write!(f, "{field} is not strict base64: {reason}")
            }
            Self::WrongByteLength {
                field,
                expected,
                actual,
            } => write!(f, "{field} decodes to {actual} bytes, expected {expected}"),
        }
    }
}

impl std::error::Error for GearMetadataError {}

/// Typed failures in gear loadout resolution and layer composition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GearComposeError {
    InvalidEquipment {
        reason: String,
    },
    InvalidMode {
        mode: String,
    },
    UnknownAnimation {
        key: String,
    },
    UnknownItem {
        name: String,
    },
    UnknownUnique {
        name: String,
    },
    UnknownTransform {
        transform: String,
    },
    MissingSheet {
        key: String,
    },
    MissingLayerVariant {
        component: GearComponent,
        layer_weapon_class: String,
        mode: String,
        variant: String,
    },
    TransparentRemap {
        component: GearComponent,
        source_index: u8,
        transform: String,
        color_index: usize,
    },
    InvalidFrame {
        reason: String,
    },
    BinDirectionMismatch {
        component: GearComponent,
        animation_directions: u32,
        bin_directions: u8,
    },
    DirectionOutOfBounds {
        direction: u32,
        directions: u32,
    },
    FrameOutOfBounds {
        frame: u32,
        frames: u32,
    },
    InvalidFacing {
        reason: String,
    },
    EmptyComposition,
    LayerSheetCountMismatch {
        layers: usize,
        sheets: usize,
    },
    InvalidOrderTable {
        reason: String,
    },
    ProfileMismatch {
        reason: String,
    },
    MissingItemTransform {
        item: String,
    },
    UnsupportedBlend {
        component: GearComponent,
        blend: i32,
    },
    UnsupportedShadowPass,
    UnsupportedColorSource {
        reason: String,
    },
    UnloadedLayerHasSheet {
        component: GearComponent,
    },
    UnsupportedComponent {
        component: GearComponent,
        reason: String,
    },
}

impl fmt::Display for GearComposeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidEquipment { reason } => write!(f, "invalid gear equipment: {reason}"),
            Self::InvalidMode { mode } => write!(f, "invalid gear animation mode {mode:?}"),
            Self::UnknownAnimation { key } => {
                write!(
                    f,
                    "gear animation {key} is not present in the class manifest"
                )
            }
            Self::UnknownItem { name } => {
                write!(f, "gear item {name:?} is not present in gear.json")
            }
            Self::UnknownUnique { name } => {
                write!(f, "unique color {name:?} is not present in gear.json")
            }
            Self::UnknownTransform { transform } => {
                write!(
                    f,
                    "gear color transform {transform:?} is not present in gear.json"
                )
            }
            Self::MissingSheet { key } => {
                write!(f, "gear class manifest has no sheet for key {key}")
            }
            Self::MissingLayerVariant {
                component,
                layer_weapon_class,
                mode,
                variant,
            } => write!(
                f,
                "no gear variant is available for component {component} in mode {mode} (layer weaponClass {layer_weapon_class}, variant {variant})"
            ),
            Self::TransparentRemap {
                component,
                source_index,
                transform,
                color_index,
            } => write!(
                f,
                "component {component} source index {source_index} remapped to transparent 0 by {transform} color {color_index}"
            ),
            Self::InvalidFrame { reason } => write!(f, "invalid gear frame: {reason}"),
            Self::BinDirectionMismatch {
                component,
                animation_directions,
                bin_directions,
            } => write!(
                f,
                "component {component} bin has {bin_directions} directions, animation needs {animation_directions}"
            ),
            Self::DirectionOutOfBounds {
                direction,
                directions,
            } => write!(
                f,
                "gear direction {direction} out of bounds for {directions} directions"
            ),
            Self::FrameOutOfBounds { frame, frames } => {
                write!(f, "gear frame {frame} out of bounds for {frames} frames")
            }
            Self::InvalidFacing { reason } => write!(f, "invalid gear facing vector: {reason}"),
            Self::EmptyComposition => write!(f, "gear composition produced no opaque pixels"),
            Self::LayerSheetCountMismatch { layers, sheets } => write!(
                f,
                "gear animation has {layers} layers but {sheets} sheets were supplied"
            ),
            Self::InvalidOrderTable { reason } => {
                write!(f, "gear order table is invalid: {reason}")
            }
            Self::ProfileMismatch { reason } => {
                write!(f, "gear class profile does not match manifest: {reason}")
            }
            Self::MissingItemTransform { item } => write!(
                f,
                "gear item {item:?} has no color transform for a requested tint"
            ),
            Self::UnsupportedBlend { component, blend } => write!(
                f,
                "layer {component} requests unsupported blend mode {blend}"
            ),
            Self::UnsupportedShadowPass => write!(
                f,
                "full gear shadow rendering pass is not implemented; shadow flags are preserved metadata"
            ),
            Self::UnsupportedColorSource { reason } => {
                write!(f, "unsupported gear color source: {reason}")
            }
            Self::UnloadedLayerHasSheet { component } => write!(
                f,
                "resolved layer {component} is unloaded (genuinely absent hand equipment) but a sheet was supplied"
            ),
            Self::UnsupportedComponent { component, reason } => {
                write!(f, "unsupported gear component {component}: {reason}")
            }
        }
    }
}

impl std::error::Error for GearComposeError {}

/// Top-level typed failure at the classic asset boundary.
#[derive(Debug)]
pub enum ClassicAssetError {
    Path(AssetPathError),
    Geometry(GeometryError),
    Manifest(ManifestError),
    MissingRequiredContent {
        path: AssetRelPath,
    },
    /// A staged source path was supplied without being requested first.
    UnexpectedSource {
        path: AssetRelPath,
    },
    /// A staged source path was supplied more than once.
    DuplicateSource {
        path: AssetRelPath,
    },
    /// A staged source path was supplied after the pack was sealed.
    SourceAfterSeal {
        path: AssetRelPath,
    },
    MissingHash {
        path: AssetRelPath,
    },
    HashMismatch {
        path: AssetRelPath,
        expected: String,
        actual: String,
    },
    MissingRetained {
        path: AssetRelPath,
    },
    SymlinkNotAllowed {
        path: AssetRelPath,
        component: String,
    },
    PathEscapesRoot {
        path: AssetRelPath,
    },
    NotRegularFile {
        path: AssetRelPath,
        kind: &'static str,
    },
    NotDirectory {
        path: AssetRelPath,
        component: String,
    },
    DimsMismatch {
        subject: String,
        expected: PixelSize,
        actual: PixelSize,
    },
    DeclaredBytesMismatch {
        subject: String,
        declared: u64,
        computed: u64,
    },
    UnverifiedPack {
        reason: String,
    },
    UnsupportedPng {
        reason: String,
    },
    InvalidPng {
        reason: String,
    },
    PngDecode {
        reason: String,
    },
    UnsupportedGearBin {
        reason: String,
    },
    GearBin(GearBinError),
    GearMetadata(GearMetadataError),
    GearCompose(GearComposeError),
    LimitExceeded {
        subject: String,
        limit: u64,
        actual: u64,
    },
    Io {
        path: String,
        source: std::io::Error,
    },
}

impl fmt::Display for ClassicAssetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Path(error) => write!(f, "asset path error: {error}"),
            Self::Geometry(error) => write!(f, "sheet geometry error: {error}"),
            Self::Manifest(error) => write!(f, "manifest error: {error}"),
            Self::MissingRequiredContent { path } => {
                write!(f, "required classic asset is missing: {path}")
            }
            Self::UnexpectedSource { path } => {
                write!(f, "staged source {path} was not requested")
            }
            Self::DuplicateSource { path } => {
                write!(f, "staged source {path} was supplied more than once")
            }
            Self::SourceAfterSeal { path } => {
                write!(f, "staged source {path} cannot be supplied after seal")
            }
            Self::MissingHash { path } => {
                write!(f, "provenance has no manifest hash for {path}")
            }
            Self::HashMismatch {
                path,
                expected,
                actual,
            } => write!(
                f,
                "source hash mismatch for {path}: expected {expected}, got {actual}"
            ),
            Self::MissingRetained { path } => {
                write!(f, "provenance retains no media group for {path}")
            }
            Self::SymlinkNotAllowed { path, component } => write!(
                f,
                "pack path {path} contains disallowed symlink component {component:?}"
            ),
            Self::PathEscapesRoot { path } => {
                write!(
                    f,
                    "pack path {path} resolves outside the canonical pack root"
                )
            }
            Self::NotRegularFile { path, kind } => {
                write!(f, "pack path {path} is not a regular file ({kind})")
            }
            Self::NotDirectory { path, component } => write!(
                f,
                "pack path {path} has non-directory component {component:?} before the file"
            ),
            Self::DimsMismatch {
                subject,
                expected,
                actual,
            } => write!(
                f,
                "dimension mismatch for {subject}: expected {}x{}, got {}x{}",
                expected.width, expected.height, actual.width, actual.height
            ),
            Self::DeclaredBytesMismatch {
                subject,
                declared,
                computed,
            } => write!(
                f,
                "declared RGBA bytes mismatch for {subject}: manifest {declared}, pages {computed}"
            ),
            Self::UnverifiedPack { reason } => {
                write!(f, "classic pack is unverified: {reason}")
            }
            Self::UnsupportedPng { reason } => {
                write!(f, "unsupported classic PNG encoding: {reason}")
            }
            Self::InvalidPng { reason } => write!(f, "invalid PNG: {reason}"),
            Self::PngDecode { reason } => write!(f, "PNG decode failed: {reason}"),
            Self::UnsupportedGearBin { reason } => {
                write!(f, "unsupported gear bin operation: {reason}")
            }
            Self::GearBin(error) => write!(f, "gear bin layout error: {error}"),
            Self::GearMetadata(error) => write!(f, "gear metadata error: {error}"),
            Self::GearCompose(error) => write!(f, "gear composition error: {error}"),
            Self::LimitExceeded {
                subject,
                limit,
                actual,
            } => write!(
                f,
                "{subject} is {actual} bytes/pixels, exceeds limit {limit}"
            ),
            Self::Io { path, source } => write!(f, "I/O failure for {path}: {source}"),
        }
    }
}

impl std::error::Error for ClassicAssetError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Path(error) => Some(error),
            Self::Geometry(error) => Some(error),
            Self::Manifest(error) => Some(error),
            Self::GearBin(error) => Some(error),
            Self::GearMetadata(error) => Some(error),
            Self::GearCompose(error) => Some(error),
            Self::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}

impl From<AssetPathError> for ClassicAssetError {
    fn from(value: AssetPathError) -> Self {
        Self::Path(value)
    }
}

impl From<GeometryError> for ClassicAssetError {
    fn from(value: GeometryError) -> Self {
        Self::Geometry(value)
    }
}

impl From<ManifestError> for ClassicAssetError {
    fn from(value: ManifestError) -> Self {
        Self::Manifest(value)
    }
}

impl From<GearBinError> for ClassicAssetError {
    fn from(value: GearBinError) -> Self {
        Self::GearBin(value)
    }
}

impl From<GearMetadataError> for ClassicAssetError {
    fn from(value: GearMetadataError) -> Self {
        Self::GearMetadata(value)
    }
}

impl From<GearComposeError> for ClassicAssetError {
    fn from(value: GearComposeError) -> Self {
        Self::GearCompose(value)
    }
}
