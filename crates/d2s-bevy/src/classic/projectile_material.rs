//! Bounded real Bevy 0.20.1 additive-material foundation for Classic
//! projectiles.
//!
//! This module is the presentation primitive only: a typed
//! [`ClassicProjectileMaterial`] (`Material2d` over Bevy's built-in Mesh2d
//! pipeline), the embedded [`projectile_material.wesl`](projectile_material.wesl)
//! fragment shader, a pure two-triangle quad geometry/mesh helper and explicit
//! preflight helpers. It does **not** integrate projectiles into the live
//! scene, pack resolver, frame cache, protocol timing, skill/UI code or host
//! apps, and it does not change the existing
//! [`super::missiles::ClassicProjectileMaterialRuntime::TypedAbsent`]
//! classification produced by the earlier preparation layer. This foundation
//! therefore makes no "projectiles are integrated/ready" claim.
//!
//! # Exact blend specialization (evidence)
//!
//! The Classic source uploads projectile pages with
//! `premultiply-alpha-on-upload` and maps `blend: "add"` (the plain `add`
//! entry, not `add-npm`, because the texture is premultiplied on upload) to
//! `gl.blendFunc(ONE, ONE)` with the default `FUNC_ADD` equation. Both color
//! and alpha channels therefore use `(One, One, Add)`.
//!
//! Bevy 0.20.1 has only `AlphaMode2d::{Opaque, Mask, Blend}`. `Blend` selects
//! the transparent sorted 2D phase with `depth_write_enabled = false` and
//! makes `Mesh2dPipeline` emit `BlendState::ALPHA_BLENDING`. That generic
//! alpha state is not the source additive state. [`ClassicProjectileMaterial`]
//! therefore returns [`AlphaMode2d::Blend`] for phase/depth routing and
//! overrides `descriptor.fragment.targets[0].blend` in
//! [`Material2d::specialize`] with the explicit
//! [`super::missiles::source_additive_blend_state`] (`ONE/ONE/Add` for color
//! and alpha). If the descriptor does not expose the single expected color
//! target, specialization fails closed with a typed
//! `SpecializedMeshPipelineError` instead of leaving alpha blending active.
//! No `ColorMaterial`, sprite, `ALPHA_BLENDING` fallback or optional/additive
//! approximation is used.
//!
//! # Color space, texture format and sampler policy
//!
//! The source pages in this bounded scope are 8-bit indexed RGBA PNGs decoded
//! straight into RGBA8 (no sRGB decode). For the three verified source
//! projectile pages the decoded alpha is binary (`0`/`255`) and alpha-zero
//! pixels have RGB `(0, 0, 0)`, so the source's premultiply-on-upload is a
//! byte identity for those pages. This is a verified property of those pages,
//! not a general license to reinterpret arbitrary textures; an upstream asset
//! preflight must keep proving it.
//!
//! The material requires a prepared source page `Image` whose
//! [`Image::texture_descriptor`] format is exactly [`TextureFormat::Rgba8Unorm`]
//! (not `Rgba8UnormSrgb`), 2D with one array layer, one mip level, one sample,
//! `TEXTURE_BINDING` usage and complete RGBA8 pixel bytes. Its effective
//! texture view must be the full single-layer/single-mip `Rgba8Unorm` `D2`
//! view: `texture_view_descriptor: None` (the normal `Image::new` state) and
//! a strictly equivalent full-view descriptor pass, while dimension, format,
//! aspect, mip/array range or usage overrides that would change the effective
//! sampled resource are rejected with typed errors. Its effective sampler
//! must be `ImageSampler::Descriptor` equal to
//! `ImageSamplerDescriptor::linear()` in every field; host defaults,
//! comparison samplers (`compare: Some`), anisotropy, border colors, LOD,
//! address-mode or filter differences are typed preflight failures.
//! [`validate_classic_projectile_source_image`] rejects every unsupported
//! format, view or sampler with a typed error; it never silently reinterprets
//! bytes. The material's texture field is a required `Handle<Image>` (not
//! `Option`), so a missing image can never fall back to Bevy's white
//! `FallbackImage`; it waits with `AsBindGroupError::RetryNextUpdate` instead.
//!
//! Because the source uploads unorm/raw 8-bit values and blends without an
//! sRGB decode, the intended camera composition policy is an explicit
//! [`CompositingSpace::Srgb`] on the `Camera2d`: in Bevy 0.20.1 that selects
//! the `Rgba8Unorm` LDR main texture and the `SRGB_OUTPUT` shader def. This
//! fragment shader deliberately **ignores** `SRGB_OUTPUT` and returns the raw
//! texture sample, matching the raw source unorm path rather than a
//! linear-to-sRGB conversion. A default `Camera2d` (no `CompositingSpace`
//! component) resolves to linear compositing and an `Rgba8UnormSrgb` target,
//! which is a different GPU path; [`validate_classic_projectile_compositing_space`]
//! rejects an absent/linear/Oklab space. The parent owns the actual camera
//! change: adding `CompositingSpace::Srgb` to the shared live camera also
//! changes existing floor/hero alpha-edge compositing, so it requires GPU
//! comparison against the current baseline, not just an inherited code
//! assumption. This module does not modify any camera or actor pipeline. The
//! existing `ClassicProjectileSourceColorSpace::UnresolvedNotModeled` value in
//! `missiles.rs` remains unchanged; compiled pipeline facts here are not GPU
//! color proof, and "Rgba8Unorm + CompositingSpace::Srgb" is not claimed as
//! source-exact until native/WebGL2 frame comparison is performed.
//!
//! # Geometry contract
//!
//! [`classic_projectile_quad_geometry`] builds a two-triangle quad from an
//! existing validated [`SourceRef`] and page [`PixelSize`]. World units are
//! logical pixels (`1` unit per pixel). Vertex positions are anchored at the
//! frame's `originX`/`originY` (the source sprite anchor) in Y-up Bevy
//! coordinates: `local_x = logical_x - origin_x` and
//! `local_y = origin_y - logical_y`. The origin may lie outside the frame;
//! for example Fire's `originY = 76` with `height = 66` yields local
//! `y` in `[10, 76]` and is preserved, never clamped. The parent transforms
//! the entity to the accepted projectile anchor with the existing placement
//! helpers (`logical_to_bevy_translation`/`sprite_bevy_translation`) and
//! configures its depth plane `z` consistently; this helper sets `z = 0` and
//! never invents a facing, turn, direction row, frame selection or time step.
//! UVs cover the exact source rect on the page using Bevy's top-left UV
//! origin, with no flip or rotation. Coordinates are checked for finiteness,
//! zero/overflowing dimensions and exact `f32` pixel representability before
//! any mesh is returned; failure is a typed
//! [`ClassicProjectileQuadError`] and leaves no partial asset or entity.
//!
//! # Registration and lifecycle
//!
//! [`register_classic_projectile_material`] is the explicit windowed-only
//! registration helper: it rejects a headless/incomplete `App` with typed
//! [`ClassicProjectileMaterialInitError::MissingResources`] instead of
//! panicking inside Bevy asset APIs, then embeds
//! `projectile_material.wesl` and adds
//! `Material2dPlugin::<ClassicProjectileMaterial>::default()`. Call it only
//! after `AssetPlugin` and `RenderPlugin` have initialized `AssetServer`,
//! `EmbeddedAssetRegistry`, `Assets<Shader>` and the `RenderApp` sub-app. It
//! creates no GPU resources itself and never substitutes a fake render app.
//! The parent owns bounded page/frame asset caches and must remove its
//! material/image/mesh assets when retiring frames or scenes; this module
//! owns no global storage, mutex or unbounded cache.
//!
//! Nothing here reads a clock, timer, RNG, input, camera facing, protocol
//! frame stream or authoritative state, and it cannot authorize saves.

use std::fmt;

use bevy::asset::io::embedded::EmbeddedAssetRegistry;
use bevy::asset::{
    AssetPath, AssetServer, Assets, Handle, RenderAssetUsages, embedded_asset, embedded_path,
};
use bevy::camera::CompositingSpace;
use bevy::image::{Image, ImageSampler, ImageSamplerDescriptor};
use bevy::mesh::{Indices, Mesh, MeshVertexAttribute, MeshVertexBufferLayoutRef, VertexFormat};
use bevy::prelude::*;
use bevy::render::RenderApp;
use bevy::render::render_resource::{
    AsBindGroup, PrimitiveTopology, RenderPipelineDescriptor, SpecializedMeshPipelineError,
    TextureAspect, TextureDimension, TextureFormat, TextureUsages, TextureViewDimension,
};
use bevy::shader::{Shader, ShaderRef};
use bevy::sprite_render::{
    AlphaMode2d, Material2d, Material2dKey, Material2dPipeline, Material2dPlugin,
};
use d2s_classic_assets::GeometryError;
use d2s_classic_assets::geometry::{FrameBox, PixelSize, SourceRef, URect};

use super::missiles::source_additive_blend_state;

/// Required GPU texture format for raw decoded source projectile pages.
pub const CLASSIC_PROJECTILE_SOURCE_TEXTURE_FORMAT: TextureFormat = TextureFormat::Rgba8Unorm;

/// Required camera compositing space for the raw-source encoded-space
/// `ONE/ONE/Add` blend policy.
pub const CLASSIC_PROJECTILE_REQUIRED_COMPOSITING_SPACE: CompositingSpace = CompositingSpace::Srgb;

/// Maximum supported frame/page pixel extent and origin-relative coordinate
/// magnitude (`2^24`), the largest magnitude at which every integer pixel
/// coordinate is exactly representable as `f32`.
pub const MAX_CLASSIC_PROJECTILE_QUAD_EXTENT: u32 = 1 << 24;

/// Real Bevy 0.20.1 `Material2d` asset for one preflighted Classic projectile
/// page image.
///
/// The only material input is the required source-page texture handle. The
/// handle must come from a verified prepared source page (see
/// [`validate_classic_projectile_source_image`]); it is never loaded from an
/// arbitrary path or guessed kind here.
#[derive(Asset, TypePath, AsBindGroup, Clone, Debug)]
pub struct ClassicProjectileMaterial {
    /// Required source page image (`Rgba8Unorm`, explicit linear sampler).
    /// Not optional so a missing/invalid handle cannot fall back to Bevy's
    /// white fallback image.
    #[texture(1)]
    #[sampler(2)]
    pub texture: Handle<Image>,
}

