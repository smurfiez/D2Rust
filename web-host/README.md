# D2Rust web host (Gate 1 demonstration shell)

Dependency-free local static server and bootstrap page for the Gate 1 Bevy
native+WASM demonstration shell. It serves only the generated, gitignored
`artifacts/web` directory, plus an explicit opt-in read-only mount of
player-owned local pack files under `/pack/`. It contains no game mechanics, no
committed game assets, no write API, no application server and no replay
management.

- [`serve.mjs`](serve.mjs) — Node built-in static server (`GET`/`HEAD` only,
  `application/wasm` for `.wasm`, `text/javascript; charset=utf-8` for
  `.js`/`.mjs`, `Cache-Control: no-store`, `X-Content-Type-Options: nosniff`).
  Path traversal (plain, percent-encoded or backslash), drive/scheme
  separators, null bytes and symlink escapes are rejected with `403`/`400`.
- [`serve.test.mjs`](serve.test.mjs) — `node:test` coverage for MIME mapping,
  artifact path safety and live HTTP behavior on an ephemeral port.
- [`serve.pack.test.mjs`](serve.pack.test.mjs) — `node:test` coverage for the
  `--pack-root` opt-in (`/pack/` disabled 404, validated relative asset paths,
  extension allowlist, traversal/drive/scheme/symlink denial, missing pack
  root, unchanged artifact behavior, CLI argument and error handling).
- [`../apps/d2s-web/web/index.html`](../apps/d2s-web/web/index.html) —
  self-contained bootstrap page (`<canvas id="bevy">`, module script importing
  the generated `./d2s_web.js` glue, status element and error text, no external
  JS/CSS/fonts/assets).
- [`../apps/d2s-web/src/lib.rs`](../apps/d2s-web/src/lib.rs) and
  [`../apps/d2s-desktop/src/main.rs`](../apps/d2s-desktop/src/main.rs) — thin
  app entrypoints that invoke the shared `d2s-bevy` public app builder. There is
  no duplicated shell in the apps: window configuration, renderer selection,
  clear color and the procedural demonstration scene live in `crates/d2s-bevy`.
  The web entrypoint keeps the `wasm-bindgen` start lifecycle; the desktop
  binary keeps native window-close exit behavior.

This is a Gate 1 demonstration shell only, not a playable game. No browser
visual smoke is claimed by the build commands alone.

## Requirements

- Rust `1.99.1` with the `wasm32-unknown-unknown` target (see
  [`../rust-toolchain.toml`](../rust-toolchain.toml)).
- `wasm-bindgen` CLI `0.2.130` on `PATH` (`cargo install wasm-bindgen-cli
  --version 0.2.130`, or the preinstalled binary). The crate pins
  `wasm-bindgen = "=0.2.130"` so the CLI and crate versions match.
- Node `26.x` (built-in `node:http`, `node:fs`, `node:test`; no npm packages or
  extra dependencies).

## Commands (run from the repository root)

### 1. Native demonstration shell

```bash
cargo fmt --all -- --check
cargo test -p d2s-desktop --locked
cargo build -p d2s-desktop --locked
./target/debug/d2s-desktop
```

The native window shows one procedural orange square centered on a dark
background; closing the window exits with `AppExit::Success` (code 0).

### 2. WASM shell (release) and wasm-bindgen glue

```bash
cargo test -p d2s-web --locked
cargo build -p d2s-web --target wasm32-unknown-unknown --release --locked
wasm-bindgen --target web --out-dir artifacts/web --out-name d2s_web target/wasm32-unknown-unknown/release/d2s_web.wasm
cp apps/d2s-web/web/index.html artifacts/web/index.html
```

Output in `artifacts/web/` (ignored by Git via `**/artifacts/`, never
committed):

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
demonstration shell draws the same orange square. Use `--port 0` to pick a free
port.

### 4. Host tests

```bash
node --test web-host/serve.test.mjs
node --test web-host/serve.pack.test.mjs
```

These tests use only Node built-ins and no extra dependencies.

## CLI options and error handling

```text
Usage: node web-host/serve.mjs [--root <dir>] [--host <addr>] [--port <n>] [--pack-root <dir>]

  --root <dir>       directory to serve (default: artifacts/web in this repo)
  --host <addr>      listen address (default: 127.0.0.1)
  --port <n>         listen port (default: 8080; 0 picks a free port)
  --pack-root <dir>  opt in to serving player-owned pack files read-only
                     under the exact /pack/ URL prefix (default: disabled)
  --help             show this message
```

- Both the web root and an explicit pack root are validated at startup with
  `realpath` and must resolve to existing directories. Symlinked root paths are
  resolved to their real directory before serving.
- Unknown arguments, missing option values, empty `--pack-root` values and
  invalid ports print the error plus usage to stderr and exit with code `2`.
