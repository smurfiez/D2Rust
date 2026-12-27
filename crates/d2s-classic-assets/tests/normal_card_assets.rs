//! Real-source validation for the optional Normal-card visual foundation.
//!
//! Source PNGs are read only from the host-selected ignored snapshot when
//! `D2S_CLASSIC_ASSETS_ROOT` is supplied. No game media is embedded here. The
//! only generated PNGs are deliberately wrong-shaped negative fixtures.

use std::cell::RefCell;
use std::path::PathBuf;

use d2s_classic_assets::ui::normal_card_assets::{
    NORMAL_CARD_ADDITIONAL_SOURCE_BYTES, NORMAL_CARD_ICON_BOX_SIZE, NORMAL_CARD_SOURCE_BUILD,
    NORMAL_CARD_SOURCE_FILE_COUNT, NORMAL_CARD_UI_MEDIA_TREE_SHA256, NormalCardAssetError,
    NormalCardAssets, NormalCardFit, NormalCardSampling, NormalCardScale, NormalCardSourceId,
    NormalCardVisualKey, NormalCardVisualSourceKind,
};
use d2s_classic_assets::ui::{ClassicUiAssets, UI_MANIFEST_PATH};
use d2s_classic_assets::{
    AssetRelPath, ClassicAssetError, ClassicPackReader, LocalClassicPack, PackProvenance,
    PixelSize, RgbaImage, URect, sha256_bytes, to_hex,
};

fn encode_wrong_shape_png() -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, 1, 1);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&[1, 2, 3, 4]).unwrap();
    }
    out
}

fn crop_sha256(image: &RgbaImage, rect: URect) -> [u8; 32] {
    assert!(rect.is_within(image.size()));
    let mut bytes = Vec::with_capacity((rect.width * rect.height * 4) as usize);
    for y in rect.y..rect.y + rect.height {
        for x in rect.x..rect.x + rect.width {
            bytes.extend_from_slice(&image.pixel(x, y).expect("checked crop pixel"));
        }
    }
    sha256_bytes(&bytes)
}

struct RealFixture {
    pack: LocalClassicPack,
    opening: ClassicUiAssets,
    provenance_bytes: Vec<u8>,
}

impl RealFixture {
    fn open() -> Option<Self> {
        let Ok(root) = std::env::var("D2S_CLASSIC_ASSETS_ROOT") else {
            eprintln!("skipped real Normal-card source test: D2S_CLASSIC_ASSETS_ROOT is not set");
            return None;
        };
        let root = PathBuf::from(root);
        let provenance = match std::env::var("D2S_CLASSIC_ASSETS_PROVENANCE") {
            Ok(path) => PathBuf::from(path),
            Err(_) => {
                let sibling = root.join("../provenance.json");
                if sibling.is_file() {
                    sibling
                } else {
                    root.join("provenance.json")
                }
            }
        };
        let pack = LocalClassicPack::open(&root, &provenance).expect("open real Classic pack");
        let opening = ClassicUiAssets::from_reader_default(&pack).expect("load opening UI");
        let provenance_bytes = std::fs::read(provenance).expect("read real provenance evidence");
        Some(Self {
            pack,
            opening,
            provenance_bytes,
        })
    }
}

#[derive(Debug, Clone, Copy)]
enum Interception {
    None,
    Missing,
    SameLengthHashChange,
    WrongDimensions,
    WrongByteLength,
}

struct InterceptingReader<'a> {
    inner: &'a LocalClassicPack,
    target: Option<NormalCardSourceId>,
    interception: Interception,
    tamper_manifest: bool,
    provenance_override: Option<PackProvenance>,
    retained_reads: RefCell<Vec<AssetRelPath>>,
    manifest_reads: RefCell<usize>,
}

impl<'a> InterceptingReader<'a> {
    fn new(fixture: &'a RealFixture) -> Self {
        Self {
            inner: &fixture.pack,
            target: None,
            interception: Interception::None,
            tamper_manifest: false,
            provenance_override: None,
            retained_reads: RefCell::new(Vec::new()),
            manifest_reads: RefCell::new(0),
        }
    }