impl ClassicProjectileMaterial {
    /// Construct the material from an already prepared source-page handle.
    ///
    /// Passing `Handle::default()` or another unverified handle bypasses that
    /// precondition; it must not be used as a fallback image.
    pub fn from_texture(texture: Handle<Image>) -> Self {
        Self { texture }
    }
}

impl Material2d for ClassicProjectileMaterial {
    fn fragment_shader() -> ShaderRef {
        ShaderRef::Path(projectile_material_shader_path())
    }

    /// Routes the material through the sorted transparent 2D phase
    /// (`depth_write_enabled = false`). [`Self::specialize`] then replaces
    /// the generic `ALPHA_BLENDING` state with the exact source
    /// `ONE/ONE/Add` blend state for both color and alpha.
    fn alpha_mode(&self) -> AlphaMode2d {
        AlphaMode2d::Blend
    }

    fn specialize(
        _pipeline: &Material2dPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        layout: &MeshVertexBufferLayoutRef,
        _key: Material2dKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        let Some(fragment) = descriptor.fragment.as_mut() else {
            return Err(missing_blend_target_error(layout));
        };
        if fragment.targets.len() != 1 {
            return Err(missing_blend_target_error(layout));
        }
        let Some(target) = fragment.targets[0].as_mut() else {
            return Err(missing_blend_target_error(layout));
        };
        // Preserve the Mesh2d target format and write mask; only the blend
        // state is specialized to the explicit source additive components.
        target.blend = Some(source_additive_blend_state());
        Ok(())
    }
}

fn projectile_material_shader_path() -> AssetPath<'static> {
    AssetPath::from_path_buf(embedded_path!("projectile_material.wesl")).with_source("embedded")
}

/// Bevy 0.20.1's `SpecializedMeshPipelineError` only exposes
/// `MissingVertexAttribute`; fail closed with that real typed error rather
/// than silently leaving generic alpha blending in place if the expected
/// single Mesh2d color target is absent. The sentinel attribute id is absent
/// from every mesh built here.
fn missing_blend_target_error(layout: &MeshVertexBufferLayoutRef) -> SpecializedMeshPipelineError {
    const SENTINEL: MeshVertexAttribute = MeshVertexAttribute::new(
        "ClassicProjectileAdditiveBlendTargetRequired",
        u64::MAX,
        VertexFormat::Float32,
    );
    match layout.0.get_layout(&[SENTINEL.at_shader_location(0)]) {
        Err(error) => SpecializedMeshPipelineError::MissingVertexAttribute(error),
        Ok(_) => panic!("Classic projectile blend-target sentinel attribute unexpectedly present"),
    }
}

/// Typed registration failure for
/// [`register_classic_projectile_material`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClassicProjectileMaterialInitError {
    /// A required windowed-composition resource is missing. `resource` names
    /// the concrete resource/sub-app (`"AssetServer"`,
    /// `"EmbeddedAssetRegistry"`, `"Assets<Shader>"` or `"RenderApp"`).
    MissingResources { resource: &'static str },
    /// `Material2dPlugin<ClassicProjectileMaterial>` was already registered;
    /// adding it again would panic inside Bevy's plugin registry.
    AlreadyRegistered,
}

impl fmt::Display for ClassicProjectileMaterialInitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingResources { resource } => write!(
                f,
                "cannot register Classic projectile material without windowed composition resource {resource}"
            ),
            Self::AlreadyRegistered => {
                write!(
                    f,
                    "Classic projectile material plugin is already registered"
                )
            }
        }
    }
}

impl std::error::Error for ClassicProjectileMaterialInitError {}

/// Register the embedded projectile fragment shader and
/// `Material2dPlugin<ClassicProjectileMaterial>` on a windowed `App`.
///
/// Preconditions: `AssetPlugin` and `RenderPlugin` have run on `app`, so
/// `AssetServer`, `EmbeddedAssetRegistry`, `Assets<Shader>` and the
/// `RenderApp` sub-app exist. Missing preconditions return typed
/// [`ClassicProjectileMaterialInitError::MissingResources`] without panicking
/// and without creating a fake render app. Headless tests must not call this
/// as a substitute for GPU composition; only the parent windowed app builders
/// compose this plugin.
pub fn register_classic_projectile_material(
    app: &mut App,
) -> Result<(), ClassicProjectileMaterialInitError> {
    if app.world().get_resource::<AssetServer>().is_none() {
        return Err(ClassicProjectileMaterialInitError::MissingResources {
            resource: "AssetServer",
        });
    }
    if app
        .world()
        .get_resource::<EmbeddedAssetRegistry>()
        .is_none()
    {
        return Err(ClassicProjectileMaterialInitError::MissingResources {
            resource: "EmbeddedAssetRegistry",
        });
    }
    if app.world().get_resource::<Assets<Shader>>().is_none() {
        return Err(ClassicProjectileMaterialInitError::MissingResources {
            resource: "Assets<Shader>",
        });
    }
    if app.get_sub_app(RenderApp).is_none() {
        return Err(ClassicProjectileMaterialInitError::MissingResources {
            resource: "RenderApp",
        });
    }
    if app.is_plugin_added::<Material2dPlugin<ClassicProjectileMaterial>>() {
        return Err(ClassicProjectileMaterialInitError::AlreadyRegistered);
    }
    embedded_asset!(app, "projectile_material.wesl");
    app.add_plugins(Material2dPlugin::<ClassicProjectileMaterial>::default());
    Ok(())
}

/// Typed validation failure for a prepared projectile source page `Image`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClassicProjectileSourceImageError {
    /// Texture format is not exactly
    /// [`CLASSIC_PROJECTILE_SOURCE_TEXTURE_FORMAT`] (`Rgba8Unorm`). In
    /// particular `Rgba8UnormSrgb` is rejected rather than reinterpreting raw
    /// source values.
    FormatMismatch { actual: TextureFormat },
    /// Texture is not 2D.
    DimensionMismatch { actual: TextureDimension },
    /// Texture is an array/cube/volume rather than one single 2D layer.
    ArrayLayersNotSingle { actual: u32 },
    /// Texture has zero width or height.
    ZeroDimension { width: u32, height: u32 },
    /// Width or height exceeds [`MAX_CLASSIC_PROJECTILE_QUAD_EXTENT`].
    DimensionTooLarge { width: u32, height: u32, max: u32 },
    /// Texture has mip levels beyond level 0; source pages are sampled raw
    /// without mip selection.
    MipLevelsNotSingle { actual: u32 },
    /// Image has no CPU pixel bytes.
    MissingPixelData,
    /// Pixel bytes are not the exact `width * height * 4` RGBA8 length.
    PixelDataLengthMismatch { expected: u64, actual: usize },
    /// Base texture sample count is not 1; the filtering 2D binding requires a
    /// single-sampled texture.
    SampleCountNotSingle { actual: u32 },
    /// Base texture usage does not include `TextureUsages::TEXTURE_BINDING`.
    TextureUsageMissingSampling,
    /// Texture-view format override resolves to a format other than raw
    /// `Rgba8Unorm`, even if the base texture permitted that view format.
    ViewFormatUnsupported { actual: TextureFormat },
    /// Texture-view dimension override is not `TextureViewDimension::D2` for
    /// the shader's `texture_2d<f32>` binding.
    ViewDimensionUnsupported { actual: TextureViewDimension },
    /// Texture-view usage override excludes texture sampling or is not a
    /// subset of the base texture usage.
    ViewUsageUnsupported { actual: TextureUsages },
    /// Texture-view aspect override is not `TextureAspect::All`.
    ViewAspectUnsupported { actual: TextureAspect },
    /// Texture-view mip override does not address the complete single mip 0.
    ViewMipRangeUnsupported {
        base_mip_level: u32,
        mip_level_count: Option<u32>,
    },
    /// Texture-view array override does not address the complete single layer 0.
    ViewArrayRangeUnsupported {
        base_array_layer: u32,
        array_layer_count: Option<u32>,
    },
    /// Sampler is not an explicit linear descriptor equal to
    /// [`ImageSamplerDescriptor::linear`]; host-default samplers and altered
    /// effective sampler fields are rejected.
    SamplerNotLinear { reason: &'static str },
}

impl fmt::Display for ClassicProjectileSourceImageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::FormatMismatch { actual } => write!(
                f,
                "projectile source image format must be Rgba8Unorm, got {actual:?}"
            ),
            Self::DimensionMismatch { actual } => {
                write!(f, "projectile source image must be 2D, got {actual:?}")
            }
            Self::ArrayLayersNotSingle { actual } => {
                write!(
                    f,
                    "projectile source image must have one layer, got {actual}"
                )
            }
            Self::ZeroDimension { width, height } => {
                write!(
                    f,
                    "projectile source image has zero dimension {width}x{height}"
                )
            }
            Self::DimensionTooLarge { width, height, max } => write!(
                f,
                "projectile source image {width}x{height} exceeds maximum extent {max}"
            ),
            Self::MipLevelsNotSingle { actual } => {
                write!(
                    f,
                    "projectile source image must have one mip level, got {actual}"
                )
            }
            Self::MissingPixelData => {
                write!(
                    f,
                    "projectile source image has no prepared RGBA8 pixel data"
                )
            }
            Self::PixelDataLengthMismatch { expected, actual } => write!(
                f,
                "projectile source image has {actual} pixel bytes, expected {expected}"
            ),
            Self::SampleCountNotSingle { actual } => write!(
                f,
                "projectile source image sample_count must be 1, got {actual}"
            ),
            Self::TextureUsageMissingSampling => write!(
                f,
                "projectile source image texture usage does not include TEXTURE_BINDING"
            ),
            Self::ViewFormatUnsupported { actual } => write!(
                f,
                "projectile source image texture view format {actual:?} is not raw Rgba8Unorm"
            ),
            Self::ViewDimensionUnsupported { actual } => write!(
                f,
                "projectile source image texture view dimension {actual:?} is not D2"
            ),
            Self::ViewUsageUnsupported { actual } => write!(
                f,
                "projectile source image texture view usage {actual:?} is not a sampling-capable subset of base usage"
            ),
            Self::ViewAspectUnsupported { actual } => write!(
                f,
                "projectile source image texture view aspect {actual:?} is not All"
            ),
            Self::ViewMipRangeUnsupported {
                base_mip_level,
                mip_level_count,
            } => write!(
                f,
                "projectile source image texture view mip range base {base_mip_level} count {mip_level_count:?} is not the complete single mip 0"
            ),
            Self::ViewArrayRangeUnsupported {
                base_array_layer,
                array_layer_count,
            } => write!(
                f,
                "projectile source image texture view array range base {base_array_layer} count {array_layer_count:?} is not the complete single layer 0"
            ),
            Self::SamplerNotLinear { reason } => {
                write!(
                    f,
                    "projectile source image sampler must be explicit linear: {reason}"
                )
            }
        }
    }
}

