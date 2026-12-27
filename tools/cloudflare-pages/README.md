# Cloudflare Pages static-asset build and 25 MiB per-file gate

This directory contains the reproducible static-asset packaging and budget
gate for the D2Rust Classic WASM shell:

- `build.sh` — builds `d2s-web` for `wasm32-unknown-unknown`, runs pinned
  `wasm-bindgen`, runs pinned `wasm-opt -Oz` **after** bindgen, and publishes a
  separate, fixed static directory at `artifacts/pages/` (ignored by git).
- `publish.mjs` — bundle-atomic publication with rollback: validates the
  complete staged bundle, swaps the complete directory into `artifacts/pages`,
  re-runs the full gate on the published directory, installs the size report
  atomically, and restores the previous pages and report on any failure before
  commit.
- `check-size.mjs` — fail-closed static-file budget and entry-point checker
  for that directory (Node built-ins only, no dependencies), with
  identity-revalidated / descriptor-relative traversal and bounded executable
  import/wasm-reference extraction.
- `check-size.test.mjs`, `build.test.mjs` — `node:test` suites covering the
  budget gate, entry-reference validation, traversal/root-swap regressions,
  publication/report rollback and negative safety controls.

## Scope and non-goals

- **Static Cloudflare Pages assets only.** The output is a plain directory of
  static files suitable for per-file size auditing. The user explicitly chose
  Pages static assets; the generic Cloudflare skill recommendation to use
  Workers for new sites is intentionally **not** applied here.
- **No deployment, account, API token or Cloudflare configuration.** No
  `wrangler.toml`, no `_worker.js`, no Pages Functions, no Workers code, no
  backend, no server-side fallback generator and no remote upload. Nothing in
  this directory signs in to or configures Cloudflare.
- **No media or private pack content.** `artifacts/pages/` receives only the
  tracked `apps/d2s-web/web/index.html`, the wasm-bindgen generated
  `d2s_web.js` / `d2s_web_bg.wasm` and optional declarative `.d.ts` output.
  It never copies `.local/imports`, source pack objects, images, audio,
  archives, `.wasm` maps, `web-host/serve.mjs`, `__blocked.html` or any file
  from `artifacts/web/`. It does not download anything.
- **Not a deployment-readiness claim.** Passing the per-file gate proves the
  measured uncompressed file inventory is within the enforced limits and that
  the required static entry points/references are present. It does not prove
  Cloudflare would accept a deployment, does not test an account, and does not
  establish that `wasm-opt -Oz` preserves every engine/replay outcome (see
  below).

## Pinned toolchain and provisioning

The build uses the workspace's existing `rust-toolchain.toml` and unchanged
root Cargo profiles (`[profile.release] opt-level = 3`, `lto = "thin"`,
`codegen-units = 1`, `panic = "abort"`). No fast-math or changed optimization
semantics are enabled, and no Rust/Cargo dependency is added.

- **wasm-bindgen CLI:** must report exactly `wasm-bindgen 0.2.130`
  (`wasm-bindgen --version`). A missing or mismatched CLI fails before
  compiling.
- **wasm-opt:** must be binaryen version 133 from cargo crate
  `wasm-opt` 0.133.0 and report exactly
  `wasm-opt version 133 (version_133)`.
- **Node:** only built-in modules are used; Node is already required by the
  repository.

Provision the pinned optimizer into the ignored, workspace-local tool folder
(no global install, no user-wide configuration):

```sh
cargo install wasm-opt --version 0.133.0 --locked \
  --root target/tooling/wasm-opt
```

`build.sh` resolves `wasm-opt` in this order:

1. `D2S_WASM_OPT` if the variable is set (a set-but-empty value fails; an
   invalid path or wrong version fails and does **not** fall back);
2. `target/tooling/wasm-opt/bin/wasm-opt` in this worktree, if that path exists
   (an existing but broken/wrong-version candidate fails and does **not** fall
   back to PATH);
