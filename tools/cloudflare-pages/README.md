# Cloudflare Pages static-asset build and 25 MiB per-file gate

This directory contains the reproducible static-asset packaging and budget
gate for the D2Rust Classic WASM shell:

- `build.sh` — builds `d2s-web` for `wasm32-unknown-unknown`, runs pinned
  `wasm-bindgen`, runs pinned `wasm-opt -Oz` **after** bindgen, and publishes a
  separate, fixed static directory at `artifacts/pages/` (ignored by git).
- `fsbroker.py` / `fsdirfd.mjs` — dependency-free Python 3 stdlib `dir_fd=`
  broker (preflighted; no path-based fallback) and its synchronous Node
  client. All traversal, reads, hashes and publication mutations are relative
  to already-open directory file descriptors with `O_NOFOLLOW` on children.
- `publish.mjs` — bundle-atomic publication with rollback: validates the
  complete staged bundle through a pinned fold handle, swaps the complete
  directory into `artifacts/pages` relative to the pinned artifacts
  descriptor, re-runs the full gate on the published directory handle,
  installs the size report atomically after strict report identity/content
  checks, and restores the previous pages and report on any failure before
  commit.
- `check-size.mjs` — fail-closed static-file budget and entry-point checker
  for that directory (Node built-ins plus the Python stdlib dir_fd broker), with
  bounded executable HTML/JS tokenizers and real wasm header checks.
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
  repository. The synchronous pipe client uses Node's child pipe descriptors
  (validated on Node v26.15.1) and fails typed if unavailable.
- **Python 3 (required):** tools/cloudflare-pages/fsbroker.py uses only the
  Python 3 standard library and requires POSIX `dir_fd=` primitives:
  `os.open(..., dir_fd=, O_DIRECTORY|O_NOFOLLOW)` / `os.rename(src_dir_fd=,
  dst_dir_fd=)`, `os.stat(..., dir_fd=, follow_symlinks=False)`,
  `os.listdir(fd)`, `os.unlink(..., dir_fd=)`, `os.link(..., src_dir_fd=,
  dst_dir_fd=, follow_symlinks=False)`, `os.rmdir(..., dir_fd=)` and
  directory `os.fsync(fd)`. An explicit preflight
  (`python3 tools/cloudflare-pages/fsbroker.py --preflight`, also run by
  `build.sh` before compiling and by the Node client) verifies these
  primitives in an owned temp directory and reports Python/platform/version.
  Missing Python or unsupported platforms (for example Windows) fail with a
  typed `ERR_PLATFORM` error; **there is no fallback to path-based traversal**.
  Set `D2S_PYTHON` to choose an explicit interpreter (default `python3`).
  Validated here on macOS 26.6.2 arm64 with Python 3.15.3; the Linux `/proc`
  vs `/dev` descriptor question does not arise because Python's kernel
  `dir_fd=` syscalls are used directly, but Linux execution is **not yet
  claimed** (probe/preflight is intended to run there; Linux should be
  exercised in CI before claiming platform acceptance).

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
   anything is published; `publish.mjs` opens the staged directory relative to
   the pinned artifacts descriptor and validates the complete staged bundle
   again before publication.
8. **dir_fd-pinned bundle-atomic publish (`publish.mjs`):** the repository
   `artifacts` directory is opened once with `O_DIRECTORY|O_NOFOLLOW` through
   the Python broker; its initial lstat, realpath and opened-fd identities must
   match. All later operations are relative to that pinned descriptor (no
   path-based renames or writes): the previous `artifacts/pages` directory (if
   any) is renamed to an owned `.pages-prev.*` backup relative to the pinned
   parent, the complete staged directory is renamed into `artifacts/pages`,
   and the original `<repo>/artifacts` pathname identity is revalidated after
   hooks and before/after critical mutations. No per-file publication into
   `artifacts/pages` occurs and no `rm -rf` of `artifacts/`, `artifacts/pages/`
   or any arbitrary directory is performed. Unexpected leftovers in
   `artifacts/pages/` (stale file, symlink, non-regular entry) fail the build
   before publication and are not purged.