    fn targeting(fixture: &'a RealFixture, id: NormalCardSourceId, mode: Interception) -> Self {
        Self {
            target: Some(id),
            interception: mode,
            ..Self::new(fixture)
        }
    }
}

impl ClassicPackReader for InterceptingReader<'_> {
    fn provenance(&self) -> &PackProvenance {
        self.provenance_override
            .as_ref()
            .unwrap_or_else(|| self.inner.provenance())
    }

    fn read_verified_manifest(
        &self,
        rel: &AssetRelPath,
        max_bytes: u64,
    ) -> Result<Vec<u8>, ClassicAssetError> {
        *self.manifest_reads.borrow_mut() += 1;
        let mut bytes = self.inner.read_verified_manifest(rel, max_bytes)?;
        if self.tamper_manifest {
            let last = bytes.last_mut().expect("real manifest is nonempty");
            *last ^= 1;
        }
        Ok(bytes)
    }

    fn read_retained_file(
        &self,
        rel: &AssetRelPath,
        max_bytes: u64,
    ) -> Result<Vec<u8>, ClassicAssetError> {
        self.retained_reads.borrow_mut().push(rel.clone());
        let intercepted = self.target.is_some_and(|id| id.path() == rel.as_str());
        if intercepted && matches!(self.interception, Interception::Missing) {
            return Err(ClassicAssetError::MissingRequiredContent { path: rel.clone() });
        }
        let mut bytes = self.inner.read_retained_file(rel, max_bytes)?;
        if !intercepted {
            return Ok(bytes);
        }
        match self.interception {
            Interception::None | Interception::Missing => Ok(bytes),
            Interception::SameLengthHashChange => {
                let original_len = bytes.len();
                let last = bytes.last_mut().expect("real PNG is nonempty");
                *last ^= 1;
                assert_eq!(bytes.len(), original_len);
                Ok(bytes)
            }
            Interception::WrongDimensions => Ok(encode_wrong_shape_png()),
            Interception::WrongByteLength => {
                bytes.pop();
                Ok(bytes)
            }
        }
    }
}

#[test]
fn static_descriptors_pin_real_grid_and_layout_rules() {
    assert_eq!(NORMAL_CARD_SOURCE_BUILD, "20261224.1");
    assert_eq!(
        NORMAL_CARD_UI_MEDIA_TREE_SHA256,
        "34bee9ddbe9d9b12d8a7f499e440e83af2a0264bf1c370b68a1e5533beeeb06e"
    );
    assert_eq!(NORMAL_CARD_SOURCE_FILE_COUNT, 6);
    assert_eq!(NORMAL_CARD_ADDITIONAL_SOURCE_BYTES, 2_795);
    assert_eq!(
        NormalCardSourceId::ADDITIONAL_IMAGES
            .iter()
            .map(|id| id.expected_bytes())
            .sum::<u64>(),
        2_795
    );

    for key in NormalCardVisualKey::ALL {
        let descriptor = key.descriptor();
        assert_eq!(descriptor.key, key);
        assert_eq!(
            Some(descriptor.page_size),
            descriptor.source.expected_size()
        );
        assert!(key.source_rect().is_within(descriptor.page_size));
    }

    assert_eq!(
        NormalCardVisualKey::FrozenArmor.source_rect(),
        URect::new(384, 0, 48, 48)
    );
    assert_eq!(
        NormalCardVisualKey::Warmth.source_rect(),
        URect::new(96, 0, 48, 48)
    );
    assert_eq!(
        NormalCardVisualKey::Telekinesis.source_rect(),
        URect::new(192, 48, 48, 48)
    );
    assert_eq!(
        NormalCardVisualKey::Telekinesis.skill_grid_position(),
        Some((1, 4))
    );
    assert_eq!(
        NormalCardVisualKey::Telekinesis.descriptor().source_kind,
        NormalCardVisualSourceKind::SkillFrame { frame: 14 }
    );

    for key in [
        NormalCardVisualKey::SmallCharm,
        NormalCardVisualKey::Amulet,
        NormalCardVisualKey::Ring,
    ] {
        let layout = key.layout();
        assert_eq!(layout.source, URect::new(0, 0, 28, 28));
        assert_eq!(layout.destination, URect::new(10, 10, 28, 28));
        assert_eq!(layout.fit, NormalCardFit::NativeItemCentered);
        assert_eq!(layout.sampling, NormalCardSampling::Nearest);
        assert_eq!(layout.scale, NormalCardScale::Native);
        assert!(layout.bilinear_kernel(10, 10).is_none());
    }

    let boots = NormalCardVisualKey::Boots.layout();
    assert_eq!(boots.source, URect::new(0, 0, 56, 56));
    assert_eq!(boots.destination, URect::new(0, 0, 48, 48));
    assert_eq!(boots.fit, NormalCardFit::LargeItemContain);
    assert_eq!(boots.sampling, NormalCardSampling::Bilinear);
    assert_eq!(
        boots.scale,
        NormalCardScale::Contain {
            numerator: 6,
            denominator: 7
        }
    );
    for key in NormalCardVisualKey::ALL {
        assert!(key.layout().destination.is_within(PixelSize::new(
            NORMAL_CARD_ICON_BOX_SIZE,
            NORMAL_CARD_ICON_BOX_SIZE
        )));
    }
}