3. `wasm-opt` on `PATH`.

If none is valid, the build fails with a clear error. Optimization is never
silently skipped, and an unoptimized wasm is never published as host-ready.

## Build command

```sh
tools/cloudflare-pages/build.sh
```

The command takes no arguments, is safe from any working directory, resolves
the repository root from its own script location, and uses Bash argument
arrays (no `eval`, no string-split command construction). It performs:

1. **Prechecks before writing or compiling:** refuses a symlink at
   `artifacts/` or `artifacts/pages/`, refuses a non-directory or a canonical
   path escaping `<repo>/artifacts/`, and refuses unexpected or non-regular
   entries already in `artifacts/pages/`.
2. **Tool verification:** `cargo`, `node`, pinned `wasm-bindgen` and pinned
   `wasm-opt` (all resolved before creating output or invoking `cargo`).
3. **Compile:**
   `cargo build -p d2s-web --target wasm32-unknown-unknown --release --locked`.
4. **Fresh staging directory:** `artifacts/.pages-stage.XXXXXX` (ignored,
   owned by this run; removed on exit by a guarded trap that only deletes that
   exact staging prefix).
5. **Bindgen:** `wasm-bindgen --target web --out-dir <stage> --out-name d2s_web
   target/wasm32-unknown-unknown/release/d2s_web.wasm`, then copies the
   tracked `apps/d2s-web/web/index.html` into the stage.
6. **Optimization after bindgen:** `wasm-opt -Oz <stage>/d2s_web_bg.wasm -o
   <stage>/.d2s_web_bg.wasm.wasm-opt.tmp`; only on optimizer success is the
   temporary file atomically renamed over the intended `d2s_web_bg.wasm`
   filename. Before/after uncompressed byte counts are printed. A `wasm-opt`
   failure aborts the build with the previously published output untouched.
7. **Staged allowlist and gate:** staged entries must be top-level regular
   files from `{index.html, d2s_web.js, d2s_web_bg.wasm, d2s_web.d.ts,
   d2s_web_bg.wasm.d.ts}` with the three core files non-empty (staging
   directory mode set to 0755). `check-size.mjs` runs on the stage before
   anything is published; `publish.mjs` validates the complete staged bundle
   again before publication.
8. **Bundle-atomic publish with rollback (`publish.mjs`):** the complete
   previous `artifacts/pages` directory (if any) is renamed to an owned backup
   `.pages-prev.<pid>-<rand>`, then the complete staged directory is renamed
   into `artifacts/pages` (same `artifacts/` filesystem). There is no per-file
   publication into `artifacts/pages` and no `rm -rf` of `artifacts/`,
   `artifacts/pages/` or any arbitrary directory. An unexpected leftover in
   `artifacts/pages/` (for example a stale file, symlink or non-regular entry)
   makes the build fail and asks for manual removal; the build never purges
   it.
9. **Final gate and diagnostic report:** the full checker re-runs on the
   published `artifacts/pages/` directory. Only after that gate passes is the
   report JSON written to an owned temp file in `artifacts/` and atomically
   renamed to `artifacts/cloudflare-pages-size-report.json` (outside the
   scanned root, ignored, never committed). The previous report (if any) is
   moved to an owned backup before the rename and restored on failure. Any
   error before commit (stage/final gate failure, report destination
   symlink/directory/race rejection, report write/rename/verification
   failure, or injected late failure) rolls back both `artifacts/pages` and
   the report to the previous complete state (or to previous absence on a
   first build). After commit, owned old-page/report backups are removed with
   guarded, allowlist-only deletion.

### Publication and rollback semantics

- The prior published directory and report are never modified before the
  staged bundle is fully validated and the report destination is checked.
- A report destination that is a symlink or non-regular entry is rejected
  before any `artifacts/pages` rename, so a changed new bundle cannot disturb
  the prior publication or the symlink target.