9. **Final gate and diagnostic report:** the full checker re-runs on the
   pinned published directory handle (the same directory inode installed by
   the rename) while parent and `artifacts/pages` pathname identities are
   checked at every checkpoint, binding the final report hashes to the actual
   installed directory. Only after that gate passes is the report JSON written
   to an owned temp file via `O_EXCL|O_NOFOLLOW` relative to the pinned
   descriptor, fsynced, and atomically renamed to
   `artifacts/cloudflare-pages-size-report.json`. The previous report inode,
   content hash and mode are captured and guarded by an owned hard link before
   hooks; strict expected-identity/content checks reject a replaced report
   (symlink, directory, different regular file or missing file). Any error
   before commit rolls back both `artifacts/pages` and the report to the
   previous complete state (or previous absence on a first build). After
   commit, owned old-page/report backups/guards are removed with guarded
   allowlist-only deletion relative to pinned descriptors.

### Publication and rollback semantics

- **Pinned parent descriptor (no path-based mutations):** the artifacts
  directory is opened once with `O_DIRECTORY|O_NOFOLLOW`; every mutation
  (`rename`, `unlink`, `link`, `rmdir`, temp write, report install) is a
  `dir_fd=` operation relative to that open descriptor or a pinned child
  directory handle (`publish.mjs` never calls Node path-based write/rename/
  unlink APIs). `os.rename`/`os.unlink`/`os.link`/`os.stat` with `dir_fd=`
  never follow a symlink at the final component; symlinks are unlinked/removed
  as links, never followed to their targets.
- **Parent redirect detection:** the original `<repo>/artifacts` pathname
  identity is revalidated after every hook and before/after critical mutations.
  A hook/writer that renames `artifacts` aside and plants an outside symlink
  (or different real directory) fails `ERR_PUBLISH_PATH`; because all
  mutations use the pinned fd, **no outside write/temp/backup/report occurs**,
  and rollback operates under the pinned original directory. In the
  deterministic tests the original artifacts directory (now at the hook's
  moved path) retains its prior pages/report/stage state.
- **Stage validation before any publication change:** the staged directory is
  opened relative to the pinned parent with expected identity, validated to
  contain only allowlisted regular files (three required entries present),
  and scanned through its pinned handle before existing pages/report are
  touched.
- **Previous pages/report capture and guard:** existing pages must be a real
  directory with allowlisted regular files; existing report must be a regular
  file (not symlink/directory) whose identity, SHA-256 and mode are read
  through an `O_NOFOLLOW` fd open. An owned hard-link guard
  (`.pages-report-guard.*`) is created inside the pinned artifacts directory
  before hooks, preserving the original report inode/content even if a hook
  unlinks/replaces the report pathname. Failure to create/verify the guard
  fails publication before mutation.
- **Leaf replacement at artifacts/pages:** if a hook plants anything at
  `artifacts/pages` after the previous pages directory is moved aside and
  before the new bundle rename, the occupied check fails
  `ERR_PUBLISH_TARGET`. Rollback clears the leaf safely relative to the pinned
  parent: a symlink leaf is unlinked (only the link; outside target untouched);
  other unexpected files/directories are renamed to an owned
  `.pages-quarantine.*` entry for inspection rather than deleted; the verified
  previous pages backup is then renamed back to `artifacts/pages` (never left
  stranded). On a first build the failed publication returns to prior absence.
- **Report identity/hijack and late verification:** before backing up/installing
  the report, and again before accepting the result, the report pathname is
  checked strictly against the recorded previous dev:ino and SHA-256 (or
  absence when there was no previous report). A hook replacement with a
  symlink, directory, different regular file, or removed file fails
  `ERR_JSON_PATH`/`ERR_PUBLISH_REPORT` without following the symlink or reading
  a replacement's content; rollback restores the guarded original report
  inode/content/mode at the report pathname (quarantining an unrelated
  hijack leaf safely). After installation, the new report is verified by
  opening it with `O_NOFOLLOW` relative to the pinned parent, checking its
  exact identity, SHA-256 and expected mode 0644; a late symlink swap after
  installation is rejected without reading the outside target and the guarded
  previous report is restored. `write`, `fsync`, and `close` failures on the
  success path propagate (a failure becomes a rollback); directory `fsync` is
  called after pages swap and report install and its failure propagates.
