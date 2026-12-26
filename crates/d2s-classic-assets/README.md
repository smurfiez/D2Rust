# d2s-classic-assets

Validated local Classic D2 media/metadata foundation for D2Rust. It is
renderer-independent: `d2s-bevy` consumes the geometry, decoded pages and
direction tables; nothing here imports Bevy or gameplay code.

## Interfaces for presentation

- **`AssetRelPath`** — portable relative URI with `/` only. Rejects empty
  paths, absolute roots, drives/schemes (`:`), backslashes, NUL/control
  characters, Windows-invalid characters, `.`/`..`, empty segments, trailing
  dot/space and Windows-reserved device names. Nested paths use
  `AssetRelPath::join` (component concatenation, no escape) and resolve under
  a host-selected root with `to_path_under`, which pushes each validated
  component individually (`/` is never treated as an OS separator alias).
- **`GridSheet`** (classes/units/missiles/npcs shape) — `directions` rows x
  `framesPerDirection` columns over one page (`file`), `frameWidth` x
  `frameHeight` cell, `originX`/`originY` anchor, optional `fps`, `events`,
  `shadow`. `frames_relative(direction, frame)` returns the 2D grid rect
  relative to the page; `index_of(direction, frame)` returns a bounds-checked
  `SheetFrame::Drawable(SourceRef)`.
- **`PackedSheet`** (monster shape) — multi-page `pages` list, direction-major
  7-number frame tuples `[page, x, y, width, height, trimX, trimY]`, frame box
  anchor, optional `fps`/`events`. The extractor's empty sentinel
  `[0,0,0,1,1,0,0]` is parsed as `PackedFrame::Empty` and exposed as
  `SheetFrame::Empty`. `index_of(direction, frame)` is bounds checked and
  returns `SourceRef { page, source, trim, frame_box }`; `validate_with_page_sizes`
  checks page count and every source rect against actual PNG dimensions;
  `rgba_area_totals`/`total_rgba_bytes` compute `sum(width * height * 4)`.
- **Direction LUTs** — `LUT8` `[4,0,5,1,6,2,7,3]` and `LUT16`
  `[4,8,0,9,5,10,1,11,6,12,2,13,7,14,3,15]`, with `INVERSE_LUT8`/`INVERSE_LUT16`
  for COF/gear `order` remapping (`bae`/`cofDirection`). `DirectionLut`
  exposes bucket lookups, inverse lookups and screen-vector facing mapping
  (`down=(0,1) -> 4`, `right=(1,0) -> 7`, `up=(0,-1) -> 6`,
  `left=(-1,0) -> 5` for both tables).
- **PNG pages** — `decode_png_rgba8` supports 8-bit indexed (with `tRNS`
  expanded to RGBA8) and 8-bit RGBA inputs only, bounded by
  `PngDecodeLimits`; `read_png_dimensions` validates encoding and returns
  dimensions without decoding pixels. Other encodings return
  `UnsupportedPng`. Decoding is per page, never an eager tree load.
- **Provenance gate** — `PackProvenance` requires a Classic probe, completed
  run (`exitCode == 0`, no error), manifest integrity checks, hashed
  manifests and retained media roots. `LocalClassicPack` selects the snapshot
  root and provenance path explicitly, verifies manifest bytes/SHA-256,
  reports `MissingHash`/`HashMismatch`/`MissingRetained`/`MissingRequiredContent`
  and bounds every read with `LimitExceeded`.
- **Gear `.bin`** — `GearBinSheet::parse_decompressed` safely parses the
  evidenced version-1 layout (header, page sizes, 13-byte records, palette
  index payload) with checked bounds and typed `GearBinError`s. Shipped
  zlib-compressed `.bin` files return `UnsupportedGearBin` (no approved zlib
  dependency in this crate); hosts may decompress at their boundary and call
  `parse_decompressed`. Palette remap/color transforms, COF `order` layer
  packing, loadout resolution, tinting and composition are not implemented
  and fail explicitly with `UnsupportedGearBin` through
  `compose_gear_frame_rgba8` rather than silently rendering an unadorned hero.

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

## Evidence notes

- Grid/packed layouts and tuple/empty conventions: read-only
  `/Users/smurf/games/d2-survivors-web/extracted/desktop/dist/extract-worker.cjs`
  (`writePackedSheet`, `packedFrameList`, `packFrameList`, `packSheet`).
- Direction tables and gear `order` inverse: `d2rs` web bundle
  `itemArt-*.js` (`Ws`/`bae`/`Rc`), `extract-worker.cjs`
  (`clockwise`/`cofDirection`), and `.tools/d2rAI-toolkit` monster sheet
  study (`CLOCKWISE_8`, direction names).
- Local classic snapshot contract: `docs/INTERFACES.md` §8 and
  `docs/CONTENT-SNAPSHOT.md`; fresh snapshot provenance is read-only and never
  copied into committed media.