- After the new complete directory is renamed into `artifacts/pages`, the
  final gate re-hashes the published files and produces the final report
  content. If anything later fails (including installing/verifying the report
  or an error raised immediately after report installation), the installed
  report is removed by recorded identity, the old report is restored from its
  backup, the failed new bundle is moved back to its owned stage path (or an
  owned rollback directory if that path is occupied), and the old pages
  directory is renamed back to `artifacts/pages`. On a first build the failed
  publication is rolled back to absence.
- Report precheck and late hooks are re-validated before installing the
  report; `rename(2)` never follows a final-component symlink, so a symlink
  swapped in at the last instant cannot redirect report bytes outside
  `artifacts/`; the target is verified after install by identity/content hash.
- Rename swap requires `artifacts/` and the stage/backup paths to remain on
  one filesystem (they are subdirectories of `<repo>/artifacts/`). There is a
  short window between the old-pages rename and the new-pages rename where
  `artifacts/pages` does not exist; this is not a sync-free atomic commit of
  both directory and report across crashes. A hard kill/power loss in that
  window can leave owned `.pages-stage.*`/`.pages-prev.*` directories (never
  mixed file contents); recovery is manual/rerun, not journaled. See the
  concurrency notes below for the stable-tree assumption.

### Validation integration point (parent-owned)

`tools/validate-workspace.sh` is integration-owned and was **not** edited by
this work. After independent review, the integration parent can add an
invocation of `tools/cloudflare-pages/build.sh` (after the pinned
`wasm-bindgen` setup, with the pinned optimizer provisioned at
`target/tooling/wasm-opt` or via `D2S_WASM_OPT`) and run
`node --test tools/cloudflare-pages/check-size.test.mjs
tools/cloudflare-pages/build.test.mjs`. The existing validator's
`artifacts/web` output is left untouched.

## Size checker (`check-size.mjs`)

```sh
node tools/cloudflare-pages/check-size.mjs \
  --root artifacts/pages \
  [--json artifacts/cloudflare-pages-size-report.json] \
  [--warn-bytes <n>] \
  [--wasm-opt-version "<diagnostic version>"]
```

- **Immutable hard cap:** `26,214,400` bytes (25 MiB) **uncompressed on-disk
  file bytes per file**. There is no environment variable, configuration file
  or CLI flag that raises or bypasses it. Exactly `26,214,400` bytes is
  allowed; `26,214,401` bytes is rejected. `--warn-bytes <n>` can only set a
  lower advisory warning threshold (`0..26,214,400`); exceeding it adds a
  warning but never changes the hard cap, and a value above the cap is an
  argument error.
- **File-count gate:** at most `20,000` regular files (Cloudflare Pages'
  documented per-deployment file limit). Enumeration stops fail-closed with
  `ERR_TOO_MANY_FILES`.
- **Budget basis — uncompressed bytes:** bytes are measured from the actual
  regular file descriptors (`fstat` + the bytes read and SHA-256 hashed).
  Compressed transfer size, gzip/Brotli ratio and archive/zip estimates are
  never used to compute the budget; defensively, a wrong compression ratio
  cannot make an oversized file pass. Auto-zip pack numbers are not used as
  pass evidence.
- **Complete inventory, no ignore list:** every regular file under `--root`
  is recursively counted, including unknown extensions, nested files and
  declarative `.d.ts` output. Nothing in the intended output is skipped.