- **Final gate binding:** the final checker scans the pinned installed pages
  directory handle; the report hash list therefore matches the actual
  installed directory inode. Before report installation and after the final
  hook, the `artifacts/pages` pathname identity is verified against that
  installed inode. If a hook moves pages aside and replaces it with an outside
  symlink or different valid bundle, publication fails `ERR_PUBLISH_TARGET`
  before report installation and rolls back to the previous pages/report; it
  never returns success with mismatched report hashes.
- **Rollback boundary/crash window:** rollback restores the previous complete
  pages directory and previous report inode/content/mode (or prior absence).
  There is a short crash window between the old-pages rename and the new-pages
  rename where `artifacts/pages` does not exist; a hard kill/power loss can
  leave owned `.pages-stage.*`/`.pages-prev.*`/`.pages-report*` entries (never
  mixed file contents) for manual recovery/rerun; this is not a sync-free
  journaled transaction across process crashes. If a hook moves the installed
  new pages directory entirely aside to an unknown pathname before failing,
  rollback restores the previous publication and clears the leaf at
  `artifacts/pages`; the hook-moved new directory itself is not tracked by
  name and is left where the hook placed it (deterministic tests assert this).
  A real-directory hijack leaf is quarantined under `.pages-quarantine.*`
  rather than deleted.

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
- **Fail-closed filesystem handling (dir_fd pinned):** `--root` must exist,
  be a real directory (not a symlink) and not be a filesystem root. Root
  validation compares the identity of the initial `lstat`, the `realpath`
  `lstat` and the `O_DIRECTORY|O_NOFOLLOW`-opened descriptor; any difference
  throws `ERR_ROOT_CHANGED` (a pathname swap between initial lstat and
  realpath is rejected rather than trusting the resolved pathname). The
  Python broker then opens the root again with `O_DIRECTORY|O_NOFOLLOW`,
  compares its dev:ino with the validated identity, and performs all
  traversal relative to that pinned descriptor. The original root pathname
  identity is revalidated at checkpoints and after scanning; a persistent root
  replacement fails `ERR_ROOT_CHANGED` and outside content is never read.
  Entries are read with `os.listdir(fd)` and `lstat` relative to the directory
  fd. Symbolic links (file or directory, including escapes outside the root)
  are rejected, never followed. Non-regular entries (FIFO, socket, device),
  unreadable directories/files, entries whose name contains a path separator
  or NUL, directory cycles and nesting deeper than 64 levels are rejected.
  Files are opened `O_RDONLY|O_NOFOLLOW` relative to the pinned directory fd,
  compared against the early snapshot identity/metadata before reading,
  re-fstat'ed after hashing, and re-`stat`ed relative to the parent fd after
  reading; an observed change fails `ERR_FILE_CHANGED`/`ERR_ENTRY_CHANGED` and
  discards the hash. Oversized files are rejected from the stat metadata
  before opening/reading. Any failure exits non-zero with a typed error code,
  the relative filename (JSON-quoted/escaped for human output; raw-byte
  non-UTF8 names are rendered with `\xNN` escapes and counted in
  `nonUtf8FileNameCount`) and exact bytes where one exists. Filesystem error
  messages are reduced to error codes so absolute host paths are not echoed.