#[test]
fn fixed_paths_do_not_accept_escape_forms() {
    for id in NormalCardSourceId::ALL {
        let path = id.rel_path().unwrap();
        assert_eq!(path.as_str(), id.path());
        assert_eq!(AssetRelPath::parse(path.as_str()).unwrap(), path);
        assert!(!path.as_str().contains(".."));
        assert!(!path.as_str().starts_with('/'));
        assert!(!path.as_str().contains('\\'));
    }
    for invalid in [
        "../outside.png",
        "ui/../outside.png",
        "/absolute/outside.png",
        "ui\\..\\outside.png",
        "ui/%2e%2e/outside.png",
    ] {
        assert!(AssetRelPath::parse(invalid).is_err(), "accepted {invalid}");
    }
}

#[test]
fn real_source_pixels_hashes_crops_and_layouts_opt_in() {
    let Some(fixture) = RealFixture::open() else {
        return;
    };
    let reader = InterceptingReader::new(&fixture);
    let assets = NormalCardAssets::from_reader(&fixture.opening, &reader)
        .expect("load real Normal-card visual foundation");

    assert_eq!(*reader.manifest_reads.borrow(), 1);
    assert_eq!(
        reader.retained_reads.borrow().as_slice(),
        [
            AssetRelPath::parse("ui/charm.png").unwrap(),
            AssetRelPath::parse("ui/amulet.png").unwrap(),
            AssetRelPath::parse("ui/boots.png").unwrap(),
            AssetRelPath::parse("ui/ring.png").unwrap(),
        ]
    );
    assert!(
        reader
            .retained_reads
            .borrow()
            .iter()
            .all(|path| path.as_str() != "ui/gloves.png")
    );
    assert!(
        reader
            .retained_reads
            .borrow()
            .iter()
            .all(|path| path.as_str() != "ui/skillicons-sor.png")
    );

    let files = assets.source_files();
    assert_eq!(files.len(), NORMAL_CARD_SOURCE_FILE_COUNT);
    for (file, id) in files.iter().zip(NormalCardSourceId::ALL) {
        assert_eq!(file.id, id);
        assert_eq!(file.path.as_str(), id.path());
        assert_eq!(file.byte_len, id.expected_bytes());
        assert_eq!(file.sha256_hex(), id.expected_sha256());
    }
    assert_eq!(assets.total_source_bytes(), 99_095);
    assert_eq!(assets.additional_source_bytes(), 2_795);
    assert_eq!(
        fixture.opening.total_source_bytes() + assets.additional_source_bytes(),
        193_337
    );
    assert_eq!(
        files[0].path.as_str(),
        UI_MANIFEST_PATH,
        "manifest remains canonical"
    );

    for (id, expected_rgba_sha256) in [
        (
            NormalCardSourceId::SkillIconsSor,
            "3af011ed225b75cc474e8bff912540a299d422e4a8628cc87f9939925cf19142",
        ),
        (
            NormalCardSourceId::Charm,
            "d912760c18d6ddb64127ab255cf44e4b95fb4569e7f6994c0993bd2d126c3fa7",
        ),
        (
            NormalCardSourceId::Amulet,
            "9ba2f09b4dd58300d04babf9bd17cd6d058ce77e70079c44844bd85459706595",
        ),
        (
            NormalCardSourceId::Boots,
            "368f69c49ef84e2ea6673f916b90473a947cf9ef5a359f7d25483e5beb28fd22",
        ),
        (
            NormalCardSourceId::Ring,
            "c798e15afdaea8834386b9c8e723c4519a439322aabc811806b34c50a60e7217",
        ),
    ] {
        let image = assets.image(id).expect("image source").image();
        assert_eq!(image.size(), id.expected_size().unwrap());
        assert_eq!(
            image.pixels().len() as u64,
            id.expected_size().unwrap().rgba_bytes().unwrap()
        );
        assert_eq!(to_hex(&sha256_bytes(image.pixels())), expected_rgba_sha256);
    }

    assert!(std::sync::Arc::ptr_eq(
        assets
            .image(NormalCardSourceId::SkillIconsSor)
            .unwrap()
            .image_arc(),
        fixture.opening.skill_icons_sor().image_arc()
    ));

    for (key, expected_crop_sha256) in [
        (
            NormalCardVisualKey::FrozenArmor,
            "694d936afcc3d02e2473adbf12eea860ef041542480df4a18321e021b5b3597a",
        ),
        (
            NormalCardVisualKey::Warmth,
            "f287669d554e4e64c6c86b8019f2406f82865238b2aa9134359f161560f95d0f",
        ),
        (
            NormalCardVisualKey::Telekinesis,
            "0d474c4e3de24fed51b41e11f12ac481b8d44a844f53f38bd8608906c9a8a01c",
        ),
    ] {
        let prepared = assets.prepared(key).unwrap();
        assert_eq!(prepared.image().id(), NormalCardSourceId::SkillIconsSor);
        assert_eq!(
            to_hex(&crop_sha256(
                prepared.image().image(),
                prepared.source_rect()
            )),
            expected_crop_sha256
        );
        assert_eq!(prepared.destination_rect(), URect::new(0, 0, 48, 48));
        assert_eq!(prepared.layout().sampling, NormalCardSampling::Nearest);
        assert!(prepared.bilinear_kernel(0, 0).is_none());
    }
    let skill_page = assets
        .image(NormalCardSourceId::SkillIconsSor)
        .unwrap()
        .image();
    assert_ne!(
        crop_sha256(skill_page, NormalCardVisualKey::Telekinesis.source_rect()),
        crop_sha256(skill_page, URect::new(384, 48, 48, 48)),
        "frame 14 must not be replaced by row-1 frame 18 (Ice Blast)"
    );

    for id in NormalCardSourceId::ADDITIONAL_IMAGES {
        let image = assets.image(id).unwrap().image();
        let (width, height) = (image.width(), image.height());
        for (x, y) in [
            (0, 0),
            (width - 1, 0),
            (0, height - 1),
            (width - 1, height - 1),
        ] {
            assert_eq!(image.pixel(x, y), Some([0, 0, 0, 0]), "{id:?} border");
        }
    }

    for key in [
        NormalCardVisualKey::SmallCharm,
        NormalCardVisualKey::Amulet,
        NormalCardVisualKey::Ring,
    ] {
        let prepared = assets.prepared(key).unwrap();
        assert_eq!(prepared.source_rect(), URect::new(0, 0, 28, 28));
        assert_eq!(prepared.destination_rect(), URect::new(10, 10, 28, 28));
        assert_eq!(prepared.layout().fit, NormalCardFit::NativeItemCentered);
    }

    let boots = assets.prepared(NormalCardVisualKey::Boots).unwrap();
    assert_eq!(boots.source_rect(), URect::new(0, 0, 56, 56));
    assert_eq!(boots.destination_rect(), URect::new(0, 0, 48, 48));
    for y in 0..48 {
        for x in 0..48 {
            let kernel = boots.bilinear_kernel(x, y).expect("boots kernel");
            assert!(kernel.left <= kernel.right && kernel.right < 56);
            assert!(kernel.top <= kernel.bottom && kernel.bottom < 56);
            for weight in [kernel.x_weight, kernel.y_weight] {
                assert_ne!(weight.denominator, 0);
                assert!(weight.numerator <= weight.denominator);
            }
        }
    }
    assert!(boots.bilinear_kernel(48, 0).is_none());
}