- **Fail-closed filesystem handling:** `--root` must exist, be a real
  directory (not a symlink) and not be a filesystem root; its device:inode
  identity is recorded by `validateRoot`. `checkStaticDirectory` revalidates
  that identity before scanning, opens the root with
  `O_RDONLY|O_DIRECTORY|O_NOFOLLOW`, compares the opened descriptor identity
  with the recorded identity, and revalidates the original root pathname
  identity again after scanning. A root renamed/replaced by a symlink or a
  different real directory between validation and scanning, or during
  scanning, fails with `ERR_ROOT_CHANGED` and never reports outside files as
  within the limit. Entries are read with `readdir(..., withFileTypes: true,
  encoding: "buffer")` and `lstat`. Symbolic links (file or directory,
  including escapes outside the root) are rejected, never followed.
  Non-regular entries (FIFO, socket, device), unreadable directories/files,
  entries whose name contains a path separator or NUL, directory cycles and
  nesting deeper than 64 levels are rejected. Files are opened with
  `O_NOFOLLOW`, the opened descriptor identity is compared with the directory
  entry identity, and the descriptor's identity/size/mtimeNs/ctimeNs is
  checked again after hashing; an observed change fails with
  `ERR_FILE_CHANGED` and discards the hash. Oversized files are rejected from
  `fstat` alone and never read (safe for sparse files). Any failure exits
  non-zero with a typed error code, the relative filename (JSON-quoted/escaped
  for human output; raw-byte non-UTF8 names are rendered with `\xNN` escapes
  and counted in `nonUtf8FileNameCount`) and exact bytes where one exists.
  Filesystem error messages are reduced to error codes so absolute host paths
  are not echoed.
- **Entry-point content checks (not just names or substrings):**
  - `index.html` must be a non-empty regular file at the root. A bounded
    tokenizer validates executable script elements only: HTML comments are
    removed; every `<script>` must have an allowed executable JS/module type
    and no `src` (or exactly `./d2s_web.js`); inline scripts are tokenized
    (comments/strings/template literals/regex literals distinguished) and all
    module specifiers (static import, side-effect import, export-from,
    dynamic literal import) must be exactly `./d2s_web.js`. A
    `./d2s_web.js` occurrence only in an HTML/JS comment or unrelated string
    is not an executable import and fails; non-literal dynamic imports are
    rejected as unverifiable; at least one executable entry reference is
    required.
  - `d2s_web.js` must be a non-empty regular file at the root. The same
    bounded tokenizer collects executable string/template literals containing
    `.wasm` (comments and regex literals are ignored). Every such literal must
    be a plain relative/root specifier resolving to exactly root
    `d2s_web_bg.wasm`; subdirectories (`sub/d2s_web_bg.wasm`), decoys
    (`decoy_bg.wasm`), conflicting multiple references, `..`, query/hash,
    percent-encoding, backslashes and foreign origins are rejected. At least
    one executable `new URL("d2s_web_bg.wasm", import.meta.url)` (or
    `./`/root-slash equivalent resolving to the same root path) is required;
    a string mention alone or a decoy module does not satisfy it.
  - `d2s_web_bg.wasm` must be a non-empty regular file whose first 8 bytes are
    the WebAssembly magic and version `00 61 73 6d 01 00 00 00`. Every
    `.wasm` file in the output (including any additional static wasm module)
    is checked for the same real header, so a text file renamed to `.wasm`
    fails.
  - A directory with a required entry's name is rejected as missing.
  - This is a bounded static structure audit for the pinned static entry
    shape, not a general HTML/JavaScript parser or interpreter.
- **No code execution:** the checker never executes, imports or
  JavaScript-evaluates downloaded/scanned HTML, JS or wasm. It only reads
  bytes, hashes them and statically tokenizes the entry HTML/JS references
  described below with its bounded lexer.
- **Exit codes:** `0` all checks passed; `1` scan/budget/entry violation
  (report may still be written with `withinLimit: false`); `2` invalid
  arguments, missing/unsafe root or invalid/unwritable `--json` destination.
