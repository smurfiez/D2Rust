# d2s-classic-assets

Validated local Classic D2 media/metadata foundation for D2Rust. It is
renderer-independent: `d2s-bevy` consumes the geometry, decoded pages and
direction tables; nothing here imports Bevy or gameplay code.

## Interfaces for presentation

- **`AssetRelPath`** — portable relative URI with `/` only. Rejects empty
  paths, absolute roots, drives/schemes (`:`), backslashes, NUL/control
  characters, Windows-invalid characters, `%`/`#`, `.`/`..`, empty segments,
  trailing dot/space and Windows-reserved device names. Manifest strings are
  raw path text: this crate never percent-decodes them, so `%2e%2e`/`%2f` and
  fragments cannot appear. Nested paths use `AssetRelPath::join` (component
  concatenation, no escape). Native `to_path_under` is lexical only (pushes each
  validated component; `/` is never an OS separator alias); filesystem reads
  must go through `LocalClassicPack`. On web, the host concatenates `as_str()`
  to an explicitly mounted same-origin prefix as a raw path (encoding only at
  its URL boundary if needed, never decoding manifest strings).
- **`GridSheet`** (classes/units/missiles/npcs shape) — `directions` rows x
  `framesPerDirection` columns over one page (`file`), `frameWidth` x
  `frameHeight` cell, `originX`/`originY` anchor, optional `fps`, `events`,
  `shadow`. `frames_relative(direction, frame)` returns the 2D grid rect
  relative to the page; `index_of(direction, frame)` returns a bounds-checked
  `SheetFrame::Drawable(SourceRef)`.
- **Manifest wrappers** — `GridSheetManifest` is strictly nested
  `token -> mode -> sheet` (`classes.json`, `units.json`, `npcs.json`);
  `FlatGridSheetManifest` is strictly flat `token -> sheet` (`missiles.json`).
  Each rejects the other's shape explicitly and never treats sheet fields as
  mode names.
- **`PackedSheet`** (monster shape) — multi-page `pages` list, direction-major
  7-number frame tuples `[page, x, y, width, height, trimX, trimY]`, frame box
  anchor, optional `fps`/`events`. The extractor's empty sentinel
  `[0,0,0,1,1,0,0]` is parsed as `PackedFrame::Empty` and exposed as
  `SheetFrame::Empty`. `index_of(direction, frame)` is bounds checked and
  returns `SourceRef { page, source, trim, frame_box }`; `validate_with_page_sizes`
  checks page count and every source rect against actual PNG dimensions;
  `rgba_area_totals`/`total_rgba_bytes` compute `sum(width * height * 4)`.
- **Direction LUTs** — evidence in actual `d2rs/web/assets/itemArt-C93WoGHZ.js`
  (`Ws`/`bae`/`Rc`) and `itemArt--TgRdH_y.js` (`Rc`/`bae`) plus the extractor;
  `LUT8` `[4,0,5,1,6,2,7,3]` and `LUT16`
  `[4,8,0,9,5,10,1,11,6,12,2,13,7,14,3,15]`, with `INVERSE_LUT8`/`INVERSE_LUT16`
  for COF/gear `order` remapping (`bae`/`cofDirection`). `DirectionLut`
  exposes bucket lookups, inverse lookups and screen-vector facing mapping
  (`down=(0,1) -> 4`, `right=(1,0) -> 7`, `up=(0,-1) -> 6`,
  `left=(-1,0) -> 5` for both tables).
- **PNG pages** — `decode_png_rgba8` supports indexed 1/2/4/8-bit pages (with
  or without `tRNS`, expanded to RGBA8) and 8-bit RGBA, bounded by
  `PngDecodeLimits`; `read_png_dimensions` validates encoding and returns
  dimensions without decoding pixels. RGB8 (two frontend pages in the real
  snapshot), grayscale and other depths return visible `UnsupportedPng`.
  Decoding is per page, never an eager tree load. `decode_packed_page` checks
  PNG header vs decoded dimensions and an optional expected size;
  `decode_grid_sheet_page` checks the grid's expected page size. Nothing here
  claims every snapshot page is decodable.