#[test]
fn real_source_rejects_missing_size_hash_and_dimension_failures_opt_in() {
    let Some(fixture) = RealFixture::open() else {
        return;
    };
    for id in NormalCardSourceId::ADDITIONAL_IMAGES {
        let reader = InterceptingReader::targeting(&fixture, id, Interception::Missing);
        let error = match NormalCardAssets::from_reader(&fixture.opening, &reader) {
            Ok(_) => panic!("missing {id:?} was accepted"),
            Err(error) => error,
        };
        assert!(matches!(
            error,
            NormalCardAssetError::Asset {
                id: actual,
                source: ClassicAssetError::MissingRequiredContent { .. }
            } if actual == id
        ));

        let reader = InterceptingReader::targeting(&fixture, id, Interception::WrongByteLength);
        let error = match NormalCardAssets::from_reader(&fixture.opening, &reader) {
            Ok(_) => panic!("wrong byte length for {id:?} was accepted"),
            Err(error) => error,
        };
        assert!(matches!(
            error,
            NormalCardAssetError::SourceSizeMismatch {
                id: actual,
                expected,
                ..
            } if actual == id && expected == id.expected_bytes()
        ));

        let reader =
            InterceptingReader::targeting(&fixture, id, Interception::SameLengthHashChange);
        let error = match NormalCardAssets::from_reader(&fixture.opening, &reader) {
            Ok(_) => panic!("wrong SHA-256 for {id:?} was accepted"),
            Err(error) => error,
        };
        assert!(matches!(
            error,
            NormalCardAssetError::SourceHashMismatch {
                id: actual,
                expected,
                ..
            } if actual == id && expected == id.expected_sha256()
        ));

        let reader = InterceptingReader::targeting(&fixture, id, Interception::WrongDimensions);
        let error = match NormalCardAssets::from_reader(&fixture.opening, &reader) {
            Ok(_) => panic!("wrong dimensions for {id:?} were accepted"),
            Err(error) => error,
        };
        assert!(matches!(
            error,
            NormalCardAssetError::DimensionMismatch {
                id: actual,
                expected,
                actual: PixelSize { width: 1, height: 1 }
            } if actual == id && expected == id.expected_size().unwrap()
        ));
    }
}