- **JSON report:** written atomically (`write(2)` to a temp file in the target
  parent + `rename(2)`) and must be outside the scanned root; an existing
  symlink/directory target is rejected. Schema:
  `schema`, `limitBytes`, `maxFileCount`, `budgetBasis: "uncompressed_file_bytes"`,
  `withinLimit` (true only when every check actually passed and the root
  identity was revalidated at the end), `traversalMode`
  (`"descriptor-relative"` or `"revalidated-path"`),
  `rootIdentityRevalidated`, `fileCount`, `nonUtf8FileNameCount`,
  `totalBytes`, `largestFile`,
  `files: [{relativePath, bytes, sha256}]` sorted by relative name,
  `entryPoints`, `wasmOptVersion` (optional diagnostic string supplied by the
  build; no timestamp, no effect on RNG/simulation), `violations`, `warnings`.
  The report contains only relative paths, byte counts, hashes and fixed
  limit/version constants — no absolute workspace paths, hostname, cwd,
  environment values or private pack provenance strings. Human output prints
  every file's sorted relative name, exact byte count and SHA-256.

## Concurrency and traversal assumptions

- **Descriptor-relative traversal where available:** after opening the root
  descriptor, the checker probes `/proc/self/fd/<fd>` (Linux) and then
  `/dev/fd/<fd>` by comparing the probe path's stat identity with the opened
  fd and listing it with `readdir`. If the probe succeeds, every directory
  listing, child `lstat`, directory open and file open is performed through
  that descriptor path with `O_NOFOLLOW` on the final component, and child
  directories are opened with `O_DIRECTORY|O_NOFOLLOW` relative to the parent
  descriptor and identity-checked with `fstat` before descent.
- **Explicit fallback when unsupported:** on this macOS/Darwin host neither
  `/proc/self/fd/<fd>` nor `/dev/fd/<fd>` supports the required subpath
  directory operations in Node (observed `ENOTDIR`/`ENOENT` in the runtime
  probe), so the probe explicitly rejects descriptor-relative traversal and
  the walker uses `traversalMode: "revalidated-path"`, recorded in the report.
  This is a documented, probe-gated fallback, not a silent assumption. The
  Linux `/proc/self/fd` descriptor branch was implemented and is probe-gated
  but was **not executed on a Linux runner** in this correction; if a host
  cannot satisfy the probe, it falls back rather than bypassing the check.
- **Revalidated-path fallback:** for every directory the path's `lstat`
  identity (dev:ino) is compared before `readdir`, after `readdir` before any
  entry is processed, when the directory is popped from the walk stack, and
  for the root again after the whole scan. Symlinks at any visited component
  fail closed. In descriptor-relative mode the descriptor anchors directory
  operations; the original root pathname is still revalidated at the end.
- **Residual stable-tree / concurrency limits (not claimed race-proof):**
  neither Node on macOS nor this tool provides a filesystem snapshot or
  file-tree lock. With the macOS path-revalidated fallback, a hostile
  concurrent actor that swaps a directory away and back between the identity
  check and the immediately following `readdir`/open inside one filesystem
  operation could theoretically evade that checkpoint; persistent swaps,
  swaps at any checkpoint, root swaps before/after `readdir`, and directory
  swaps before entry processing are detected by the regression tests. Files
  are hashed from an already-open descriptor and fstat-verified before and
  after reading; a same-size in-place write that changes descriptor
  size/mtimeNs/ctimeNs between those checkpoints is rejected, but a writer
  able to restore all descriptor metadata between the two fstat calls (or
  write through an already-open descriptor without observable metadata change)
  is not detectable by portable Node APIs. Concurrent writers that mutate
  unrelated files of the tree while a scan runs are assumed absent (stable
  tree during a scan); observed mutations fail the scan, but a scan is not an
  atomic snapshot of a concurrently edited tree. Publication assumes a single
  writer of `artifacts/` and no concurrent process inserting entries into
  `artifacts/pages/`, stage/backup paths or the report path between its
  checks and renames; report rename never follows a final symlink, so an
  outside symlink target is never written even in that race.

## Platform limits and deployment caveats

Cloudflare Pages documents a 25 MiB maximum per static file and a 20,000-file
maximum per deployment. This tool enforces 25 MiB = 26,214,400 bytes
uncompressed per file and 20,000 regular files locally; it does not call
Cloudflare and cannot prove the limits still match the service or that a real
deployment would succeed. Re-check current Cloudflare documentation before
any future deployment. This repository contains no deployment tooling.