- **Provenance gate and containment** — `PackProvenance` requires a Classic
  probe, completed run (`exitCode == 0`, no error), manifest integrity checks,
  hashed manifests and retained media roots. `ClassicPackReader` is the public
  synchronous read-only seam (`provenance()`, `read_verified_manifest`,
  `read_retained_file`) consumed by the bounded helpers. Native
  `LocalClassicPack` is compiled on non-WASM targets only and implements the
  trait by delegating to its existing guarded calls; `MemoryClassicPack` is the
  pure in-memory implementation that compiles natively and for `wasm32`
  without any `std::fs`. `LocalClassicPack` selects the
  snapshot root and provenance path explicitly, canonicalizes the root at open,
  and on every nested read rejects symlink components, non-directory
  intermediates, non-regular files, missing/dangling paths and canonical
  escapes under the root; it verifies manifest bytes/SHA-256, honors recorded
  hashes on retained reads, reports
  `MissingHash`/`HashMismatch`/`MissingRetained`/`MissingRequiredContent`/
  `SymlinkNotAllowed`/`PathEscapesRoot`/`NotRegularFile`/`NotDirectory`, and
  bounds every read with `LimitExceeded`. Trusted local packs are assumed
  immutable during reads; component checks plus canonical containment and
  post-open checks reject existing symlink regressions before content is
  returned, but std-only reads are not atomic against a hostile process
  concurrently mutating the root (see `provenance` module docs). No claim is
  made that concurrent races can never happen.
- **`ClassicPackReader` / `MemoryClassicPack` (staged browser transport
  reader protocol)** — `MemoryClassicPack::from_provenance_bytes` parses
  provenance with the exact `PackProvenance::from_json_bytes` method and holds
  immutable typed `AssetRelPath -> Box<[u8]>` bytes in a `BTreeMap`. Rust
  requires only what it needs: `require_manifest` accepts only paths hashed by
  provenance (`MissingHash` otherwise), and `require_retained_file` accepts
  only paths under a retained provenance media root (`MissingRetained`
  otherwise; component-wise `AssetRelPath::starts_with`, never textual prefix
  matching). `requests()`/`pending_requests()` return stable Rust-derived
  `PackRequest { kind, path }` lists with every `manifest` request first (path
  sorted) and requested `retained` files after (path sorted); repeat calls
  produce the same order. All paths use the `AssetRelPath` guard, so absolute,
  `.`/`..`, percent-encoded, fragment, drive/scheme, backslash and control
  forms cannot become requests or staged keys. `stage_file` supplies each
  requested path exactly once: post-seal writes (`SourceAfterSeal`),
  unrequested paths (`UnexpectedSource`), duplicates (`DuplicateSource`),
  unretained paths (`MissingRetained`), per-file/total budget overruns
  (`LimitExceeded` for per-file `subject = path` or total `subject = "memory
  pack total staged bytes"`) and exact manifest digest/length mismatches
  (`HashMismatch`) are explicit typed errors; failed supplies are atomic.
  `seal()` requires every requested file staged, every required manifest byte
  count and SHA-256 exact, every staged retained file rooted under a retained
  media root, and no unrequested staged path; it is atomic/resumable on
  failure, idempotent on success, and freezes bytes against later writes.
  `read_verified_manifest` verifies the exact provenance byte count and SHA-256
  on every call before returning bytes; `read_retained_file` rechecks root
  membership and the caller's `max_bytes`, verifies the exact-path manifest
  digest when provenance records one, and otherwise claims no tree hash or
  beyond-membership verification. Missing staged bytes are always
  `MissingRequiredContent`; there is no filesystem, artifact-root, URL or
  empty-bytes fallback. `MemoryPackLimits` defaults to 4 MiB per file (the
  existing `SLICE_MAX_FILE_BYTES` cap) and 16 MiB total and is configurable for
  a bounded scene; no full media tree is assumed downloaded. The bounded PNG
  decode helpers (`decode_grid_sheet_page`, `decode_packed_page`,
  `validate_slice`) and gear loaders are generic over
  `P: ClassicPackReader + ?Sized`, preserving existing `&LocalClassicPack`
  callers and limits.