- **Entry-point content checks (exact executable references, bounded
  tokenizers):**
  - `index.html` is validated by a bounded HTML tokenizer, not substring
    matching: HTML comments (including unclosed comments to EOF), doctypes,
    quoted/unquoted attributes with `/` as an attribute separator, rawtext/
    RCDATA elements (`script`, `style`, `textarea`, `title`, `xmp`, `iframe`,
    `noembed`, `noframes`, `noscript`, `plaintext`) and inert `<template>`
    content are handled. `<script>` substrings inside style/textarea raw
    text, attribute values, comments, templates, iframes or unclosed comments
    are not executable and do not count. Foreign content (`svg`/`math`) is
    rejected unsupported. Every executable script element must have `src`
    exactly `./d2s_web.js` or no `src` with an allowed JavaScript/module type
    whose tokenized inline module specifiers (static/side-effect/export-from/
    literal dynamic import) are all exactly `./d2s_web.js`; duplicate script
    attributes, unsupported types, non-literal dynamic imports and unclosed
    script elements are rejected; at least one executable entry reference is
    required. A script with `/src` syntax is recognized as `src` and rejected
    if not the exact glue path.
  - `d2s_web.js` is validated by the bounded JS tokenizer: comments, strings,
    static/dynamic template literals, regex literals and punctuation are
    distinguished (no interpreter/eval). Every executable string or
    static-template literal containing `.wasm` must be a plain relative/root
    specifier resolving to exactly root `d2s_web_bg.wasm`; dynamic templates
    containing `.wasm` and dynamic/static concatenation chains that yield or
    could yield `.wasm` are rejected or resolved exactly (subdir/decoy/query/
    parent-traversal/foreign references fail). Every `new URL(...)` call must
    be exactly `new URL("d2s_web_bg.wasm", import.meta.url)` (or `./`/root
    equivalent resolving to the same root module); non-literal/identifier
    arguments, string concatenations, dynamic templates, wrong bases, extra
    arguments, wrong modules and additional/conflicting calls are rejected
    even when a good static call also exists. At least one exact executable
    `new URL(...)` reference is required; URL identifier use outside the exact
    call, `typeof`/`instanceof` checks and allowed blob URL APIs is rejected.
  - `d2s_web_bg.wasm` must be a non-empty regular file whose first 8 bytes are
    the WebAssembly magic and version `00 61 73 6d 01 00 00 00`. Every
    `.wasm` file in the output (including any additional static wasm module)
    is checked for the same real header, so a text file renamed to `.wasm`
    fails.
  - A directory with a required entry's name is rejected as missing.
  - This is a bounded static structure audit for the pinned static entry
    shape, not a general HTML5/JavaScript parser or interpreter.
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
  identity was revalidated at the end), `traversalMode` (`"dirfd"`),
  `rootIdentityRevalidated`, `fileCount`, `nonUtf8FileNameCount`,
  `totalBytes`, `largestFile`,
  `files: [{relativePath, bytes, sha256}]` sorted by relative name,
  `entryPoints`, `wasmOptVersion` (optional diagnostic string supplied by the
  build; no timestamp, no effect on RNG/simulation), `violations`, `warnings`.
  The report contains only relative paths, byte counts, hashes and fixed
  limit/version constants — no absolute workspace paths, hostname, cwd,
  environment values or private pack provenance strings. Human output prints
  every file's sorted relative name, exact byte count and SHA-256.

## Concurrency, traversal and operator-supported contract

**Operator-supported contract:** a single build/publisher writer for
`<repo>/artifacts` at a time, with no concurrent external mutation of the
validated write tree during a scan/publication. The deterministic hook
regressions simulate persistent pathname replacements at named checkpoints
(root, nested real directory, file read hooks, leaf symlink/directory, parent
path redirect, report hijack at before/after report rename) and require
rejection or guarded rollback. Pathname mutations performed by this tool go
through pinned `dir_fd=` handles, so a swapped pathname (even a transient
one inserted between two syscalls) cannot redirect **our** reads, hashes,
writes, renames, links or unlinks to an outside tree.

- **Descriptor-pinned traversal:** `check-size.mjs`/`publish.mjs` use
  `fsbroker.py` (Python 3 stdlib) over `dir_fd=` syscalls. The root is opened
  with `O_RDONLY|O_DIRECTORY|O_NOFOLLOW`; the identity of the initial lstat,
  resolved realpath lstat and opened fd fstat are all compared. Every directory
  entry is `lstat`ed relative to its parent fd (`os.stat(..., dir_fd=,
  follow_symlinks=False)`); child directories are opened with
  `O_DIRECTORY|O_NOFOLLOW` relative to the parent fd and checked against the
  early snapshot identity. Every file is opened with `O_RDONLY|O_NOFOLLOW`
  relative to its directory fd and checked against the early snapshot
  dev:ino/size/mtimeNs/ctimeNs before reading, re-fstat'ed after hashing, and
  re-`stat`ed relative to the parent fd after reading (a pathname swap after
  open discards the hash with `ERR_ENTRY_CHANGED` rather than returning a
  hash for a replaced entry).