## Optimization semantics, determinism and future split modules

- **`wasm-opt -Oz` is a byte-size optimization, not a behavior proof.** The
  root release profile is unchanged and no fast-math/unsafe optimization
  flags are enabled. Optimization does not establish simulation or replay
  parity; any engine-outcome claim still requires the independent
  deterministic tests/fixtures and replay validation owned by the parent.
  Browser smoke evidence (below) covers the bounded Classic presentation
  path only.
- **Provenance is relative and reproducible:** the command, pinned tool
  versions, byte sizes and SHA-256 values are recorded; local ignored build
  logs/reports are not committed. No binaries, caches, screenshots or copied
  media are committed.
- **Bitwise determinism is only claimed as far as measured:** see the observed
  evidence section for the repeated local build comparison. Different Rust or
  binaryen toolchains are not claimed to produce identical bytes.
- **No wasm split is implemented.** The size checker deliberately counts
  every file (and validates every `.wasm` header), so a future static split
  module proposal would be budgeted as extra static files and would need
  actual replay/parity evidence before it could be claimed. No WASI or
  alternate Node-runtime game build is proposed as a size workaround.

## Tests

```sh
node --test tools/cloudflare-pages/check-size.test.mjs \
            tools/cloudflare-pages/build.test.mjs
```

The `node:test` suites cover the original 23 tests (17 checker, 6 build
script) plus correction regressions:

- Checker original controls: valid report exactness and sha256; exact-cap
  acceptance (headroom 0); cap+1 rejection with typed error/relative name/exact
  bytes; sparse huge file rejection without reading; symlinked file and
  directory escapes; symlinked root; missing root/file-as-root/filesystem root;
  literal `/blockedprivate/` non-creation; missing/empty/malformed required
  entries; text-renamed `.wasm`; missing JS wasm reference; FIFO non-regular
  entry; unreadable file; >20,000-file count gate; control-character and
  non-UTF8 filename records; invalid arguments including `--json` inside the
  root, missing parent, symlink target and `/blockedprivate/`; lower-only
  warning threshold; invocation from inside and outside the repository without
  unintended writes.
- Checker correction regressions: root replaced by a symlink after
  `validateRoot` (outside files never reported as within limit); root replaced
  by a different real directory after `validateRoot`; root swapped to a
  symlink or a real directory before/after root `readdir` during scanning;
  subdirectory symlink replacement during scanning; same-size in-place mutation
  during hashing detected via post-read fstat; HTML comment-only/string-only
  decoys vs actual executable import; pinned tracked `index.html` positive
  control; JS wasm subdirectory, decoy-only, required-plus-decoy, query-string,
  parent traversal, wrong base, unrelated-string and comment-decoy cases;
  real generated `d2s_web.js` positive control when ignored build output is
  present.
- Build/publisher original controls: build-script rejection of arguments and
  symlinked `artifacts`/`artifacts/pages`; missing/empty/mismatched pinned
  tools failing before compilation; workspace-local precedence with no PATH
  fallback; fake successful build publishing an allowlisted bundle and
  deterministic report; leftover unexpected/non-regular/symlink entries not
  purged; compiler, optimizer, missing-bindgen-output, unexpected-file and
  over-cap failures leaving prior published output untouched;
  shell-metacharacter optimizer paths passed as argument arrays.
- Publisher correction regressions: whole-directory swap replacing stale
  optional files and cleaning owned backups; report symlink with a changed new
  bundle preserving old pages and outside target; report path as directory;
  missing prior bundle with report symlink; rollback on every injected late
  failure (before new pages rename, after pages swap, before report rename,
  report rename failure, after report rename) preserving old pages/report
  byte-for-byte and cleaning owned backups; late report-target symlink hook;
  final-gate failure on a mutated published bundle rolling back to old
  pages/report; missing prior bundle rolling back to absence; pages-only prior
  state rolling back with report absent; symlinked stage path refusal.