- **Gear `.bin`** — `GearBinSheet::parse_decompressed` safely parses the
  evidenced version-1 layout (header, page sizes, 13-byte records, palette
  index payload) with checked bounds and typed `GearBinError`s. Shipped
  zlib-compressed `.bin` files are decompressed in-process through the
  workspace `flate2 = "1.1.11"` pin by `parse_gear_bin_file` /
  `decompress_gear_bin_zlib` with explicit `GearBinLimits` (defaults: 4 MiB
  compressed input, 64 MiB decompressed payload, 1,000,000 records, 64M page
  pixels, 4M pixels per frame rectangle). Input/decompressed/record/page/rect
  limits are checked as logical lengths/counts before the corresponding
  parse/allocation step; malformed or truncated zlib streams and trailing
  compressed bytes are typed errors, and already-decompressed bytes can still
  be submitted to the same `parse_decompressed` parser. These caps bound
  logical output lengths, not exact allocator capacity or process RSS: `Vec`
  and `read_to_end` may grow capacity geometrically above final length and
  allocators add overhead. `GearBinSheet::index_of` validates the public
  `frames` vector against the header using `get`, returning typed
  `InvalidFrameTable` after mutation instead of panicking; `GearBinError::FramePixelLimit`
  is enforced directly during record parsing. `compose_gear_frame_rgba8`
  expands one validated single-layer frame (palette index 0 transparent;
  nonzero indices map directly to palette RGB; alpha 255). Manifest aliases
  are not missing files: `gear/sorceress.json` has 1,289 sheet keys for 1,256
  unique `.bin` files (33 aliases), and across all seven class manifests the
  10,586 unique referenced `.bin` paths all exist in the local snapshot (audit
  result; no missing gear files were found).
- **Strict gear metadata** — `GearMetadata::from_json_bytes` parses `gear.json`
  (classes, base64 768-byte RGB palette, 21 named color codes, 8 color maps of
  `21 * 256` bytes, item base looks `layers`/`transform`/`weaponClass`/
  `twoHandedClass`, unique/affix color names) and
  `GearClassManifest::from_json_bytes` parses a class manifest
  (`token`, ordered `loadouts`, `anims` with fps/events/layers/optional shadow/
  optional blend/`order`, exact-case four-part `sheets` aliases). An omitted
  `shadow` field parses as `0`/false per the reference `shadow: !!i.shadow`
  default (15 real Barbarian layers omit it; all seven retained class
  manifests parse structurally), while explicit values must be integer `0` or
  `1`. `blend` is preserved as `Option<i32>`. Duplicate JSON keys, unknown or
  malformed fields, negative/overflow numbers, wrong base64/palette/color-map
  lengths, zero color remaps for nonzero source indices, non-hex/out-of-range
  `order` tokens, wrong order lengths and unsafe sheet stems are rejected with
  typed `GearMetadata` errors. These parsers cover the bounded composition
  path only; arbitrary item affix/set resolution, Items-metadata aliases and
  full rendering effects remain explicitly unsupported.