- A missing or non-directory web root prints `web root is not readable` /
  `web root is not a directory` with a build hint and exits with code `1`.
- A missing or non-directory pack root prints `pack root is not readable` /
  `pack root is not a directory` with a hint and exits with code `1`; the server
  does not start.
- `--help` prints the usage above and exits with code `0`.
- On startup the server logs the resolved web root URL and either
  `Pack files: <real path> read-only at /pack/` or `Pack files: disabled`.

## Player-owned local pack files (`--pack-root`)

Pack serving is **off by default**. Without `--pack-root`, every `/pack/`
request returns `404`; default static exposure remains limited to the generated
`artifacts/web` directory.

```bash
node web-host/serve.mjs --pack-root /path/to/player-owned-pack
# examples:
curl -i http://127.0.0.1:8080/pack/metadata.json
curl -i http://127.0.0.1:8080/pack/sprites/sheet.png
curl -i -X PUT http://127.0.0.1:8080/pack/metadata.json   # 405, read-only
```

Rules:

- Only requests whose raw path starts with the exact `/pack/` prefix are mapped
  to the pack root. Unrelated paths (`/pack`, `/packx/...`, `/packs/...`,
  `/other/...`) return `404` or follow normal artifact resolution; there is no
  arbitrary root fallback and no reassignment of other prefixes.
- The suffix after `/pack/` must be a validated asset relative path: non-empty,
  forward-slash-separated segments only, no traversal (`..`, encoded or
  backslash forms), no drive or scheme separators (`C:`, `foo:bar`, `http://`,
  `file://`), no absolute path forms (`//...`, `%2F...`), no empty or `.`
  segments, and no null bytes or malformed percent-encoding. Violations return
  `403` or `400`.
- Only allowlisted passive media/metadata extensions are served from the pack
  root: `.png`, `.jpg`, `.jpeg`, `.webp`, `.gif`, `.json`, `.bin`, `.dat`,
  `.ogg`, `.wav`, `.mp3`. HTML, JavaScript, SVG, WASM, executables, extensionless
  files and other unknown extensions are denied with `403` even when a matching
  file exists. The request URL extension and the real resolved file's extension
  must both be allowlisted.
- Symlinks are allowed only when their real path stays contained inside the
  real pack root; escaping symlinks return `403`. Directories and other
  non-regular files are never listed, mapped to `index.html` or streamed, and
  pack requests never fall back to `index.html` or the artifact root.
- **Real-target type semantics:** on every pack request the host resolves the
  requested path with `realpath`, which follows symlink chains to the final
  target rather than stopping at an intermediate link. Containment is checked
  against the resolved real pack root, and the extension allowlist is
  revalidated against the real target's last path component, not only the URL
  extension (for example `/pack/alias.json -> secret.js` and
  `/pack/alias.png -> secret.txt` return `403`, as do direct requests for
  those files). The response `Content-Type` is derived from that validated real
  target extension, never from the URL extension alone. This assumes the
  immutable local pack-root model: the pack root is trusted player-owned data,
  every request re-resolves and revalidates, and hostile same-user file
  replacement races are outside this local host's sandbox contract rather than
  silently weakening these checks.
- Pack responses are read-only (`GET`/`HEAD`; every other method returns `405`
  with `Allow: GET, HEAD`), carry `Cache-Control: no-store` and
  `X-Content-Type-Options: nosniff`, and never fall back to the artifact root.
  If a configured pack root becomes missing or is not a directory, `/pack/...`
  requests return `404`.
- This host only serves bytes. It does not parse, validate, install or manage
  packs, expose any write/upload API, act as an application server, or provide
  replay management.

## Shared Bevy shell

Both app crates depend on the shared `d2s-bevy` library for the app builder,
window configuration, renderer selection and demonstration scene. The apps do
not duplicate those constants or setup code. Native and WASM builds invoke the
same builder (`d2s_bevy::build_app()`); only the `wasm-bindgen` start entrypoint
and native `main` return `d2s_bevy::AppExit` live in the apps. The shared crate
also owns logical-session identity metadata: `APP_NAME` (`D2Rust`),
`APP_VERSION` (shared crate/workspace version), `GATE_LABEL` (`Gate 1 Classic 2D
presentation`) and `WINDOW_TITLE`; `d2s-web` re-exports the name/version/label
for the web entrypoint and matches the page title to `WINDOW_TITLE`.

## Remaining gaps (Gate 1)

- The shell is a demonstration rendering support, not a playable game: no
  simulation, no content, no input handling beyond the enabled Bevy plugins and
  no game media required for this scaffold proof.
- Browser runtime smoke (loading the page in a real browser) and native visual
  smoke are recorded by integration, not by these build and host tests.