## Observed evidence (this worktree, local only)

Measured on macOS 26.6.2 arm64 (Darwin), using this worktree at base commit
`f39afd1` with no Rust source, Cargo manifest, profile or lockfile changes:

- **Tools:** cargo 1.99.1 (`5f94df478 2026-08-27`), Node v26.15.1,
  wasm-bindgen `wasm-bindgen 0.2.130`, wasm-opt
  `wasm-opt version 133 (version_133)` (binaryen version 133, cargo crate
  `wasm-opt` 0.133.0; the parent-provisioned
  `/Users/smurf/games/D2Rust/target/tooling/wasm-opt/bin/wasm-opt` was
  executed read-only via `D2S_WASM_OPT`; nothing was installed globally).
- **Command:**
  `D2S_WASM_OPT=/Users/smurf/games/D2Rust/target/tooling/wasm-opt/bin/wasm-opt tools/cloudflare-pages/build.sh`
  (first run: 4m 14s compiling the full dependency graph into this fresh
  worktree's `target/`; second run: 0.85s incremental compile plus wasm-opt).
- **Optimizer result (corrected labels):** Cargo raw
  `target/wasm32-unknown-unknown/release/d2s_web.wasm` = **52,202,885 bytes**;
  post-wasm-bindgen `d2s_web_bg.wasm` before optimization = **53,477,650
  bytes**; `wasm-opt -Oz` output `artifacts/pages/d2s_web_bg.wasm` =
  **23,610,806 bytes** (post-bindgen-to-optimized delta **29,866,844 bytes**,
  55.85% reduction; cargo-raw-to-optimized delta 28,592,079 bytes, 54.77%).
  Headroom under the 26,214,400-byte cap = **2,603,594 bytes**. The earlier
  review record mislabeled 53,477,650 as Cargo raw; the build now prints
  cargo raw, post-bindgen and post-optimizer sizes on separate lines.
- **Published static inventory (5 files, 23,758,024 bytes total, all within
  the cap, `withinLimit: true`):**

  | relative file | bytes | sha256 |
  | --- | ---: | --- |
  | `d2s_web.d.ts` | 5,958 | `1da33facb1094c1a24acca7db9e357e6bc4b7f7e2b3573ac0a219eace3664877` |
  | `d2s_web.js` | 114,548 | `feb88fe2b2e91bd4476a216232c8421646d61dcbd96ebdea08076c1c0a321efd` |
  | `d2s_web_bg.wasm` | 23,610,806 | `17150d3945a9e1c8df47b6ece7716c20bb806ec6ab5d48b3b3b273d3c045e92b` |
  | `d2s_web_bg.wasm.d.ts` | 3,352 | `c17b485f92660a0aa1d809d6afd6c6616dbc005206493898503bdeea44777739` |
  | `index.html` | 23,360 | `cc92ea449bbd4e9dbde46abaa19dd981bbd3d62fe9f43c053bf6740e2bdbf596` |

  The emitted diagnostic report (`artifacts/cloudflare-pages-size-report.json`,
  ignored) was checked to contain no absolute workspace paths, hostname,
  environment values or pack provenance strings; it holds relative names,
  bytes, SHA-256, fixed limit/version constants, `traversalMode` and
  `rootIdentityRevalidated` only (in this run:
  `traversalMode: "revalidated-path"`, `rootIdentityRevalidated: true`). `__blocked.html`,
  `.local/imports` media, packs, server files and archives are not present in
  `artifacts/pages/`.
- **Repeat build (measured, same host and pinned toolchain):** a second
  `build.sh` invocation produced identical byte counts and identical SHA-256
  for all five published files (including the 23,610,806-byte wasm,
  `17150d3945a9e1c8df47b6ece7716c20bb806ec6ab5d48b3b3b273d3c045e92b`).
  This is an observation for two separate invocations here, not a claim of
  cross-toolchain or cross-platform bitwise determinism.
- **Actual browser smoke on this optimized bundle** (`target/cloudflare-pages-browser/`,
  ignored; local `node web-host/serve.mjs` on `127.0.0.1` only, isolated
  `agent-browser` session, default headless mode; no public deployment):
  - Positive (`?mode=classic`, `--root artifacts/pages`, read-only local
    `--pack-root`/`--pack-provenance` mount): real `CANVAS` element 1280×577,
    `data-classic-prepared=true`, `data-classic-renderer-ready=true`,
    `data-classic-sprites=291`, `data-classic-floor-cells=289`,
    `data-classic-pack-files=16`, `data-classic-pack-bytes=1332746`,
    `data-classic-provenance-bytes=36703`, shell status hidden, zero
    error-level console messages; network requests recorded HTTP 200 for
    `/?mode=classic`, `./d2s_web.js`, `./d2s_web_bg.wasm`,
    `/pack-provenance.json` and the 16 raw `/pack/...` assets. Screenshot
    shows the rendered Classic Sorceress/Fallen blood-moor scene.
    Evidence: `positive-state.json`, `positive-console.json`,
    `classic-ready.png`, `positive-server.log`, and `missing-network.json`
    (the browser network buffer spans both local ports and includes the
    positive run's requests).
  - Negative (`?mode=classic`, `--root artifacts/pages`, no pack mount): the
    page surfaces the visible typed failure
    `Classic presentation probe (not gameplay) failed: GET pack-provenance.json
    returned HTTP 404, expected HTTP 200`, with no prepared/renderer-ready
    attributes, and the network capture shows HTTP 404 for
    `/pack-provenance.json` (index, JS and wasm 200). Evidence:
    `missing-state.json`, `classic-missing-pack.png`, `missing-console.json`,
    `missing-network.json`. No fake fallback is served.
  - Browser session and both localhost servers were closed/stopped after the
    run; no leftover processes remained.
- **Post-correction real build/publication run** (`build-4.log`, ignored):
  cargo raw 52,202,885 / post-bindgen 53,477,650 / optimized 23,610,806;
  publisher printed `final gate passed` with the same 5 files and hashes,
  `traversalMode: "revalidated-path"`, `rootIdentityRevalidated: true`,
  `withinLimit: true`; `artifacts/pages` mode 0755; artifacts contained only
  `pages/` and the report file (no `.pages-prev.*`, `.pages-stage.*` or
  `.pages-report.*` leftovers). Browser smoke was re-run against this final
  published directory with the same positive/negative results above.
- **Tests/checks run:** `node --test tools/cloudflare-pages/check-size.test.mjs
  tools/cloudflare-pages/build.test.mjs` — **42/42 pass** in this worktree
  (26 checker, 16 build; the optional generated-glue checker test runs here
  because ignored `artifacts/pages/d2s_web.js` exists, and skips in a clean
  checkout without generated output); all original 23 tests remain and pass.
  `node tools/asset-check/check-assets.mjs` — `asset-policy OK (196 tracked
  files inspected)` (195 before intent-to-add of the new `publish.mjs`).
  `cargo fmt --all -- --check` pass; `git diff --check` pass;
  `cargo test -p d2s-web --locked --offline` — 9 tests passed, 0 failed
  (doc-tests: 0); `Cargo.lock` unchanged. Real-repo negative controls:
  `D2S_WASM_OPT=/definitely/not/a/wasm-opt` exits 1 before compile and leaves
  `artifacts/pages` unchanged; passing any argument exits 2. Report-symlink and
  late-failure rollback regressions are exercised against isolated temporary
  fake repositories so the real published artifacts are not mutated.

This evidence covers the bounded Gate 1 Classic presentation smoke on a local
localhost host only. It is **not** a Cloudflare deployment, account test, full
game acceptance, simulation/replay parity proof, or a claim that wasm-opt
preserves every future engine outcome.