- **Gear loadout resolution and bounded composition API for `d2s-bevy` later**:
  - `GearClassProfile::sorceress_evidenced()` carries the read-only evidenced
    class definition defaults (`sorceress`/`SO`, default weaponClass `STF`,
    idle mode `NU`). **Class coverage is profile-limited:** this is the only
    curated/golden-validated built-in profile. The other six retained class
    manifests parse structurally, but callers must supply an explicit typed
    profile from later first-class game metadata (`GearClassProfile::new`) and
    no full catalog/loadout support is claimed.
  - `GearEquipment` / `EquippedGearItem` / `GearItemTint` / `GearOffHand` are
    typed equipment inputs for later game-metadata resolution. Tints are
    `None`, `Unique { name }`, `Affix { name }` or `Set { name }`; unknown item
    bases fail with `UnknownItem`, unknown uniques with `UnknownUnique`, and
    affix/set colors fail explicitly with `UnsupportedGearBin` (they require
    Items metadata beyond `gear.json`). Unique names use the evidenced
    normalization (`normalize_unique_name`: lowercase ASCII, optional leading
    `the` + whitespace stripped, non-alphanumerics removed).
  - `resolve_idle_gear_animation` / `resolve_gear_animation` return
    `ResolvedGearAnimation` with `ResolvedGearLayer`s in COF layer-index order
    preserving `shadow` and `blend` metadata and optional `GearTint` (transform
    plus color index). A loaded layer exposes `sheet_key()`/`sheet_stem()` as
    `Some` (stem is the **map value**, never the alias key). A hand slot
    (`RH`/`LH`/`SH`) with genuinely no equipment/loadout variant is represented
    as explicitly unloaded: `sheet_key() == None`, `sheet_stem() == None`,
    `unloaded_reason() == Some(GearUnloadedReason::HandEquipmentAbsent)`, and
    its slot/order is preserved for composition to skip (mirroring reference
    null/empty layer frames). This is the one-handed Eagle Orb/no-shield case:
    weapon and armor still draw; no shield is fabricated and `SH` never uses
    the armor `LIT` fallback (even if an `SH-LIT` sheet exists). Empty
    equipment selects the class-default loadout (Sorceress `STF` -> `RH: BST`;
    armor components default to literal `LIT`). Head items override `HD`, body
    items override torso layers, weapons/shields override hand layers. Armor
    components fall back to literal `LIT` when a chosen variant has no sheet
    (clearing that layer's tint). `bareHands` supplies missing `RH`/`LH`
    (`LIT`) only for manifests that declare it (never `SH`, never in the
    dual-wield branch). A hand variant assigned from equipped gear but missing
    its sheet, malformed items/slots, unknown animations/modes and missing
    armor sheets still fail closed. A weapon with `twoHandedClass` suppresses
    an equipped shield; two-handed main plus off-hand weapon fails closed.
    Dual-wield selects the first stable-sorted loadout whose `layers` contain
    `RH`/`LH` and whose animation has an `LH` layer (not a synthetic
    `LH-LIT-NU-*` sheet), prefers the combined-class animation when its
    animation has an `LH` layer, and resolves actual loadout/weapon hand
    variants (e.g. Assassin HT2 KTR/KTR, Barbarian 1SS HAX/HAX), failing closed
    when no dual setup resolves. Two-hand flags that only exist in Items
    metadata are not guessed.
  - `load_gear_bin_sheet` / `load_gear_bin_sheet_with_stats` /
    `load_resolved_gear_sheets` / `load_resolved_gear_sheets_with_stats` build
    `sprites/gear/<class>/<stem>.bin` from validated class/stem parts and read
    through `ClassicPackReader::read_retained_file` (retained `sprites/gear`
    root and bounded read; native `LocalClassicPack` additionally enforces
    canonical containment and symlink rejection, while `MemoryClassicPack`
    serves sealed in-memory bytes), then bounded-decompress and parse with the
    same parser. The resolved class-manifest map value is the `.bin` stem;
    alias keys are never used as file paths. `load_resolved_gear_sheets*`
    return one slot per resolved layer (`Vec<Option<...>>` in layer order);
    unloaded hand layers are `None` and no file is read for them.
    `gear_bin_asset_path` exposes the validated relative path.
  - `compose_resolved_gear_frame(metadata, resolved, sheets, direction, frame,
    pass, limits)` composes a tight RGBA8 `GearComposedFrame`
    (`bounds { x, y, width, height }`, `image`, `opaque_pixels`). `sheets`
    must have one slot per `resolved.layers()` entry (`Some` for loaded layers,
    `None` for unloaded hand layers; any mismatch is typed `MissingSheet` or
    `UnloadedLayerHasSheet`). Frame lookup uses the direct sprite direction `d`
    for the bin table and clamps the animation frame to
    `bin.framesPerDirection - 1`; COF `order` uses the inverse direction LUT
    `q = INVERSE_LUT[d]` and offset `(q * frames + frame) * layer_count`. A bin
    with a different direction count fails `BinDirectionMismatch`. Palette
    source index 0 is skipped before tinting; tinted nonzero pixels map through
    `colorMap[transform][colorIndex * 256 + p]`, otherwise `q = p`, with final
    alpha 255. Later layers in the COF chunk overwrite earlier opaque pixels.
    Union bounds (excluding unloaded/empty layers) and every loaded layer
    source rect/page/payload/conversion are validated before allocation;
    `GearComposeLimits` defaults cap tight canvas pixels (16M), RGBA output
    bytes (64 MiB) and per-layer pixels (4M). `GearFacing::from_vector` /
    `from_sprite_direction` expose the direction LUT mapping
    (`sprite_direction` for bin lookup, inverse-LUT `order_index`).
  - Explicit unsupported boundaries: `GearCompositionPass::Shadow` returns
    `UnsupportedGearBin` (shadow flags are preserved metadata, including the
    source default `0` for omitted fields; normal composition draws loaded
    layers regardless of the flag as the reference normal pass does). **Any**
    `blend` presence, including `blend: 0` (reference alpha 0.75 via `hSe`),
    returns `GearCompose(UnsupportedBlend)` until typed alpha/blend handling is
    implemented; only no-blend layers compose opaque normally. Affix/set colors
    return `UnsupportedGearBin`. Necromancer `S3` off-hand fetish layers/items
    (including real `Preserved Head`) also return typed `UnsupportedGearBin`
    rather than being treated as unloaded `SH` or a fabricated loadout. This is
    a bounded preliminary Sorceress (and explicitly typed subset) path; later
    first-class class/item metadata loaders must match these evidenced
    archetypes without guessing, and no fallback ever draws an unadorned hero.


## Browser transport reader protocol and limitations

This crate provides the pure Rust reader side only. It does **not** implement
HTTP, fetch, HTML/JS execution or a web host, and nothing here claims browser
pixels or a browser runtime frame. `MemoryClassicPack` compiles on native and
`wasm32` with no `std::fs` and no root-manifest or dependency changes;
`LocalClassicPack` is excluded from `wasm32`.

**Retained-subset trust scope:** provenance and the selected local pack are
trusted configuration. Top-level manifests and any exact retained path that
provenance also hashes are byte/SHA-256 checked before typed parsing. Other
retained files (for example `gear/sorceress.json`, `.bin` pages and PNG pages)
are checked only for retained-root membership, bounded size and strict
typed decoding; `media.tree_sha256` is not verified by `PackProvenance` and a
browser that fetches only the requested bounded subset must not claim full
media-tree authentication. Provenance parsing retains only probe/build
strings, relative manifest digests and relative media roots; it does not store
the raw provenance document or its absolute host paths. The browser host must
still avoid printing/embedding provenance bytes or machine paths.

**Browser host needs still owned by the parent/`Node_BROWSER` side:**

- Fetch only same-origin root-relative provenance
  (`/pack-provenance.json`, exact status 200, JSON content type, no redirect,
  no `Content-Range`/206, no HTML or artifact-root fallback) and pass the
  bounded bytes to `MemoryClassicPack::from_provenance_bytes`; never print or
  embed the raw provenance JSON or its absolute paths.
- Drive the Rust-derived request list: call `require_manifest` /
  `require_retained_file` and process `pending_requests()` in returned order
  (manifests first, then retained files). The host must not invent paths from
  JS strings or media-path conventions; the parent/Rust side derives paths with
  typed `AssetRelPath` values and helpers such as `gear_bin_asset_path`.
- For each request fetch `'/pack/' + request.path.as_str()` as a raw relative
  path (no manifest string percent-decoding), with same-origin credentials,
  `cache: 'no-store'`, `redirect: 'error'`, require status 200 and no
  `Content-Range`, reject HTML/wrong MIME (JSON for manifests/`.json`, PNG for
  `.png`, octet-stream for `.bin`; no content sniffing), enforce the
  `MemoryPackLimits` per-file/total byte caps while streaming (defaults 4 MiB /
  16 MiB), and then call `stage_file` once per request. Read
  `/pack/`/provenance bytes only from the explicitly configured host mounts
  (the web host already owns `/pack/` extension/symlink/containment checks);
  never use `std::fs`, synchronous XHR, a whole-pack blob or an artifact-root
  fallback in WASM.
- Present typed failures visibly (missing staged file, `HashMismatch`,
  `LimitExceeded`, `MissingRetained`, `MissingHash`, `UnexpectedSource`,
  `DuplicateSource`, `SourceAfterSeal`, strict JSON/PNG/bin decoder errors)
  instead of substituting empty bytes, an artifact or a colored placeholder;
  call `seal()` only after every request is supplied and before treating the
  pack as the sealed scene reader. No sealed bytes may mutate across retries;
  create a fresh memory pack for a reload.

Native debug/release tests and the WASM `--lib` check validate this reader
protocol; real browser loading, network fetch, WebGL2 rendering and screenshot
smoke remain separate parent/app work.

### Real bounded memory-pack opt-in

The same environment variables used by the native real gear opt-in also run a
memory-pack comparison that fetches nothing from disk inside the memory pack
itself: it reads local source bytes only in the test, stages the four bounded
scene manifests and 12 Rust-derived retained files into `MemoryClassicPack`,
seals it, compares every staged source byte with `LocalClassicPack`, and
requires the identical golden Sorceress direction 4 frame 0 bounds
`at(-40, -68) 54x72`, 1,132 opaque pixels and SHA-256
`17a71143f5acaefc515a2afc793ce4ec85d6304c5f497ba3222271ded8e5612c` plus
identical compressed/decompressed/payload gear stats:

```text
D2S_CLASSIC_ASSETS_ROOT=/Users/smurf/games/D2Rust/.local/imports/classic-sorceress-a1-0-2m/snapshot \
D2S_CLASSIC_ASSETS_PROVENANCE=/Users/smurf/games/D2Rust/.local/imports/classic-sorceress-a1-0-2m/provenance.json \
  cargo test -p d2s-classic-assets --locked --test memory_pack real_memory_pack_opt_in -- --nocapture
```

## Tests and real-media opt-in

`cargo test -p d2s-classic-assets --locked` runs only in-memory fixtures and
synthetic JSON; no real media is embedded or committed.

To validate a small bounded real local snapshot slice (no writes, no
network):

```text
D2S_CLASSIC_ASSETS_ROOT=/path/to/classic-snapshot \
  cargo test -p d2s-classic-assets --locked real_snapshot_opt_in -- --nocapture
```

`D2S_CLASSIC_ASSETS_PROVENANCE` overrides the provenance path; otherwise
`<root>/../provenance.json` and `<root>/provenance.json` are tried. The slice
verifies `monsters.json`, `timings.json` and `classes.json` hashes, checks all
`fallen1` modes against declared `monsters.json` RGBA bytes and timings,
decodes `fallen1` `NU`/`A1`/`DD` pages, and validates/decodes Sorceress `NU`
grid (`704x1456`). The example runs the same bounded check:

```text
cargo run -p d2s-classic-assets --locked --example validate_slice -- \
  /path/to/classic-snapshot /path/to/provenance.json
```

### Real bounded Sorceress gear composition opt-in

Set `D2S_CLASSIC_ASSETS_ROOT` to the explicit validated Classic snapshot
containing `gear.json` and `gear/sorceress.json` (the local retained copy is
`/Users/smurf/games/D2Rust/.local/imports/classic-sorceress-a1-0-2m/snapshot`,
not an alternate worktree path) and `D2S_CLASSIC_ASSETS_PROVENANCE` to its
provenance file. The bounded test verifies the local `gear.json` provenance
hash and the retained `gear/sorceress.json` hash, resolves the empty Sorceress
`STF`/`NU` loadout, reads the 8 actual compressed `.bin` pages through
`LocalClassicPack`, decompresses/parses them, and composes direction 4 frame 0
to the exact tight bounds `at(-40, -68) 54x72`, 1,132 opaque pixels and SHA-256
`17a71143f5acaefc515a2afc793ce4ec85d6304c5f497ba3222271ded8e5612c` (it prints
manifest hashes, actual compressed/decompressed bytes and one measured timing
sample; that sample is not a large-run FPS claim, and no image/archive/temp
output file is written). The same bounded opt-in also verifies the corrected
real regressions: Eagle Orb `1HS` with no shield (`SH` unloaded, exact tight
`at(-27, -64) 41x68`, 1,135 opaque pixels, SHA-256
`baee28e135e9e8c7697ab5b26de6e5334403b97a0f1ebc00a9c368946a0ff973`), Eagle
Orb + Buckler (all 9 layers loaded with `SH-BUC-NU-HTH`, exact `at(-27, -64)
46x68`, 1,224 opaque pixels, SHA-256
`498ef8e0aa2e4a9911b190b47da2c3871c14ab69bec0e2ab2773af4d10090596`), Short
Bow (`BOW`/`LH-SBW-NU-BOW`, exact `at(-14, -64) 32x68`, 1,025 opaque pixels,
SHA-256 `e897e579a8d36a944ffaaeb6ac98a4e25025ad6b3874ff75c8835007719b92e1`),
structural parsing of all seven real class manifests, Amazon `1HS-BL`
`blend: 0` metadata, Barbarian 15 missing-shadow defaults, real Assassin
`HT2`/Barbarian `1SS` dual-wield metadata resolution without `LH-LIT` sheets,
and typed Necromancer `S3` unsupported rejection. Those non-Sorceress checks
verify metadata/loadout corrections only; they do not claim complete class
catalog equipment, Items-metadata two-hand flags, affix/set colors or S3
support:

```text
D2S_CLASSIC_ASSETS_ROOT=/Users/smurf/games/D2Rust/.local/imports/classic-sorceress-a1-0-2m/snapshot \
D2S_CLASSIC_ASSETS_PROVENANCE=/Users/smurf/games/D2Rust/.local/imports/classic-sorceress-a1-0-2m/provenance.json \
  cargo test -p d2s-classic-assets --locked real_gear_sorceress_opt_in -- --nocapture
```

The read-only example runs the same bounded composition and prints the layer
resolution, order chunk, bounds, bytes, SHA-256 and timing without writing
files or using the network:

```text
cargo run -p d2s-classic-assets --locked --example compose_sorceress -- \
  /Users/smurf/games/D2Rust/.local/imports/classic-sorceress-a1-0-2m/snapshot \
  /Users/smurf/games/D2Rust/.local/imports/classic-sorceress-a1-0-2m/provenance.json
```

## Evidence notes

- Grid/packed layouts and tuple/empty conventions: read-only
  `/Users/smurf/games/d2-survivors-web/extracted/desktop/dist/extract-worker.cjs`
  (`writePackedSheet`, `packedFrameList`, `packFrameList`, `packSheet`).
- Direction tables and gear `order` inverse: actual d2rs files
  `d2rs/web/assets/itemArt-C93WoGHZ.js` (`Ws`/`bae`/`Rc`) and
  `d2rs/web/assets/itemArt--TgRdH_y.js` (`Rc`/`bae`), the extracted bundle
  used for gear packing (`d2-survivors-web/extracted/desktop/dist/web/assets/itemArt-B-9yAROa.js`),
  `extract-worker.cjs` (`clockwise`/`cofDirection`), and
  `.tools/d2rAI-toolkit` monster sheet study (`CLOCKWISE_8`, direction names).
- Gear composition evidence: read-only
  `d2-survivors-web/extracted/desktop/dist/web/assets/itemArt-B-9yAROa.js`
  (`aT` loadout/equipment resolution, `dT` layer resolution, `zCe` bin
  layout, `BCe` COF order, `LCe` tint string, `PCe` frame clamping, `kCe`
  unique-name normalization, `T5` two-handed check, `xCe`/`CCe` layer groups)
  plus the validated local `gear.json`, `gear/sorceress.json` and `.bin`
  files. No game bundle is executed and no media bytes are committed.
- Local classic snapshot contract: `docs/INTERFACES.md` §8 and
  `docs/CONTENT-SNAPSHOT.md`; fresh snapshot provenance is read-only and never
  copied into committed media.