#[test]
fn canonical_manifest_and_build_are_rechecked_opt_in() {
    let Some(fixture) = RealFixture::open() else {
        return;
    };
    let mut reader = InterceptingReader::new(&fixture);
    reader.tamper_manifest = true;
    let error = match NormalCardAssets::from_reader(&fixture.opening, &reader) {
        Ok(_) => panic!("manifest inconsistent with provenance was accepted"),
        Err(error) => error,
    };
    assert!(matches!(
        error,
        NormalCardAssetError::Asset {
            id: NormalCardSourceId::UiManifest,
            source: ClassicAssetError::HashMismatch { .. }
        }
    ));

    let mut value: serde_json::Value = serde_json::from_slice(&fixture.provenance_bytes).unwrap();
    value["build_pin"]["build"] = serde_json::Value::String("not-the-pinned-build".to_string());
    let wrong_provenance = PackProvenance::from_json_bytes(&serde_json::to_vec(&value).unwrap())
        .expect("valid but wrong-build provenance");
    let mut reader = InterceptingReader::new(&fixture);
    reader.provenance_override = Some(wrong_provenance);
    let error = match NormalCardAssets::from_reader(&fixture.opening, &reader) {
        Ok(_) => panic!("wrong source build was accepted"),
        Err(error) => error,
    };
    assert!(matches!(
        error,
        NormalCardAssetError::SourceBuildMismatch {
            expected: NORMAL_CARD_SOURCE_BUILD,
            ..
        }
    ));
}