impl std::error::Error for ClassicProjectileSourceImageError {}

/// Validate that `image` is exactly the prepared source-page texture this
/// material's raw-sample shader expects: `Rgba8Unorm`, 2D, one layer, one mip
/// level, complete RGBA8 bytes, bounded extent and explicit linear sampler.
pub fn validate_classic_projectile_source_image(
    image: &Image,
) -> Result<(), ClassicProjectileSourceImageError> {
    let descriptor = &image.texture_descriptor;
    if descriptor.format != CLASSIC_PROJECTILE_SOURCE_TEXTURE_FORMAT {
        return Err(ClassicProjectileSourceImageError::FormatMismatch {
            actual: descriptor.format,
        });
    }
    if descriptor.dimension != TextureDimension::D2 {
        return Err(ClassicProjectileSourceImageError::DimensionMismatch {
            actual: descriptor.dimension,
        });
    }
    if descriptor.size.depth_or_array_layers != 1 {
        return Err(ClassicProjectileSourceImageError::ArrayLayersNotSingle {
            actual: descriptor.size.depth_or_array_layers,
        });
    }
    let width = descriptor.size.width;
    let height = descriptor.size.height;
    if width == 0 || height == 0 {
        return Err(ClassicProjectileSourceImageError::ZeroDimension { width, height });
    }
    if width > MAX_CLASSIC_PROJECTILE_QUAD_EXTENT || height > MAX_CLASSIC_PROJECTILE_QUAD_EXTENT {
        return Err(ClassicProjectileSourceImageError::DimensionTooLarge {
            width,
            height,
            max: MAX_CLASSIC_PROJECTILE_QUAD_EXTENT,
        });
    }
    if descriptor.mip_level_count != 1 {
        return Err(ClassicProjectileSourceImageError::MipLevelsNotSingle {
            actual: descriptor.mip_level_count,
        });
    }
    if descriptor.sample_count != 1 {
        return Err(ClassicProjectileSourceImageError::SampleCountNotSingle {
            actual: descriptor.sample_count,
        });
    }
    if !descriptor.usage.contains(TextureUsages::TEXTURE_BINDING) {
        return Err(ClassicProjectileSourceImageError::TextureUsageMissingSampling);
    }
    validate_classic_projectile_texture_view(image)?;
    let expected = u64::from(width)
        .checked_mul(u64::from(height))
        .and_then(|pixels| pixels.checked_mul(4))
        .ok_or(ClassicProjectileSourceImageError::DimensionTooLarge {
            width,
            height,
            max: MAX_CLASSIC_PROJECTILE_QUAD_EXTENT,
        })?;
    let Some(data) = &image.data else {
        return Err(ClassicProjectileSourceImageError::MissingPixelData);
    };
    match usize::try_from(expected) {
        Ok(expected_len) if data.len() == expected_len => {}
        _ => {
            return Err(ClassicProjectileSourceImageError::PixelDataLengthMismatch {
                expected,
                actual: data.len(),
            });
        }
    }
    validate_classic_projectile_sampler(&image.sampler)?;
    Ok(())
}

/// Validate the effective texture view created from `image`.
///
/// `texture_view_descriptor: None` (the normal `Image::new` state used by the
/// prepared source pages) creates Bevy's default full 2D single-layer view in
/// the base `Rgba8Unorm` format and is accepted. An explicit descriptor is
/// accepted only when every field resolves to that same full raw `Rgba8Unorm`
/// `D2` view: a single mip at base 0, a single array layer at base 0,
/// `TextureAspect::All`, and a view usage that keeps `TEXTURE_BINDING` within
/// the base texture usage. The descriptor's debug `label` does not alter the
/// GPU view and is ignored. Format, dimension, aspect, mip/array range or
/// usage overrides that change the effective resource fail closed with typed
/// errors rather than bypassing the base descriptor checks.
fn validate_classic_projectile_texture_view(
    image: &Image,
) -> Result<(), ClassicProjectileSourceImageError> {
    let descriptor = &image.texture_descriptor;
    let Some(view) = image.texture_view_descriptor.as_ref() else {
        return Ok(());
    };
    if let Some(format) = view.format
        && format != CLASSIC_PROJECTILE_SOURCE_TEXTURE_FORMAT
    {
        return Err(ClassicProjectileSourceImageError::ViewFormatUnsupported { actual: format });
    }
    if let Some(dimension) = view.dimension
        && dimension != TextureViewDimension::D2
    {
        return Err(
            ClassicProjectileSourceImageError::ViewDimensionUnsupported { actual: dimension },
        );
    }
    if let Some(usage) = view.usage
        && (!usage.contains(TextureUsages::TEXTURE_BINDING) || !descriptor.usage.contains(usage))
    {
        return Err(ClassicProjectileSourceImageError::ViewUsageUnsupported { actual: usage });
    }
    if view.aspect != TextureAspect::All {
        return Err(ClassicProjectileSourceImageError::ViewAspectUnsupported {
            actual: view.aspect,
        });
    }
    if view.base_mip_level != 0 || !matches!(view.mip_level_count, None | Some(1)) {
        return Err(ClassicProjectileSourceImageError::ViewMipRangeUnsupported {
            base_mip_level: view.base_mip_level,
            mip_level_count: view.mip_level_count,
        });
    }
    if view.base_array_layer != 0 || !matches!(view.array_layer_count, None | Some(1)) {
        return Err(
            ClassicProjectileSourceImageError::ViewArrayRangeUnsupported {
                base_array_layer: view.base_array_layer,
                array_layer_count: view.array_layer_count,
            },
        );
    }
    Ok(())
}

/// Validate the effective sampler against the exact
/// [`ImageSamplerDescriptor::linear()`] policy. The material's
/// `#[sampler(2)]` declares a filtering sampler, so comparison samplers
/// (`compare: Some`) and every other non-linear descriptor field are rejected
/// before GPU bind-group validation.
fn validate_classic_projectile_sampler(
    sampler: &ImageSampler,
) -> Result<(), ClassicProjectileSourceImageError> {
    let ImageSampler::Descriptor(sampler) = sampler else {
        return Err(ClassicProjectileSourceImageError::SamplerNotLinear {
            reason: "host-default sampler is not an explicit linear sampler",
        });
    };
    let expected = ImageSamplerDescriptor::linear();
    if sampler.mag_filter != expected.mag_filter {
        return Err(ClassicProjectileSourceImageError::SamplerNotLinear {
            reason: "magnification filter is not linear",
        });
    }
    if sampler.min_filter != expected.min_filter {
        return Err(ClassicProjectileSourceImageError::SamplerNotLinear {
            reason: "minification filter is not linear",
        });
    }
    if sampler.mipmap_filter != expected.mipmap_filter {
        return Err(ClassicProjectileSourceImageError::SamplerNotLinear {
            reason: "mipmap filter is not linear",
        });
    }
    if sampler.address_mode_u != expected.address_mode_u {
        return Err(ClassicProjectileSourceImageError::SamplerNotLinear {
            reason: "address_mode_u is not ClampToEdge",
        });
    }
    if sampler.address_mode_v != expected.address_mode_v {
        return Err(ClassicProjectileSourceImageError::SamplerNotLinear {
            reason: "address_mode_v is not ClampToEdge",
        });
    }
    if sampler.address_mode_w != expected.address_mode_w {
        return Err(ClassicProjectileSourceImageError::SamplerNotLinear {
            reason: "address_mode_w is not ClampToEdge",
        });
    }
    if sampler.lod_min_clamp != expected.lod_min_clamp {
        return Err(ClassicProjectileSourceImageError::SamplerNotLinear {
            reason: "lod_min_clamp is not 0.0",
        });
    }
    if sampler.lod_max_clamp != expected.lod_max_clamp {
        return Err(ClassicProjectileSourceImageError::SamplerNotLinear {
            reason: "lod_max_clamp is not 32.0",
        });
    }
    if sampler.compare != expected.compare {
        return Err(ClassicProjectileSourceImageError::SamplerNotLinear {
            reason: "compare must be None for a filtering (non-comparison) sampler",
        });
    }
    if sampler.anisotropy_clamp != expected.anisotropy_clamp {
        return Err(ClassicProjectileSourceImageError::SamplerNotLinear {
            reason: "anisotropy_clamp is not 1",
        });
    }
    if sampler.border_color != expected.border_color {
        return Err(ClassicProjectileSourceImageError::SamplerNotLinear {
            reason: "border_color must be None",
        });
    }
    if sampler != &expected {
        return Err(ClassicProjectileSourceImageError::SamplerNotLinear {
            reason: "sampler descriptor must equal ImageSamplerDescriptor::linear()",
        });
    }
    Ok(())
}

/// Typed failure for camera compositing-space preflight.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClassicProjectileCompositingSpaceError {
    /// No [`CompositingSpace`] component was present; Bevy's default
    /// `Camera2d` resolves to linear compositing.
    MissingCompositingSpace,
    /// Explicit [`CompositingSpace::Linear`] was requested.
    LinearCompositingSpace,
    /// [`CompositingSpace::Oklab`] was requested.
    OklabCompositingSpace,
}

impl fmt::Display for ClassicProjectileCompositingSpaceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingCompositingSpace => write!(
                f,
                "projectile raw-sample policy requires explicit CompositingSpace::Srgb; component is absent"
            ),
            Self::LinearCompositingSpace => write!(
                f,
                "projectile raw-sample policy requires CompositingSpace::Srgb, not Linear"
            ),
            Self::OklabCompositingSpace => write!(
                f,
                "projectile raw-sample policy requires CompositingSpace::Srgb, not Oklab"
            ),
        }
    }
}

impl std::error::Error for ClassicProjectileCompositingSpaceError {}

