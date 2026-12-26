# D2Rust web host (Gate 0 Bevy probe)

Dependency-free local static server and bootstrap page for the Gate 0 Bevy
native+WASM rendering probe. It serves only the generated, gitignored
`artifacts/web` directory; it contains no game mechanics and no game assets.

- [`serve.mjs`](serve.mjs) — Node built-in static server (`GET`/`HEAD` only,
  `application/wasm` for `.wasm`, `text/javascript; charset=utf-8` for
  `.js`/`.mjs`, `Cache-Control: no-store`, `X-Content-Type-Options: nosniff`).
  Path traversal (plain, percent-encoded or backslash), drive/scheme
  separators, null bytes and symlink escapes are rejected with `403`/`400`.
- [`serve.test.mjs`](serve.test.mjs) — `node:test` coverage for MIME mapping,
  path safety and live HTTP behavior on an ephemeral port.
- [`../apps/d2s-web/web/index.html`](../apps/d2s-web/web/index.html) —
  self-contained bootstrap page (`<canvas id="bevy">`, module script importing
  the generated `./d2s_web.js` glue, no external JS/CSS/fonts/assets).
- [`../apps/d2s-web/src/shell.rs`](../apps/d2s-web/src/shell.rs) and
  [`../apps/d2s-desktop/src/shell.rs`](../apps/d2s-desktop/src/shell.rs) — the
  shared Gate 0 shell (clear color, `Camera2d`, one procedural colored square).
  The desktop binary does not depend on `d2s-web`; its configuration block is
  duplicated verbatim and compared byte for byte by unit tests in both crates.

The probe is not a playable game and no browser visual smoke is claimed by the
build commands alone.

## Requirements

- Rust `1.99.1` with the `wasm32-unknown-unknown` target (see
  [`../rust-toolchain.toml`](../rust-toolchain.toml)).
- `wasm-bindgen` CLI `0.2.130` on `PATH` (`cargo install wasm-bindgen-cli
  --version 0.2.130`, or the preinstalled binary). The crate pins
  `wasm-bindgen = "=0.2.130"` so the CLI and crate versions match.
- Node `26.x` (built-in `node:http`, `node:test`; no npm packages).

## Commands (run from the repository root)

### 1. Native shell

```bash
cargo fmt --all -- --check
cargo test --workspace --locked
cargo build -p d2s-desktop --locked
./target/debug/d2s-desktop
```

The native window shows one procedural orange square centered on a dark
background; closing the window exits with `AppExit::Success` (code 0).

### 2. WASM shell (release) and wasm-bindgen glue

```bash
cargo build -p d2s-web --target wasm32-unknown-unknown --release --locked
wasm-bindgen --target web --out-dir artifacts/web --out-name d2s_web target/wasm32-unknown-unknown/release/d2s_web.wasm
cp apps/d2s-web/web/index.html artifacts/web/index.html
```

Output in `artifacts/web/` (ignored by Git, never committed):

- `d2s_web.js` — generated ES module glue; default export `init()` fetches
  `d2s_web_bg.wasm` relative to the module URL, instantiates it and invokes the
  `#[wasm_bindgen(start)]` entrypoint (`__wbindgen_start`).
- `d2s_web_bg.wasm` — release wasm binary (WebGL2 via the GL backend,
  `WgpuSettingsPriority::WebGL2`).
- `d2s_web.d.ts`, `d2s_web_bg.wasm.d.ts` — generated TypeScript glue types
  (informational, not referenced by `index.html`).
- `index.html` — copied bootstrap page.

Do not commit generated bindgen JS/WASM; `artifacts/` stays in `.gitignore`.

### 3. Serve the generated bundle

```bash
node web-host/serve.mjs
# or: node web-host/serve.mjs --root artifacts/web --host 127.0.0.1 --port 8080
```

Then open the printed `http://127.0.0.1:<port>/` URL in a WebGL2-capable
browser. The canvas `#bevy` fills the viewport (`fit_canvas_to_parent`); the
probe draws the same orange square. Use `--port 0` to pick a free port.

### 4. Host tests

```bash
node --test web-host/serve.test.mjs
```

## Dependency selection (Gate 0 probe)

Both crates select the same restricted Bevy feature set and never default
features:

```toml
bevy = { version = "=0.20.1", default-features = false, features = [
  "2d_bevy_render",
  "default_app",
  "bevy_winit",
  "mouse",
  "keyboard",
] }
```

- Linux targets add `x11` and `wayland` only.
- The WASM target adds `webgl2` only, plus wasm-only `wasm-bindgen = "=0.2.130"`
  and `console_error_panic_hook = "=0.1.7"`.
- Not enabled: default features, `multi_threaded`, 3d/ui collections, glTF,
  PBR, gamepad, clipboard, sysinfo, audio, webgpu.

## Remaining gaps (Gate 0)

- The shell is a rendering probe, not a playable game: no simulation, no
  content, no input handling beyond the enabled Bevy plugins.
- The duplicated shell configuration in `apps/d2s-desktop` and `apps/d2s-web`
  is a Gate 0 stopgap; Gate 1 moves the duplication into the registered `d2s-bevy` crate.
- Browser runtime smoke (loading the page in a real browser) is recorded by
  integration, not by these build commands. Native visual smoke is reported
  separately by the implementing thread.