- **Early child snapshots before hooks:** after each `readdir(fd)` and before
  the `onAfterReadDirectory` hook, every child's identity/type/metadata is
  recorded relative to the pinned directory fd. That snapshot is the only
  expected identity for live checks, child opens and file reads; a hook that
  swaps a root or nested directory with an outside real directory is rejected
  (`ERR_ROOT_CHANGED`/`ERR_DIR_CHANGED`) without reading outside content. A
  file hook that swaps a file/symlink/root/nested directory before/after read
  is caught before reading or discards the hash and aborts scanning, so no
  outside secret SHA is read or reported.
- **No outside reads on root-file replacement:** because file opens are
  relative to the pinned parent fd with snapshot identity comparison, a
  replaced root or nested path cannot make the checker open or hash an outside
  file. Violating/aborted scans never include an outside file hash; detected
  file-path replacement discards the hash.
- **Remaining residual limits (not claimed race-proof):** the tool does not
  take a filesystem snapshot or lock. A hostile concurrent same-user writer
  that modifies the *content* of an already-opened original file in place can
  race the read; the broker compares pre-open, post-read fstat identity/size/
  mtime/ctime and read byte count and rejects observed changes, but a writer
  able to restore all observable metadata between those checkpoints (or write
  through an already-open descriptor with unobservable metadata on some
  filesystems) is not detectable by portable stdlib APIs. Similarly, a
  concurrent writer that mutates original directory entries while a readdir/
  hash pass is in progress is outside the single-writer contract; all opens are
  pinned and pathname swaps fail closed at checkpoints, but a scan is not an
  atomic snapshot of concurrently edited content. Directory/file rename
  semantics across process crash are not journaled (owned backup/stage
  entries may remain for manual recovery, never mixed contents). Linux
  execution of the Python `dir_fd=` path is not yet tested on a Linux runner;
  macOS with Python 3.15.3 is the validated host. Unsupported platforms fail
  the preflight with `ERR_PLATFORM` and never fall back to path traversal.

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
script) plus all correction/re-review regressions (34 checker, 28 build = 62
tests in this worktree; optional generated-glue test runs when ignored
generated output is present).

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
- Checker root/directory/file/traversal regressions (dir_fd pinned): root
  replaced by symlink or different real directory after `validateRoot`; root
  swapped before/after root readdir; nested real-directory replacement during
  root `onAfterReadDirectory` rejected with no outside file scanned; nested
  directory swap before its own readdir hook; subdirectory replacement;
  same-size in-place mutation during hashing; **`onAfterFileRead` root symlink
  and nested-directory replacement (DeepSeek repro) never read or report the
  outside secret SHA** (detected change discards hash and aborts); **validateRoot
  detects pathname swap between initial lstat and realpath resolution, and
  real-directory replacement after realpath (DeepSeek repro)**.
- Entry-reference regressions: HTML comment/string decoys, **rawtext style and
  textarea decoys, quoted-attribute decoy, unclosed-comment decoy,
  `<script/src=...>` slash attribute separator, template-rawtext decoy,
  iframe decoy (DeepSeek repro) all rejected; rawtext decoys ignored when a
  real executable import exists; pinned tracked `index.html` positive control**;
  JS wasm subdirectory, decoy-only, required-plus-decoy, query-string, parent
  traversal, wrong base, unrelated-string, comment-decoy, **dynamic template
  alone/with good call, static template substitution, dynamic identifier
  `new URL(wasmSpecifier, import.meta.url)`, string-concatenation
  `new URL("sub/decoy." + "wasm", ...)` / suffix / static concat with good
  call, extra argument, wrong base, concat wasm expression outside URL
  (DeepSeek/Kimi repros) all rejected**; real generated `d2s_web.js` positive
  control.
- Build/publisher original controls: build-script rejection of arguments and
  symlinked `artifacts`/`artifacts/pages`; missing/empty/mismatched pinned
  tools failing before compilation; workspace-local precedence with no PATH
  fallback; fake successful build publishing an allowlisted bundle and
  deterministic report; leftover unexpected/non-regular/symlink entries not
  purged; compiler, optimizer, missing-bindgen-output, unexpected-file and
  over-cap failures leaving prior published output untouched;
  shell-metacharacter optimizer paths passed as argument arrays; Python
  dir_fd preflight.