/// Validate an explicit camera [`CompositingSpace`] against the raw-source
/// encoded-space policy. `None` is rejected because an unconfigured
/// `Camera2d` resolves to linear compositing in Bevy 0.20.1.
pub fn validate_classic_projectile_compositing_space(
    space: Option<CompositingSpace>,
) -> Result<CompositingSpace, ClassicProjectileCompositingSpaceError> {
    match space {
        Some(CompositingSpace::Srgb) => Ok(CLASSIC_PROJECTILE_REQUIRED_COMPOSITING_SPACE),
        None => Err(ClassicProjectileCompositingSpaceError::MissingCompositingSpace),
        Some(CompositingSpace::Linear) => {
            Err(ClassicProjectileCompositingSpaceError::LinearCompositingSpace)
        }
        Some(CompositingSpace::Oklab) => {
            Err(ClassicProjectileCompositingSpaceError::OklabCompositingSpace)
        }
    }
}

/// Pure two-triangle quad geometry anchored at a frame's source origin.
///
/// Positions are in Y-up Bevy logical pixels relative to the frame anchor
/// (`1` unit per source pixel), with `z = 0`. UVs use Bevy's top-left texture
/// origin. Indices form two CCW triangles matching Bevy's standard rectangle
/// winding order: `[0, 1, 2, 0, 2, 3]`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClassicProjectileQuadGeometry {
    /// Vertex positions relative to the frame anchor, in Y-up pixels:
    /// top-right, top-left, bottom-left, bottom-right.
    pub positions: [[f32; 3]; 4],
    /// Vertex UVs corresponding to `positions`, top-left image origin.
    pub uvs: [[f32; 2]; 4],
    /// Two-triangle index list (`0,1,2` and `0,2,3`).
    pub indices: [u32; 6],
}

impl ClassicProjectileQuadGeometry {
    /// Build the standard two-triangle `Mesh2d` mesh for these vertices.
    pub fn mesh(&self) -> Mesh {
        let mut mesh = Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::default(),
        );
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, self.positions.to_vec());
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, self.uvs.to_vec());
        mesh.insert_indices(Indices::U32(self.indices.to_vec()));
        mesh
    }
}

/// Typed geometry failure for [`classic_projectile_quad_geometry`] and
/// [`classic_projectile_quad_mesh`].
#[derive(Debug, Clone, PartialEq)]
pub enum ClassicProjectileQuadError {
    /// The existing frame-box validator rejected zero dimensions or RGBA area
    /// overflow.
    InvalidFrameBox(GeometryError),
    /// Page width or height is zero.
    InvalidPageSize { page_size: PixelSize },
    /// Frame/page width or height exceeds
    /// [`MAX_CLASSIC_PROJECTILE_QUAD_EXTENT`].
    DimensionTooLarge {
        subject: &'static str,
        value: u32,
        max: u32,
    },
    /// Trim rect is empty or extends outside the frame box.
    InvalidTrim { trim: URect, frame_box: FrameBox },
    /// Source rect is empty or extends outside the source page.
    SourceOutOfBounds { source: URect, page_size: PixelSize },
    /// Trim and source rect dimensions differ (the source would be stretched).
    TrimSourceSizeMismatch { trim: URect, source: URect },
    /// Origin-relative vertex coordinate exceeds the exact `f32` pixel range.
    CoordinateOutOfRange { value: i64, limit: i64 },
    /// A computed vertex coordinate or UV was not finite.
    NonFiniteCoordinate { subject: &'static str },
    /// A computed UV component fell outside the unit texture range.
    UvOutOfRange { component: &'static str, value: f32 },
}

impl fmt::Display for ClassicProjectileQuadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidFrameBox(error) => write!(f, "invalid projectile frame box: {error}"),
            Self::InvalidPageSize { page_size } => {
                write!(f, "invalid projectile page size {page_size}")
            }
            Self::DimensionTooLarge {
                subject,
                value,
                max,
            } => write!(
                f,
                "projectile {subject} {value} exceeds maximum extent {max}"
            ),
            Self::InvalidTrim { trim, frame_box } => write!(
                f,
                "projectile trim {trim:?} is not a positive rect inside frame box {frame_box:?}"
            ),
            Self::SourceOutOfBounds { source, page_size } => write!(
                f,
                "projectile source rect {source:?} exceeds page size {page_size}"
            ),
            Self::TrimSourceSizeMismatch { trim, source } => write!(
                f,
                "projectile trim {trim:?} and source {source:?} sizes differ"
            ),
            Self::CoordinateOutOfRange { value, limit } => write!(
                f,
                "projectile quad coordinate {value} exceeds exact f32 pixel limit {limit}"
            ),
            Self::NonFiniteCoordinate { subject } => {
                write!(f, "projectile quad {subject} is not finite")
            }
            Self::UvOutOfRange { component, value } => write!(
                f,
                "projectile quad UV {component} {value} is outside [0, 1]"
            ),
        }
    }
}

impl std::error::Error for ClassicProjectileQuadError {}

/// Compute anchored two-triangle quad geometry from a validated source frame
/// reference and its page pixel size.
///
/// `source.source` is the source rect on the page; `source.trim` is the
/// visible rect inside `source.frame_box`; their sizes must match. The frame
/// box origin may be outside the frame and is preserved. All failures are
/// typed [`ClassicProjectileQuadError`] values returned before any mesh or
/// entity is created.
pub fn classic_projectile_quad_geometry(
    source: SourceRef,
    page_size: PixelSize,
) -> Result<ClassicProjectileQuadGeometry, ClassicProjectileQuadError> {
    let frame_box = source.frame_box;
    frame_box
        .validate()
        .map_err(ClassicProjectileQuadError::InvalidFrameBox)?;

    for (subject, value) in [
        ("frame_width", frame_box.width),
        ("frame_height", frame_box.height),
        ("page_width", page_size.width),
        ("page_height", page_size.height),
    ] {
        if value > MAX_CLASSIC_PROJECTILE_QUAD_EXTENT {
            return Err(ClassicProjectileQuadError::DimensionTooLarge {
                subject,
                value,
                max: MAX_CLASSIC_PROJECTILE_QUAD_EXTENT,
            });
        }
    }
    if page_size.width == 0 || page_size.height == 0 {
        return Err(ClassicProjectileQuadError::InvalidPageSize { page_size });
    }
    if !frame_box.contains_trim(source.trim) {
        return Err(ClassicProjectileQuadError::InvalidTrim {
            trim: source.trim,
            frame_box,
        });
    }
    if !source.source.is_within(page_size) {
        return Err(ClassicProjectileQuadError::SourceOutOfBounds {
            source: source.source,
            page_size,
        });
    }
    if source.trim.width != source.source.width || source.trim.height != source.source.height {
        return Err(ClassicProjectileQuadError::TrimSourceSizeMismatch {
            trim: source.trim,
            source: source.source,
        });
    }

    let trim = source.trim;
    let origin_x = i64::from(frame_box.origin_x);
    let origin_y = i64::from(frame_box.origin_y);
    let x_left = i64::from(trim.x) - origin_x;
    let x_right = i64::from(trim.x) + i64::from(trim.width) - origin_x;
    let y_top = origin_y - i64::from(trim.y);
    let y_bottom = origin_y - (i64::from(trim.y) + i64::from(trim.height));

    let x_left = checked_pixel_coordinate(x_left, "x_left")?;
    let x_right = checked_pixel_coordinate(x_right, "x_right")?;
    let y_top = checked_pixel_coordinate(y_top, "y_top")?;
    let y_bottom = checked_pixel_coordinate(y_bottom, "y_bottom")?;

    let source_right =
        source
            .source
            .right()
            .ok_or(ClassicProjectileQuadError::SourceOutOfBounds {
                source: source.source,
                page_size,
            })?;
    let source_bottom =
        source
            .source
            .bottom()
            .ok_or(ClassicProjectileQuadError::SourceOutOfBounds {
                source: source.source,
                page_size,
            })?;
    let u0 = checked_uv(
        f64::from(source.source.x) / f64::from(page_size.width),
        "u0",
    )?;
    let u1 = checked_uv(f64::from(source_right) / f64::from(page_size.width), "u1")?;
    let v0 = checked_uv(
        f64::from(source.source.y) / f64::from(page_size.height),
        "v0",
    )?;
    let v1 = checked_uv(f64::from(source_bottom) / f64::from(page_size.height), "v1")?;

    let positions = [
        [x_right, y_top, 0.0],
        [x_left, y_top, 0.0],
        [x_left, y_bottom, 0.0],
        [x_right, y_bottom, 0.0],
    ];
    let uvs = [[u1, v0], [u0, v0], [u0, v1], [u1, v1]];
    if !positions
        .iter()
        .all(|position| position.iter().all(|value| value.is_finite()))
    {
        return Err(ClassicProjectileQuadError::NonFiniteCoordinate {
            subject: "vertex position",
        });
    }
    Ok(ClassicProjectileQuadGeometry {
        positions,
        uvs,
        indices: [0, 1, 2, 0, 2, 3],
    })
}

/// Build the standard two-triangle `Mesh2d` mesh for a validated source
/// frame. Validation uses [`classic_projectile_quad_geometry`] first, so
/// invalid dimensions/crops return typed errors without constructing partial
/// mesh data.
pub fn classic_projectile_quad_mesh(
    source: SourceRef,
    page_size: PixelSize,
) -> Result<Mesh, ClassicProjectileQuadError> {
    Ok(classic_projectile_quad_geometry(source, page_size)?.mesh())
}

fn checked_pixel_coordinate(
    value: i64,
    subject: &'static str,
) -> Result<f32, ClassicProjectileQuadError> {
    let limit = i64::from(MAX_CLASSIC_PROJECTILE_QUAD_EXTENT);
    if value.checked_abs().is_none_or(|abs| abs > limit) {
        return Err(ClassicProjectileQuadError::CoordinateOutOfRange { value, limit });
    }
    let value = value as f32;
    if !value.is_finite() {
        return Err(ClassicProjectileQuadError::NonFiniteCoordinate { subject });
    }
    Ok(value)
}

fn checked_uv(value: f64, component: &'static str) -> Result<f32, ClassicProjectileQuadError> {
    let value = value as f32;
    if !value.is_finite() {
        return Err(ClassicProjectileQuadError::NonFiniteCoordinate {
            subject: "vertex uv",
        });
    }
    if !(0.0..=1.0).contains(&value) {
        return Err(ClassicProjectileQuadError::UvOutOfRange { component, value });
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use bevy::asset::uuid::Uuid;
    use bevy::asset::{AssetApp, AssetId, AssetPlugin};
    use bevy::image::{
        ImageAddressMode, ImageCompareFunction, ImageFilterMode, ImageSamplerBorderColor,
        ImageSamplerDescriptor,
    };
    use bevy::material::AlphaMode;
    use bevy::mesh::{BaseMeshPipelineKey, MeshVertexBufferLayouts, VertexAttributeValues};
    use bevy::render::render_resource::{
        BindGroupLayoutDescriptor, BlendComponent, BlendFactor, BlendOperation, BlendState,
        ColorWrites, Extent3d, SpecializedMeshPipeline, TextureAspect, TextureUsages,
        TextureViewDescriptor, TextureViewDimension,
    };
    use bevy::shader::{
        ShaderCache, ShaderCacheError, ShaderCacheSource, ShaderDefVal, ShaderImport,
        ValidateShader,
    };
    use bevy::sprite_render::{Mesh2dPipeline, Mesh2dPipelineKey, alpha_mode_pipeline_key_2d};

    use super::*;
    use crate::classic::placement::{
        LogicalPoint, grid_frame_center, logical_to_bevy_translation, sprite_bevy_translation,
    };

    fn fire_frame_box() -> FrameBox {
        FrameBox::new(116, 66, 58, 76).expect("valid Fire frame box")
    }

    fn fire_source(source: URect) -> SourceRef {
        SourceRef {
            page: 0,
            source,
            trim: URect::new(0, 0, 116, 66),
            frame_box: fire_frame_box(),
        }
    }

    fn fire_page() -> PixelSize {
        PixelSize::new(580, 1056)
    }

    fn valid_source_image() -> Image {
        let mut image = Image::new(
            Extent3d {
                width: 4,
                height: 2,
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            vec![128; 4 * 2 * 4],
            TextureFormat::Rgba8Unorm,
            RenderAssetUsages::default(),
        );
        image.sampler = ImageSampler::linear();
        image
    }

    fn explicit_source_additive_state() -> BlendState {
        BlendState {
            color: BlendComponent {
                src_factor: BlendFactor::One,
                dst_factor: BlendFactor::One,
                operation: BlendOperation::Add,
            },
            alpha: BlendComponent {
                src_factor: BlendFactor::One,
                dst_factor: BlendFactor::One,
                operation: BlendOperation::Add,
            },
        }
    }

    fn fire_mesh_layout() -> (Mesh, MeshVertexBufferLayoutRef) {
        let mesh =
            classic_projectile_quad_mesh(fire_source(URect::new(0, 0, 116, 66)), fire_page())
                .expect("valid Fire quad mesh");
        let mut layouts = MeshVertexBufferLayouts::default();
        let layout = mesh.get_mesh_vertex_buffer_layout(&mut layouts);
        (mesh, layout)
    }

    fn empty_mesh2d_pipeline() -> Mesh2dPipeline {
        Mesh2dPipeline {
            view_layout: BindGroupLayoutDescriptor::default(),
            mesh_layout: BindGroupLayoutDescriptor::default(),
            shader: Handle::<Shader>::default(),
            per_object_buffer_batch_size: None,
        }
    }

    fn key_for_target(format: TextureFormat) -> Mesh2dPipelineKey {
        let mut key = Mesh2dPipelineKey::from_target_format(format);
        key.insert(Mesh2dPipelineKey::from_msaa_samples(1));
        key.insert(Mesh2dPipelineKey::BLEND_ALPHA);
        key.insert(Mesh2dPipelineKey::SRGB_COMPOSITING);
        let topology = BaseMeshPipelineKey::from_primitive_topology_and_strip_index(
            PrimitiveTopology::TriangleList,
            None,
        );
        key.insert(Mesh2dPipelineKey::from_bits_retain(topology.bits()));
        key
    }

    #[test]
    fn material_declares_required_texture_and_embedded_wesl_shader() {
        let material = ClassicProjectileMaterial::from_texture(Handle::<Image>::default());
        assert_eq!(material.texture, Handle::<Image>::default());
        assert_eq!(
            <ClassicProjectileMaterial as AsBindGroup>::label(),
            "ClassicProjectileMaterial"
        );
        let data: () = AsBindGroup::bind_group_data(&material);
        assert_eq!(data, ());
        assert!(<ClassicProjectileMaterial as AsBindGroup>::bindless_slot_count().is_none());
        assert!(<ClassicProjectileMaterial as AsBindGroup>::bindless_descriptor().is_none());
        assert_eq!(material.alpha_mode(), AlphaMode2d::Blend);
        assert!(matches!(
            <ClassicProjectileMaterial as Material2d>::vertex_shader(),
            ShaderRef::Default
        ));
        let expected_path = embedded_path!("projectile_material.wesl");
        let ShaderRef::Path(path) = <ClassicProjectileMaterial as Material2d>::fragment_shader()
        else {
            panic!("Classic projectile material must use the embedded WESL fragment shader");
        };
        assert_eq!(path.source().as_str(), Some("embedded"));
        assert_eq!(path.path(), expected_path.as_path());
        assert_eq!(path.label(), None);
        assert_eq!(
            path.to_string(),
            projectile_material_shader_path().to_string()
        );
    }

    #[test]
    fn specialize_overrides_mesh2d_alpha_blending_with_exact_one_one_add() {
        let (_mesh, layout) = fire_mesh_layout();
        let pipeline = empty_mesh2d_pipeline();
        let material = ClassicProjectileMaterial::from_texture(Handle::default());
        assert_eq!(material.alpha_mode(), AlphaMode2d::Blend);
        assert_eq!(
            alpha_mode_pipeline_key_2d(AlphaMode::from(material.alpha_mode())),
            Mesh2dPipelineKey::BLEND_ALPHA
        );

        for format in [TextureFormat::Rgba8Unorm, TextureFormat::Rgba8UnormSrgb] {
            let key = key_for_target(format);
            assert_eq!(key.target_format(), format);
            let baseline =
                <Mesh2dPipeline as SpecializedMeshPipeline>::specialize(&pipeline, key, &layout)
                    .expect("base Mesh2d specialization");
            assert_eq!(
                baseline
                    .fragment
                    .as_ref()
                    .expect("fragment state")
                    .targets
                    .len(),
                1
            );
            assert_eq!(
                baseline.fragment.as_ref().expect("fragment").targets[0]
                    .as_ref()
                    .expect("color target")
                    .blend,
                Some(BlendState::ALPHA_BLENDING),
                "Bevy's generic AlphaMode2d::Blend path uses ALPHA_BLENDING before material specialization"
            );

            let mut descriptor = baseline.clone();
            let material_pipeline = Material2dPipeline {
                mesh2d_pipeline: pipeline.clone(),
            };
            <ClassicProjectileMaterial as Material2d>::specialize(
                &material_pipeline,
                &mut descriptor,
                &layout,
                Material2dKey {
                    mesh_key: key,
                    bind_group_data: material.bind_group_data(),
                },
            )
            .expect("material specialization");

            let target = descriptor
                .fragment
                .as_ref()
                .expect("fragment state")
                .targets[0]
                .as_ref()
                .expect("color target");
            let blend = target.blend.expect("explicit additive blend state");
            assert_eq!(blend.color.src_factor, BlendFactor::One);
            assert_eq!(blend.color.dst_factor, BlendFactor::One);
            assert_eq!(blend.color.operation, BlendOperation::Add);
            assert_eq!(blend.alpha.src_factor, BlendFactor::One);
            assert_eq!(blend.alpha.dst_factor, BlendFactor::One);
            assert_eq!(blend.alpha.operation, BlendOperation::Add);
            assert_eq!(blend, explicit_source_additive_state());
            assert_eq!(blend, BlendState::ADDITIVE);
            assert_ne!(blend, BlendState::ALPHA_BLENDING);
            assert_eq!(target.format, format);
            assert_eq!(target.write_mask, ColorWrites::ALL);
            assert_eq!(
                descriptor
                    .depth_stencil
                    .as_ref()
                    .expect("Mesh2d depth state")
                    .depth_write_enabled,
                Some(false)
            );
            assert_eq!(
                descriptor.primitive.topology,
                PrimitiveTopology::TriangleList
            );
            assert_eq!(descriptor.multisample.count, 1);
        }

        let baseline = <Mesh2dPipeline as SpecializedMeshPipeline>::specialize(
            &pipeline,
            key_for_target(TextureFormat::Rgba8Unorm),
            &layout,
        )
        .expect("base Mesh2d specialization");
        assert!(
            baseline
                .vertex
                .shader_defs
                .contains(&ShaderDefVal::Bool("VERTEX_POSITIONS".into(), true))
        );
        assert!(
            baseline
                .vertex
                .shader_defs
                .contains(&ShaderDefVal::Bool("VERTEX_UVS".into(), true))
        );
        assert!(
            baseline
                .fragment
                .as_ref()
                .expect("fragment")
                .shader_defs
                .contains(&ShaderDefVal::Bool("SRGB_OUTPUT".into(), true))
        );
        let buffers = &baseline.vertex.buffers;
        assert_eq!(buffers.len(), 1);
        assert_eq!(buffers[0].array_stride, 20);
        assert_eq!(buffers[0].attributes.len(), 2);
        assert_eq!(buffers[0].attributes[0].shader_location, 0);
        assert_eq!(buffers[0].attributes[0].format, VertexFormat::Float32x3);
        assert_eq!(buffers[0].attributes[1].shader_location, 2);
        assert_eq!(buffers[0].attributes[1].format, VertexFormat::Float32x2);
    }

    fn assert_missing_target_error(
        layout: &MeshVertexBufferLayoutRef,
        pipeline: &Mesh2dPipeline,
        key: Mesh2dPipelineKey,
        baseline: &RenderPipelineDescriptor,
        mutate: fn(&mut RenderPipelineDescriptor),
    ) {
        let mut descriptor = baseline.clone();
        mutate(&mut descriptor);
        let before = descriptor.clone();
        let material_pipeline = Material2dPipeline {
            mesh2d_pipeline: pipeline.clone(),
        };
        let result = <ClassicProjectileMaterial as Material2d>::specialize(
            &material_pipeline,
            &mut descriptor,
            layout,
            Material2dKey {
                mesh_key: key,
                bind_group_data: (),
            },
        );
        assert!(matches!(
            result,
            Err(SpecializedMeshPipelineError::MissingVertexAttribute(_))
        ));
        assert_eq!(
            descriptor, before,
            "failed specialization must not mutate descriptor"
        );
    }

    #[test]
    fn specialize_fails_closed_when_expected_color_target_is_missing() {
        let (_mesh, layout) = fire_mesh_layout();
        let pipeline = empty_mesh2d_pipeline();
        let key = key_for_target(TextureFormat::Rgba8Unorm);
        let baseline =
            <Mesh2dPipeline as SpecializedMeshPipeline>::specialize(&pipeline, key, &layout)
                .expect("base Mesh2d specialization");

        let cases: [fn(&mut RenderPipelineDescriptor); 4] = [
            |descriptor| descriptor.fragment = None,
            |descriptor| {
                if let Some(fragment) = descriptor.fragment.as_mut() {
                    fragment.targets.clear();
                }
            },
            |descriptor| {
                if let Some(fragment) = descriptor.fragment.as_mut() {
                    fragment.targets = vec![None];
                }
            },
            |descriptor| {
                if let Some(fragment) = descriptor.fragment.as_mut() {
                    fragment.targets.push(None);
                }
            },
        ];
        for mutate in cases {
            assert_missing_target_error(&layout, &pipeline, key, &baseline, mutate);
        }
    }

    #[test]
    fn fire_geometry_matches_anchor_and_existing_placement_helpers() {
        let frame_box = fire_frame_box();
        let source = fire_source(URect::new(232, 66, 116, 66));
        let geometry = classic_projectile_quad_geometry(source, fire_page()).expect("geometry");
        assert_eq!(geometry.indices, [0, 1, 2, 0, 2, 3]);
        assert_eq!(
            geometry.positions,
            [
                [58.0, 76.0, 0.0],
                [-58.0, 76.0, 0.0],
                [-58.0, 10.0, 0.0],
                [58.0, 10.0, 0.0],
            ]
        );
        assert_eq!(
            geometry.uvs,
            [
                [0.6, 66.0 / 1056.0],
                [0.4, 66.0 / 1056.0],
                [0.4, 132.0 / 1056.0],
                [0.6, 132.0 / 1056.0],
            ]
        );
        assert!(
            geometry
                .positions
                .iter()
                .all(|position| position.iter().all(|value| value.is_finite()))
        );
        assert!(
            geometry.positions[2][1] > 0.0,
            "originY > height is preserved, never clamped"
        );

        let anchor = LogicalPoint::new(195.0, 0.0);
        let z = 12.5;
        let center_offset = grid_frame_center(frame_box).expect("frame center offset");
        assert_eq!(center_offset, LogicalPoint::new(0.0, -43.0));
        let anchor_translation =
            logical_to_bevy_translation(anchor, z).expect("anchor translation");
        let center_translation =
            sprite_bevy_translation(anchor, center_offset, z).expect("center translation");
        let centered_corners = [
            [
                center_translation[0] + 58.0,
                center_translation[1] + 33.0,
                z,
            ],
            [
                center_translation[0] - 58.0,
                center_translation[1] + 33.0,
                z,
            ],
            [
                center_translation[0] - 58.0,
                center_translation[1] - 33.0,
                z,
            ],
            [
                center_translation[0] + 58.0,
                center_translation[1] - 33.0,
                z,
            ],
        ];
        for (local, expected) in geometry.positions.iter().zip(centered_corners.iter()) {
            let world = [
                anchor_translation[0] + local[0],
                anchor_translation[1] + local[1],
                anchor_translation[2] + local[2],
            ];
            assert_eq!(world, *expected);
        }
    }

    #[test]
    fn ice_and_charged_geometry_preserves_source_origins_and_page_uvs() {
        let ice_box = FrameBox::new(92, 55, 46, 71).expect("valid Ice frame box");
        let ice_source = SourceRef {
            page: 0,
            source: URect::new(0, 0, 92, 55),
            trim: URect::new(0, 0, 92, 55),
            frame_box: ice_box,
        };
        let ice = classic_projectile_quad_geometry(ice_source, PixelSize::new(552, 880))
            .expect("Ice geometry");
        assert_eq!(
            ice.positions,
            [
                [46.0, 71.0, 0.0],
                [-46.0, 71.0, 0.0],
                [-46.0, 16.0, 0.0],
                [46.0, 16.0, 0.0],
            ]
        );
        assert_eq!(
            ice.uvs,
            [
                [92.0 / 552.0, 0.0],
                [0.0, 0.0],
                [0.0, 0.0625],
                [92.0 / 552.0, 0.0625],
            ]
        );

        let charged_box = FrameBox::new(85, 78, 41, 42).expect("valid Charged frame box");
        let charged_source = SourceRef {
            page: 0,
            source: URect::new(765, 1170, 85, 78),
            trim: URect::new(0, 0, 85, 78),
            frame_box: charged_box,
        };
        let charged = classic_projectile_quad_geometry(charged_source, PixelSize::new(850, 1248))
            .expect("Charged geometry");
        assert_eq!(
            charged.positions,
            [
                [44.0, 42.0, 0.0],
                [-41.0, 42.0, 0.0],
                [-41.0, -36.0, 0.0],
                [44.0, -36.0, 0.0],
            ]
        );
        assert_eq!(
            charged.uvs,
            [[1.0, 0.9375], [0.9, 0.9375], [0.9, 1.0], [1.0, 1.0],]
        );
    }

    #[test]
    fn quad_mesh_is_standard_two_triangle_mesh2d() {
        let source = fire_source(URect::new(0, 0, 116, 66));
        let mesh = classic_projectile_quad_mesh(source, fire_page()).expect("Fire quad mesh");
        assert_eq!(mesh.primitive_topology(), PrimitiveTopology::TriangleList);
        assert_eq!(mesh.count_vertices(), 4);
        assert_eq!(
            mesh.attribute(Mesh::ATTRIBUTE_POSITION),
            Some(&VertexAttributeValues::Float32x3(vec![
                [58.0, 76.0, 0.0],
                [-58.0, 76.0, 0.0],
                [-58.0, 10.0, 0.0],
                [58.0, 10.0, 0.0],
            ]))
        );
        assert_eq!(
            mesh.attribute(Mesh::ATTRIBUTE_UV_0),
            Some(&VertexAttributeValues::Float32x2(vec![
                [0.2, 0.0],
                [0.0, 0.0],
                [0.0, 0.0625],
                [0.2, 0.0625],
            ]))
        );
        assert_eq!(mesh.indices(), Some(&Indices::U32(vec![0, 1, 2, 0, 2, 3])));
        assert!(mesh.attribute(Mesh::ATTRIBUTE_NORMAL).is_none());
    }

    #[test]
    fn invalid_geometry_returns_typed_errors_before_mesh_construction() {
        let page = fire_page();
        let full = URect::new(0, 0, 116, 66);
        let frame_box = fire_frame_box();
        let max_extent = MAX_CLASSIC_PROJECTILE_QUAD_EXTENT;
        let max_plus = max_extent + 1;

        let error = classic_projectile_quad_geometry(
            SourceRef {
                page: 0,
                source: full,
                trim: full,
                frame_box: FrameBox {
                    width: 0,
                    height: 66,
                    origin_x: 58,
                    origin_y: 76,
                },
            },
            page,
        )
        .expect_err("zero frame width");
        assert_eq!(
            error,
            ClassicProjectileQuadError::InvalidFrameBox(GeometryError::ZeroFrameWidth)
        );

        let error = classic_projectile_quad_geometry(
            SourceRef {
                page: 0,
                source: URect::new(0, 0, 1, 1),
                trim: URect::new(0, 0, 1, 1),
                frame_box: FrameBox {
                    width: u32::MAX,
                    height: u32::MAX,
                    origin_x: 0,
                    origin_y: 0,
                },
            },
            PixelSize::new(1, 1),
        )
        .expect_err("RGBA byte area overflow");
        assert_eq!(
            error,
            ClassicProjectileQuadError::InvalidFrameBox(GeometryError::AreaOverflow)
        );

        let error = classic_projectile_quad_geometry(
            SourceRef {
                page: 0,
                source: URect::new(0, 0, 1, 1),
                trim: URect::new(0, 0, 1, 1),
                frame_box: FrameBox {
                    width: max_plus,
                    height: 1,
                    origin_x: 0,
                    origin_y: 0,
                },
            },
            PixelSize::new(1, 1),
        )
        .expect_err("frame extent above exact f32 pixel limit");
        assert_eq!(
            error,
            ClassicProjectileQuadError::DimensionTooLarge {
                subject: "frame_width",
                value: max_plus,
                max: max_extent,
            }
        );

        let error =
            classic_projectile_quad_geometry(fire_source(full), PixelSize::new(max_plus, 1))
                .expect_err("page extent above exact f32 pixel limit");
        assert_eq!(
            error,
            ClassicProjectileQuadError::DimensionTooLarge {
                subject: "page_width",
                value: max_plus,
                max: max_extent,
            }
        );

        let error = classic_projectile_quad_geometry(fire_source(full), PixelSize::new(0, 1056))
            .expect_err("zero page width");
        assert_eq!(
            error,
            ClassicProjectileQuadError::InvalidPageSize {
                page_size: PixelSize::new(0, 1056),
            }
        );

        let bad_trim = URect::new(1, 0, 116, 66);
        let error = classic_projectile_quad_geometry(
            SourceRef {
                page: 0,
                source: full,
                trim: bad_trim,
                frame_box,
            },
            page,
        )
        .expect_err("trim outside frame");
        assert_eq!(
            error,
            ClassicProjectileQuadError::InvalidTrim {
                trim: bad_trim,
                frame_box,
            }
        );

        let bad_source = URect::new(500, 0, 116, 66);
        let error = classic_projectile_quad_geometry(fire_source(bad_source), page)
            .expect_err("source outside page");
        assert_eq!(
            error,
            ClassicProjectileQuadError::SourceOutOfBounds {
                source: bad_source,
                page_size: page,
            }
        );

        let short_source = URect::new(0, 0, 58, 66);
        let error = classic_projectile_quad_geometry(fire_source(short_source), page)
            .expect_err("trim/source size mismatch");
        assert_eq!(
            error,
            ClassicProjectileQuadError::TrimSourceSizeMismatch {
                trim: full,
                source: short_source,
            }
        );

        let huge_origin = FrameBox {
            width: 116,
            height: 66,
            origin_x: i32::MAX,
            origin_y: 76,
        };
        let error = classic_projectile_quad_geometry(
            SourceRef {
                page: 0,
                source: full,
                trim: full,
                frame_box: huge_origin,
            },
            page,
        )
        .expect_err("huge origin coordinate");
        assert!(matches!(
            error,
            ClassicProjectileQuadError::CoordinateOutOfRange { limit, .. }
                if limit == i64::from(max_extent)
        ));

        let max_box = FrameBox {
            width: max_extent,
            height: 1,
            origin_x: 0,
            origin_y: 0,
        };
        let full_max = URect::new(0, 0, max_extent, 1);
        let geometry = classic_projectile_quad_geometry(
            SourceRef {
                page: 0,
                source: full_max,
                trim: full_max,
                frame_box: max_box,
            },
            PixelSize::new(max_extent, 1),
        )
        .expect("boundary extent is exactly representable");
        assert_eq!(geometry.positions[0][0], 16_777_216.0_f32);
        assert_eq!(geometry.uvs[0][0], 1.0_f32);

        let mesh_error = classic_projectile_quad_mesh(fire_source(bad_source), page)
            .expect_err("typed error propagates before mesh creation");
        assert_eq!(
            mesh_error,
            ClassicProjectileQuadError::SourceOutOfBounds {
                source: bad_source,
                page_size: page,
            }
        );
    }

    #[test]
    fn source_image_validation_accepts_exact_prepared_format() {
        let image = valid_source_image();
        assert_eq!(validate_classic_projectile_source_image(&image), Ok(()));
        assert!(image.texture_view_descriptor.is_none());
        assert_eq!(
            image.sampler,
            ImageSampler::Descriptor(ImageSamplerDescriptor::linear())
        );
    }

    #[test]
    fn source_image_validation_accepts_explicit_full_raw_view_descriptor() {
        let mut image = valid_source_image();
        image.texture_view_descriptor = Some(TextureViewDescriptor::default());
        assert_eq!(validate_classic_projectile_source_image(&image), Ok(()));

        let mut image = valid_source_image();
        image.texture_view_descriptor = Some(TextureViewDescriptor {
            label: Some("explicit full raw source-page view"),
            format: Some(TextureFormat::Rgba8Unorm),
            dimension: Some(TextureViewDimension::D2),
            usage: Some(TextureUsages::TEXTURE_BINDING),
            aspect: TextureAspect::All,
            base_mip_level: 0,
            mip_level_count: Some(1),
            base_array_layer: 0,
            array_layer_count: Some(1),
        });
        assert_eq!(validate_classic_projectile_source_image(&image), Ok(()));
    }

    #[test]
    fn source_image_validation_rejects_srgb_and_other_mismatches() {
        let mut image = valid_source_image();
        image.texture_descriptor.format = TextureFormat::Rgba8UnormSrgb;
        assert_eq!(
            validate_classic_projectile_source_image(&image),
            Err(ClassicProjectileSourceImageError::FormatMismatch {
                actual: TextureFormat::Rgba8UnormSrgb,
            })
        );

        let mut image = valid_source_image();
        image.texture_descriptor.dimension = TextureDimension::D3;
        assert_eq!(
            validate_classic_projectile_source_image(&image),
            Err(ClassicProjectileSourceImageError::DimensionMismatch {
                actual: TextureDimension::D3,
            })
        );

        let mut image = valid_source_image();
        image.texture_descriptor.size.depth_or_array_layers = 2;
        assert_eq!(
            validate_classic_projectile_source_image(&image),
            Err(ClassicProjectileSourceImageError::ArrayLayersNotSingle { actual: 2 })
        );

        let mut image = valid_source_image();
        image.texture_descriptor.size.width = 0;
        assert_eq!(
            validate_classic_projectile_source_image(&image),
            Err(ClassicProjectileSourceImageError::ZeroDimension {
                width: 0,
                height: 2,
            })
        );

        let mut image = valid_source_image();
        image.texture_descriptor.size.width = MAX_CLASSIC_PROJECTILE_QUAD_EXTENT + 1;
        image.texture_descriptor.size.height = 1;
        assert_eq!(
            validate_classic_projectile_source_image(&image),
            Err(ClassicProjectileSourceImageError::DimensionTooLarge {
                width: MAX_CLASSIC_PROJECTILE_QUAD_EXTENT + 1,
                height: 1,
                max: MAX_CLASSIC_PROJECTILE_QUAD_EXTENT,
            })
        );

        let mut image = valid_source_image();
        image.texture_descriptor.mip_level_count = 2;
        assert_eq!(
            validate_classic_projectile_source_image(&image),
            Err(ClassicProjectileSourceImageError::MipLevelsNotSingle { actual: 2 })
        );

        let mut image = valid_source_image();
        image.data = None;
        assert_eq!(
            validate_classic_projectile_source_image(&image),
            Err(ClassicProjectileSourceImageError::MissingPixelData)
        );

        let mut image = valid_source_image();
        image.data = Some(vec![0; 31]);
        assert_eq!(
            validate_classic_projectile_source_image(&image),
            Err(ClassicProjectileSourceImageError::PixelDataLengthMismatch {
                expected: 32,
                actual: 31,
            })
        );

        let mut image = valid_source_image();
        image.sampler = ImageSampler::nearest();
        assert_eq!(
            validate_classic_projectile_source_image(&image),
            Err(ClassicProjectileSourceImageError::SamplerNotLinear {
                reason: "magnification filter is not linear",
            })
        );

        let mut image = valid_source_image();
        image.sampler = ImageSampler::Default;
        assert_eq!(
            validate_classic_projectile_source_image(&image),
            Err(ClassicProjectileSourceImageError::SamplerNotLinear {
                reason: "host-default sampler is not an explicit linear sampler",
            })
        );
    }

    fn image_with_sampler(sampler: ImageSamplerDescriptor) -> Image {
        let mut image = valid_source_image();
        image.sampler = ImageSampler::Descriptor(sampler);
        image
    }

    fn assert_sampler_rejected(sampler: ImageSamplerDescriptor, reason: &'static str) {
        let image = image_with_sampler(sampler);
        assert_eq!(
            validate_classic_projectile_source_image(&image),
            Err(ClassicProjectileSourceImageError::SamplerNotLinear { reason })
        );
    }

    #[test]
    fn source_image_validation_rejects_comparison_sampler_reproducer() {
        // Kimi review reproducer: ImageSamplerDescriptor::linear() plus
        // compare=Some(Always) creates a comparison sampler, not the filtering
        // sampler declared by `#[sampler(2)]`.
        let mut sampler = ImageSamplerDescriptor::linear();
        sampler.compare = Some(ImageCompareFunction::Always);
        assert_sampler_rejected(
            sampler,
            "compare must be None for a filtering (non-comparison) sampler",
        );
    }

    #[test]
    fn source_image_validation_rejects_every_nonlinear_sampler_field() {
        for compare in [
            ImageCompareFunction::Always,
            ImageCompareFunction::Never,
            ImageCompareFunction::Less,
            ImageCompareFunction::Equal,
            ImageCompareFunction::LessEqual,
            ImageCompareFunction::Greater,
            ImageCompareFunction::NotEqual,
            ImageCompareFunction::GreaterEqual,
        ] {
            let mut sampler = ImageSamplerDescriptor::linear();
            sampler.compare = Some(compare);
            assert_sampler_rejected(
                sampler,
                "compare must be None for a filtering (non-comparison) sampler",
            );
        }

        let mut sampler = ImageSamplerDescriptor::linear();
        sampler.mag_filter = ImageFilterMode::Nearest;
        assert_sampler_rejected(sampler, "magnification filter is not linear");

        let mut sampler = ImageSamplerDescriptor::linear();
        sampler.min_filter = ImageFilterMode::Nearest;
        assert_sampler_rejected(sampler, "minification filter is not linear");

        let mut sampler = ImageSamplerDescriptor::linear();
        sampler.mipmap_filter = ImageFilterMode::Nearest;
        assert_sampler_rejected(sampler, "mipmap filter is not linear");

        for (field, reason) in [
            ("u", "address_mode_u is not ClampToEdge"),
            ("v", "address_mode_v is not ClampToEdge"),
            ("w", "address_mode_w is not ClampToEdge"),
        ] {
            let mut sampler = ImageSamplerDescriptor::linear();
            match field {
                "u" => sampler.address_mode_u = ImageAddressMode::Repeat,
                "v" => sampler.address_mode_v = ImageAddressMode::ClampToBorder,
                "w" => sampler.address_mode_w = ImageAddressMode::MirrorRepeat,
                _ => unreachable!(),
            }
            assert_sampler_rejected(sampler, reason);
        }

        let mut sampler = ImageSamplerDescriptor::linear();
        sampler.lod_min_clamp = 0.5;
        assert_sampler_rejected(sampler, "lod_min_clamp is not 0.0");

        let mut sampler = ImageSamplerDescriptor::linear();
        sampler.lod_min_clamp = f32::NAN;
        assert_sampler_rejected(sampler, "lod_min_clamp is not 0.0");

        let mut sampler = ImageSamplerDescriptor::linear();
        sampler.lod_max_clamp = 16.0;
        assert_sampler_rejected(sampler, "lod_max_clamp is not 32.0");

        let mut sampler = ImageSamplerDescriptor::linear();
        sampler.anisotropy_clamp = 4;
        assert_sampler_rejected(sampler, "anisotropy_clamp is not 1");

        for border_color in [
            ImageSamplerBorderColor::TransparentBlack,
            ImageSamplerBorderColor::OpaqueWhite,
            ImageSamplerBorderColor::Zero,
        ] {
            let mut sampler = ImageSamplerDescriptor::linear();
            sampler.border_color = Some(border_color);
            assert_sampler_rejected(sampler, "border_color must be None");
        }

        let mut sampler = ImageSamplerDescriptor::linear();
        sampler.label = Some("debug label is not the exact linear descriptor".to_string());
        assert_sampler_rejected(
            sampler,
            "sampler descriptor must equal ImageSamplerDescriptor::linear()",
        );
    }

    #[test]
    fn source_image_validation_rejects_texture_view_dimension_reproducer() {
        // Kimi review reproducer: D2Array view on a D2 single-layer texture.
        let mut image = valid_source_image();
        image.texture_view_descriptor = Some(TextureViewDescriptor {
            dimension: Some(TextureViewDimension::D2Array),
            ..Default::default()
        });
        assert_eq!(
            validate_classic_projectile_source_image(&image),
            Err(
                ClassicProjectileSourceImageError::ViewDimensionUnsupported {
                    actual: TextureViewDimension::D2Array,
                }
            )
        );
    }

    #[test]
    fn source_image_validation_rejects_texture_view_format_and_other_overrides() {
        let mut image = valid_source_image();
        image.texture_descriptor.view_formats = &[TextureFormat::Rgba8UnormSrgb];
        image.texture_view_descriptor = Some(TextureViewDescriptor {
            format: Some(TextureFormat::Rgba8UnormSrgb),
            ..Default::default()
        });
        assert_eq!(
            validate_classic_projectile_source_image(&image),
            Err(ClassicProjectileSourceImageError::ViewFormatUnsupported {
                actual: TextureFormat::Rgba8UnormSrgb,
            })
        );

        for format in [
            TextureFormat::Rgba8UnormSrgb,
            TextureFormat::Rgba16Float,
            TextureFormat::Rgba8Snorm,
        ] {
            let mut image = valid_source_image();
            image.texture_view_descriptor = Some(TextureViewDescriptor {
                format: Some(format),
                ..Default::default()
            });
            assert_eq!(
                validate_classic_projectile_source_image(&image),
                Err(ClassicProjectileSourceImageError::ViewFormatUnsupported { actual: format })
            );
        }

        for dimension in [
            TextureViewDimension::D2Array,
            TextureViewDimension::Cube,
            TextureViewDimension::CubeArray,
            TextureViewDimension::D1,
            TextureViewDimension::D3,
        ] {
            let mut image = valid_source_image();
            image.texture_view_descriptor = Some(TextureViewDescriptor {
                dimension: Some(dimension),
                ..Default::default()
            });
            assert_eq!(
                validate_classic_projectile_source_image(&image),
                Err(
                    ClassicProjectileSourceImageError::ViewDimensionUnsupported {
                        actual: dimension,
                    }
                )
            );
        }

        for aspect in [
            TextureAspect::DepthOnly,
            TextureAspect::StencilOnly,
            TextureAspect::Plane0,
        ] {
            let mut image = valid_source_image();
            image.texture_view_descriptor = Some(TextureViewDescriptor {
                aspect,
                ..Default::default()
            });
            assert_eq!(
                validate_classic_projectile_source_image(&image),
                Err(ClassicProjectileSourceImageError::ViewAspectUnsupported { actual: aspect })
            );
        }

        for (base_mip_level, mip_level_count) in
            [(1, None), (0, Some(0)), (0, Some(2)), (1, Some(1))]
        {
            let mut image = valid_source_image();
            image.texture_view_descriptor = Some(TextureViewDescriptor {
                base_mip_level,
                mip_level_count,
                ..Default::default()
            });
            assert_eq!(
                validate_classic_projectile_source_image(&image),
                Err(ClassicProjectileSourceImageError::ViewMipRangeUnsupported {
                    base_mip_level,
                    mip_level_count,
                })
            );
        }

        for (base_array_layer, array_layer_count) in
            [(1, None), (0, Some(0)), (0, Some(2)), (1, Some(1))]
        {
            let mut image = valid_source_image();
            image.texture_view_descriptor = Some(TextureViewDescriptor {
                base_array_layer,
                array_layer_count,
                ..Default::default()
            });
            assert_eq!(
                validate_classic_projectile_source_image(&image),
                Err(
                    ClassicProjectileSourceImageError::ViewArrayRangeUnsupported {
                        base_array_layer,
                        array_layer_count,
                    }
                )
            );
        }

        for usage in [
            TextureUsages::COPY_DST,
            TextureUsages::TEXTURE_BINDING | TextureUsages::RENDER_ATTACHMENT,
            TextureUsages::TEXTURE_BINDING | TextureUsages::STORAGE_BINDING,
        ] {
            let mut image = valid_source_image();
            image.texture_view_descriptor = Some(TextureViewDescriptor {
                usage: Some(usage),
                ..Default::default()
            });
            assert_eq!(
                validate_classic_projectile_source_image(&image),
                Err(ClassicProjectileSourceImageError::ViewUsageUnsupported { actual: usage })
            );
        }

        let mut image = valid_source_image();
        image.texture_descriptor.usage = TextureUsages::COPY_DST;
        assert_eq!(
            validate_classic_projectile_source_image(&image),
            Err(ClassicProjectileSourceImageError::TextureUsageMissingSampling)
        );

        let mut image = valid_source_image();
        image.texture_descriptor.sample_count = 2;
        assert_eq!(
            validate_classic_projectile_source_image(&image),
            Err(ClassicProjectileSourceImageError::SampleCountNotSingle { actual: 2 })
        );
    }

    #[test]
    fn compositing_space_requires_explicit_srgb() {
        assert_eq!(
            validate_classic_projectile_compositing_space(Some(CompositingSpace::Srgb)),
            Ok(CompositingSpace::Srgb)
        );
        assert_eq!(
            validate_classic_projectile_compositing_space(None),
            Err(ClassicProjectileCompositingSpaceError::MissingCompositingSpace)
        );
        assert_eq!(
            validate_classic_projectile_compositing_space(Some(CompositingSpace::Linear)),
            Err(ClassicProjectileCompositingSpaceError::LinearCompositingSpace)
        );
        assert_eq!(
            validate_classic_projectile_compositing_space(Some(CompositingSpace::Oklab)),
            Err(ClassicProjectileCompositingSpaceError::OklabCompositingSpace)
        );
    }

    #[test]
    fn registration_fails_closed_without_windowed_resources() {
        let mut app = App::new();
        assert_eq!(
            register_classic_projectile_material(&mut app),
            Err(ClassicProjectileMaterialInitError::MissingResources {
                resource: "AssetServer",
            })
        );
        assert!(!app.is_plugin_added::<Material2dPlugin<ClassicProjectileMaterial>>());

        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()));
        assert_eq!(
            register_classic_projectile_material(&mut app),
            Err(ClassicProjectileMaterialInitError::MissingResources {
                resource: "Assets<Shader>",
            })
        );
        app.init_asset::<Shader>();
        assert_eq!(
            register_classic_projectile_material(&mut app),
            Err(ClassicProjectileMaterialInitError::MissingResources {
                resource: "RenderApp",
            })
        );
        assert!(!app.is_plugin_added::<Material2dPlugin<ClassicProjectileMaterial>>());
    }

    // Mirrors the unconditional fields of Bevy 0.20.1
    // `bevy_sprite_render::mesh2d::vertex_output::VertexOutput` for the
    // VERTEX_POSITIONS/VERTEX_UVS shader defs used by this quad (the real
    // module's tangent/color fields are `@if`-gated off). This lets the WESL
    // compiler run headlessly against the exact import path.
    const VERTEX_OUTPUT_STUB: &str = r"
struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) world_position: vec4<f32>,
    @location(1) world_normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(5) @interpolate(flat) instance_index: u32,
}
";

    fn headless_load_module(
        _device: &(),
        source: ShaderCacheSource<'_>,
        _validate: &ValidateShader,
    ) -> Result<String, ShaderCacheError> {
        match source {
            ShaderCacheSource::Wgsl(source) => Ok(source),
            ShaderCacheSource::SpirV(_) => Err(ShaderCacheError::CreateShaderModule(
                "unexpected SPIR-V source in projectile WESL metadata test".to_string(),
            )),
        }
    }

    #[test]
    fn embedded_wesl_compiles_headlessly_to_raw_sample_fragment() {
        let source = include_str!("projectile_material.wesl");
        let path = projectile_material_shader_path();
        let parsed = Shader::from_wesl(source, path.to_string());
        assert!(parsed.imports.iter().any(|import| matches!(
            import,
            ShaderImport::Custom(name)
                if name == "bevy_sprite_render::mesh2d::vertex_output::VertexOutput"
        )));
        for import in &parsed.imports {
            match import {
                ShaderImport::Custom(name) => assert!(
                    name == "bevy_sprite_render::mesh2d::vertex_output"
                        || name == "bevy_sprite_render::mesh2d::vertex_output::VertexOutput"
                ),
                other => panic!("unexpected WESL import metadata: {other:?}"),
            }
        }

        let mut cache = ShaderCache::<String, ()>::new((), headless_load_module);
        let vertex_output_id = AssetId::<Shader>::Uuid {
            uuid: Uuid::from_u128(0x101),
        };
        let fragment_id = AssetId::<Shader>::Uuid {
            uuid: Uuid::from_u128(0x102),
        };
        cache.set_shader(
            vertex_output_id,
            Shader::from_wesl(
                VERTEX_OUTPUT_STUB,
                "embedded://bevy_sprite_render/mesh2d/vertex_output.wesl",
            ),
        );
        cache.set_shader(fragment_id, parsed);

        let (_mesh, layout) = fire_mesh_layout();
        let pipeline = empty_mesh2d_pipeline();
        let baseline = <Mesh2dPipeline as SpecializedMeshPipeline>::specialize(
            &pipeline,
            key_for_target(TextureFormat::Rgba8Unorm),
            &layout,
        )
        .expect("base Mesh2d specialization");
        let mut shader_defs = baseline
            .fragment
            .as_ref()
            .expect("fragment")
            .shader_defs
            .clone();
        shader_defs.push(ShaderDefVal::UInt("MATERIAL_BIND_GROUP".into(), 2));
        assert!(shader_defs.contains(&ShaderDefVal::Bool("SRGB_OUTPUT".into(), true)));
        let compiled = cache
            .get(0, fragment_id, &shader_defs)
            .expect("projectile WESL fragment must compile headlessly");
        let compact: String = compiled.chars().filter(|c| !c.is_whitespace()).collect();

        assert!(
            compact.contains("constconstants__2MATERIAL_BIND_GROUP=2;"),
            "compiled WGSL:\n{compiled}"
        );
        assert!(
            compact.contains(
                "@group(constants__2MATERIAL_BIND_GROUP)@binding(1)varprojectile_texture:texture_2d<f32>;"
            ),
            "compiled WGSL:\n{compiled}"
        );
        assert!(
            compact.contains(
                "@group(constants__2MATERIAL_BIND_GROUP)@binding(2)varprojectile_sampler:sampler;"
            ),
            "compiled WGSL:\n{compiled}"
        );
        assert!(
            compact.contains("@fragmentfnfragment(in:")
                && compact.contains("->@location(0)vec4<f32>{"),
            "compiled WGSL:\n{compiled}"
        );
        assert!(
            compact.contains("returntextureSample(projectile_texture,projectile_sampler,in.uv);"),
            "compiled WGSL:\n{compiled}"
        );
        for forbidden in [
            "linear_to_srgb",
            "tone_mapping",
            "gamma",
            "dither",
            "clamp(",
            "time",
            "tint",
            "fps",
            "noise",
            "trajectory",
        ] {
            assert!(
                !compact.contains(forbidden),
                "raw sample shader unexpectedly contains {forbidden}:\n{compiled}"
            );
        }
    }
}