- Publisher dir_fd/rollback regressions: whole-directory swap replacing stale
  optional files and cleaning owned backups; report symlink/directory with
  changed bundle preserving old pages and outside target; missing prior bundle
  with report symlink; rollback on every injected late failure; late
  report-target symlink restoring guarded original report; final-gate failure
  on mutated published bundle rolling back; missing prior bundle to absence;
  pages-only prior state; symlinked stage refusal; symlink planted at
  `artifacts/pages` after old pages moved aside unlinked safely and old pages
  restored with no stranded backup; real directory planted there quarantined
  and old pages restored; artifacts parent path redirected to an outside
  symlink before pages swap and before report rename (DeepSeek/Kimi repros)
  fails with zero writes in the outside tree and rollback under the pinned
  dir; previous report replaced by a different regular file before report
  rename rejected and guarded original inode/content restored; **pages moved
  aside and symlinked to an outside valid different bundle before report
  rename and real outside bundle replacement both fail/rollback with old
  publication restored and no success/mismatched report hash (DeepSeek repro)**;
  **late report symlink after report rename rejected with O_NOFOLLOW fd read
  (no outside content/hash read) and old report restored**; **old report mode
  0600 preserved on rollback while new report is mode 0644**.

## Observed evidence (this worktree, local only)

Measured on macOS 26.6.2 arm64 (Darwin), using this worktree at base commit
`f39afd1` with no Rust source, Cargo manifest, profile or lockfile changes:

- **Tools:** cargo 1.99.1 (`5f94df478 2026-08-27`), Node v26.15.1,
  Python 3.15.3 (stdlib dir_fd preflight OK on darwin: `os.open`/`os.stat`/
  `os.listdir(fd)`/`os.rename(src_dir_fd, dst_dir_fd)`/`os.unlink`/`os.link`/
  `os.rmdir`/directory `os.fsync`),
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
  `rootIdentityRevalidated` only (in this run: `traversalMode: "dirfd"`,
  `rootIdentityRevalidated: true`). `__blocked.html`,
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
- **Post-DeepSeek-correction real build/publication run** (`build-9.log`,
  ignored): Python dir_fd preflight `{"ok": true, "python": "3.15.3",
  "platform": "darwin", "dir_fd": true}` printed before compile; cargo raw
  52,202,885 / post-bindgen 53,477,650 / optimized 23,610,806; publisher
  printed `final gate passed` with the same 5 files and hashes,
  `traversalMode: "dirfd"`, `rootIdentityRevalidated: true`,
  `withinLimit: true`; `artifacts/pages` mode 0755; artifacts contained only
  `pages/` and the report file (no `.pages-prev.*`, `.pages-stage.*`,
  `.pages-report*`, `.pages-quarantine.*` or guard leftovers). Browser smoke
  was re-run against this final published directory with the same
  positive/negative results above (CANVAS 1280x577, sprites 291, floor cells
  289, typed 404 without pack mount; session/servers closed).
- **Tests/checks run:** `node --test tools/cloudflare-pages/check-size.test.mjs
  tools/cloudflare-pages/build.test.mjs` — **62/62 pass** in this worktree
  (34 checker incl. real generated glue and platform-preflight failure, 28
  build/publisher incl. platform-preflight failure); all original 23 tests
  remain and pass. `node tools/asset-check/check-assets.mjs` — `asset-policy
  OK (196 tracked files inspected)` (expected updated count after new
  fsbroker.py/fsdirfd.mjs are tracked in the commit). `cargo fmt --all --
  --check` pass; `git diff --check` pass; `cargo test -p d2s-web --locked
  --offline` — 9 tests passed, 0 failed (doc-tests: 0); `Cargo.lock`
  unchanged. Real-repo negative controls: `D2S_WASM_OPT=/definitely/not/a/wasm-opt`
  exits 1 before compile and leaves `artifacts/pages` unchanged; passing any
  argument exits 2. Re-review hostile swap/hijack regressions are exercised
  against isolated temporary fake repositories so the real published artifacts
  are not mutated.

This evidence covers the bounded Gate 1 Classic presentation smoke on a local
localhost host only. It is **not** a Cloudflare deployment, account test, full
game acceptance, simulation/replay parity proof, or a claim that wasm-opt
preserves every future engine outcome.
