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
- `package.json`, `package-lock.json`, `parsers.mjs`,
  `parser-preflight.mjs` — pinned maintained parser dependencies: parse5
  8.1.1 (HTML5 tokenizer/tree construction), acorn 8.19.2 (ECMAScript parser)
  and entities 9.0.0 (parse5 dependency), exact versions and integrity hashes
  in the lockfile. `node_modules/` is ignored by git; provision with
  `npm --prefix tools/cloudflare-pages ci --ignore-scripts` (no install
  scripts run, no runtime download by this tooling).
- `publish.mjs` — bundle-atomic publication with rollback: validates the
  complete staged bundle through a pinned fold handle, swaps the complete
  directory into `artifacts/pages` relative to the pinned artifacts
  descriptor, re-runs the full gate on the published directory handle,
  installs the size report atomically after strict report identity/content
  checks, and restores the previous pages and report on any failure before
  commit.
- `check-size.mjs` — fail-closed static-file budget and entry-point checker
  for that directory (Node built-ins plus the Python stdlib dir_fd broker and
  pinned parse5/acorn parsers), with a bounded AST static-entry policy and real
  wasm header checks.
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
- **Node:** Node is already required by the repository. Built-in modules are
  used except for the two pinned parser packages below. The synchronous pipe
  client uses Node's child pipe descriptors (validated on Node v26.15.1) and
  fails typed if unavailable.
- **Pinned maintained parsers (required):** HTML is parsed by
  `parse5@8.1.1` (with `entities@9.0.0`, lockfile integrity hashes) and
  ECMAScript is parsed by `acorn@8.19.2` (lockfile integrity hashes). The
  packages are installed under ignored `tools/cloudflare-pages/node_modules`
  with `npm --prefix tools/cloudflare-pages ci --ignore-scripts` (no package
  install hooks run). `parser-preflight.mjs` checks the exact package versions
  and parse functions; `build.sh` runs it before compiling, and the checker
  raises typed `ERR_PARSER_DEP` if the dependencies are missing or
  mismatched. There is no fallback regex/tokenizer and no download at scan
  time.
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
- **Entry-point content checks (maintained parsers, narrowed pinned-bundle
  contract):** HTML is parsed by the maintained HTML5 parser `parse5`;
  executable script elements come from the real parsed tree (comments,
  attributes, rawtext/RCDATA, template inertness and foreign content are
  handled by the parser). JavaScript (inline module scripts and generated
  glue) is parsed by the maintained ECMAScript parser `acorn`; the complete
  AST including template substitutions and all scopes is walked statically.
  This is a fail-closed contract for the **pinned generated application bundle
  shape**, not a general JavaScript interpreter/sandbox; any executable code
  outside that narrow shape fails:
  - `index.html`: parse errors fail closed (browser-compatible legacy
    `--!>` comment close and missing-doctype diagnostics are accepted only
    where parse5 produces the standard DOM); foreign content (`svg`/`math`) and
    `<base>` elements are rejected; only executable `<script type="module">`
    elements are allowed. Any default/classic script, `type=text/javascript`
    or other non-module type (including NBSP-prefixed type values, ASCII
    whitespace only trimmed), `nomodule` attribute or unsupported script
    element fails. External module `src` must be exactly `./d2s_web.js` (and
    have no inline content); inline modules may only import `./d2s_web.js`
    statically, side-effect/export-from or via a literal dynamic import, and
    must be valid ECMAScript module syntax under the pinned acorn parser.
    Template substitutions are parsed as executable code: `${new URL(...)}`,
    `${import(...)}`, `${await import(...)}` etc. are validated like any other
    expression, never ignored as template text. At least one executable module
    reference to `./d2s_web.js` is required.
  - `d2s_web.js` (glue): only the pinned static-bundle module shape is
    accepted (no static/dynamic module import/export-from in glue). Every
    executable `.wasm` string/static-template must resolve exactly to root
    `d2s_web_bg.wasm` using one of the documented **local sibling forms**:
    `"d2s_web_bg.wasm"`, `"./d2s_web_bg.wasm"` or `"/d2s_web_bg.wasm"`.
    Absolute URL schemes/authorities/network-path forms (including
    `https://d2s.invalid/d2s_web_bg.wasm` against the synthetic analyzer
    origin, `//d2s.invalid/...`, external hosts or alternate paths) are
    rejected rather than resolved against a fake base URL: at the concrete
    deployed origin an absolute URL would never fetch the published sibling
    module. Dynamic templates and concatenations that contain or could form
    wasm fragments (including split fragments such as `"evil.wa" + variable`
    and `` `evil.wa${"sm"}` ``) are rejected. Every `new URL(...)` call must be
    exactly `new URL("d2s_web_bg.wasm", import.meta.url)` (or local
    `./`/root-slash equivalent resolving to the same sibling module);
    identifiers, concatenations, templates, extra arguments, wrong bases,
    decoys and additional/conflicting calls fail even alongside a good call.
    URL identifier uses are limited to that exact call, `typeof`/`instanceof`,
    and pinned blob URL APIs (`createObjectURL`/`revokeObjectURL`); computed
    global access such as `globalThis["URL"]` and aliases are rejected. `new`
    expressions are limited to the pinned constructor allowlist for the glue
    and inline page script. Dynamic-evaluation/reflection identifiers (`eval`,
    `Function`, `constructor`, `AsyncFunction`, `GeneratorFunction`, `Proxy`,
    `require`) are rejected as identifiers and as statically determined member
    property names: dot `.constructor`, computed literal `["constructor"]`,
    template-free/concat static property strings and constant-bound static
    property names (for example `const c = "constructor"; ({})[c]`) fail
    closed. The pinned generated glue's benign `__proto__: null` object keys
    and `.prototype` reads are not in the dangerous set and remain accepted.
    At least one exact executable `new URL(...)` module reference is required.
  - `d2s_web_bg.wasm` must be a non-empty regular file whose first 8 bytes are
    the WebAssembly magic and version `00 61 73 6d 01 00 00 00`; every `.wasm`
    file in the output is checked for the same real header.
  - Diagnostics carry structural codes and generic messages only: offending
    specifiers, literals and absolute private paths are never echoed into
    stdout, stderr or the JSON report (relative filenames and exact byte counts
    are retained for budget/IO errors).
  - A directory with a required entry's name is rejected as missing.
- **Bounded AST static-entry policy (narrow pinned bundle, not a general
  substitution detector):**
  - Binding analysis is a syntactically bounded abstract interpretation, never
    execution: possible string values are propagated across declarations and
    plain assignments (unions over shadowed/redeclared scopes, bounded to 64
    values per name and 512 fixpoint iterations); names with compound/update/
    parameter/destructuring writes are treated as unknown. Alias values are a
    conservative tri-state set (`reflect`, `object`, `global`, `nonReflect`,
    `unknown`): global-object/`Reflect`/`Object` aliases are tracked with
    per-scope ordered assignment/declaration events, where unconditional plain
    assignments overwrite, conditional/loop assignments merge (union),
    parameters and unknown writes poison, and explicit later clear to an inert
    object literal (`let R=Reflect; R={a:1}; R.construct(...)`) is provably
    `nonReflect`. Unrecognized expressions (calls, function returns, non-global
    member reads such as `o.R`, arbitrary conditionals) are always `unknown`,
    never safe `nonReflect`; any nested-function write to a non-local binding
    poisons that name globally as `unknown`. `.construct` property access is
    accepted only when the receiver set is exactly `nonReflect` (literal
    primitive, static template string, or inert object/array literal with
    plain non-computed literal-valued properties and no
    `__proto__`/`prototype`/`constructor`/`URL` keys). 100-level alias/string
    chains are bounded and tested without stack overflow. This deliberately
    over-approximates shadowing/mutation rather than assuming a variable safe.
  - Computed member access is allowed only for: a statically numeric index
    (numeric literal, bitwise/arithmetic numeric expression, or a function-
    scoped identifier proven numeric across all its declarations/writes), a
    numeric static property string, `delete` of a dynamic key, or the pinned
    glue's `__wbindgen_enum_*` string-array index. Property/method names alone
    never imply numeric results: `.length` is numeric only for the exact pinned
    `passStringToWasm0` `buf` declared by `const buf =
    cachedTextEncoder.encode(arg)` (with the pinned top-level `new
    TextEncoder()` setup unshadowed/unreassigned); `.written` only for `ret`
    declared by the exact pinned `cachedTextEncoder.encodeInto(arg, view)`
    call; `.indexOf` only for pinned `__wbindgen_enum_*` string arrays or the
    exact pinned HTML `isMimeLike(parameter)` / `pushUnquotedToken(core)` string
    shapes; `.search` only for the exact pinned `describeError` `tailRaw`
    `tail.map(...).join("")` shape. Arbitrary `.length`/`.written`/
    `.byteLength`/`.indexOf`/`.charCodeAt`/`.codePointAt`/`.search` receivers
    are non-numeric and fail closed in numeric contexts. Any computed property
    resolving to a non-numeric static name or an unverifiable dynamic string is
    rejected; computed access on global-object aliases or `Reflect` is
    rejected.
  - `Reflect` use is even narrower than a generic reflection ban: only exact
    generated forwarding wrappers are allowed (`Reflect.get(arg0,arg1)`,
    `Reflect.has(arg0,arg1)`, `Reflect.set(arg0,arg1,arg2)` inside the pinned
    generated handler shape returning the result, with no result invocation,
    wrapper-name extraction/call, aliases, computed calls, `Reflect.construct`
    or `Reflect.apply`). The exact allowed wrapper forms are: simple
    `function __wbg_get/has/set/getOwnPropertyDescriptor(arg0[,arg1[,arg2]]) {
    return Reflect.*(arg0[,arg1[,arg2]]); }` declarations, and the pinned
    generated `const import0 = { __wbg_*_<16hex>: function() { return
    handleError(function(arg0,arg1[,arg2]) { const ret = ...; return ret; },
    arguments); }, ... }` shape. Generated wrapper names may appear only as
    those declarations/import-table property keys, never as extracted values
    or call names. Any other `Reflect.get`/`has`/`set` call, including
    sequence expressions `(0,"constructor")`, array-bound keys, constant/
    mutated/object properties, logical expressions, helper functions and
    assignment aliases (`let R; R=Reflect; R.construct(...)`), fails with a
    generic typed shape error. `Object.getOwnPropertyDescriptor` is allowed
    only in the exact generated forwarding wrapper; bare/other descriptor
    helpers (`getOwnPropertyDescriptor`, `getOwnPropertyNames`,
    `defineProperty`, etc.) and all non-allowlisted `Object` members fail
    closed. The `Object` member allowlist is exactly `prototype`, `is`,
    `getPrototypeOf` and the exact `getOwnPropertyDescriptor` wrapper and only
    on direct `Object`, never on an alias; `Object` aliases
    (`const O=Object`) and `globalThis.Object` member access are rejected.
    Descriptor APIs (`getOwnPropertyDescriptor*`, `getOwnPropertyNames/Symbols`,
    `defineProperty/Properties`, `__defineGetter__/__defineSetter__`,
    `__lookupGetter__/__lookupSetter__`) are rejected by property or identifier
    name regardless of receiver spelling/aliasing/global access unless they are
    the exact canonical direct `Object.getOwnPropertyDescriptor(arg0,arg1)`
    wrapper call; destructuring or computed extraction of descriptor names also
    fails. Arbitrary `.apply` is allowed only in the pinned `handleError`
    forwarding pattern. `new` expressions remain limited to the pinned
    constructor allowlist, so dynamic constructor recovery cannot be
    instantiated.
  - Dynamic template literals are accepted only when statically folded, when
    all substitutions are provably numeric, or when the quasi pattern and every
    substitution expression exactly match one of the pinned generated template
    shapes in the tracked page/glue (for example HTML `CLASSIC_LABEL`/`detail`/
    `failurePrefix`/`describeError` pairs and glue `val`/`module.status` member
    pairs); other dynamic templates are rejected.
    Non-numeric dynamic string concatenations with unknown parts are accepted
    only for the bounded static-piece allowlist observed in the pinned
    generated page/glue (HTML: `["="]`, `["<redacted-path>"]`,
    `["=","<redacted-path>"]`, `["..."]`, `[" ... "]`; glue: `["["]`,
    `["[","]"]`, `["Object("]`, `["Object(",")"]`), for provably numeric
    exact pinned numeric-provenance expressions listed above (encoder helper
    `.length`/`.written`, pinned enum/HTML string helper shapes), or the exact
    pinned `redactPathLikeTokens` redaction expression over
    `quote`/`content`/`redacted`. Empty static-piece sets never act as a
    fallback: unknown `+` unknown (including helper functions `j(x,y){return
    x+y}` and mutated `a+=''` variables) fails closed. All literal/split wasm
    fragments or `URL` static assemblies are rejected. This is an explicit
    bounded pinned-shape policy, not a general JavaScript substitution
    detector or sandbox.
  - 100-level global alias and string constant chains were added to verify
    bounded behaviour; diagnostic messages remain structural/generic.
- **No code execution:** the checker never executes, imports or
  JavaScript-evaluates downloaded/scanned HTML, JS or wasm. It only reads
  bytes, hashes them and statically parses the entry HTML/JS references
  described below with the pinned maintained parsers and a bounded AST policy.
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

**Operator-supported contract (explicit threat model):** this is a static
build artifact gate for a trusted, single-writer checked-out repository. It
is **not** a general secure filesystem daemon and does not claim protection
against an arbitrary concurrent same-user attacker racing the process within
single syscalls or restoring all observable file metadata between checkpoints.
What is enforced: adversarial static bundle contents, symlinks/path escapes,
replacement of the validation/root/output pathnames at checkpoints (including
ancestor directory redirection), report symlink/hijack at checkpoints, and
all of this tool's own reads/hashes/writes/renames/links/unlinks performed via
pinned `dir_fd=` handles with `O_NOFOLLOW`/`O_NONBLOCK`. The deterministic
hook regressions simulate persistent pathname replacements at named
checkpoints (root, ancestors, nested real directory, file read hooks, leaf
symlink/directory, parent/ancestor path redirect, report hijack at
before/after report rename) and require rejection or guarded rollback.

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
- **Ancestor/parent identity and nonblocking IO:** `open_root` records the
  dev:ino identity of every ancestor directory of the canonical root;
  checkpoints revalidate the root pathname and every ancestor path/type
  (renaming a parent aside and replacing it with a symlink to the moved tree
  fails `ERR_ROOT_CHANGED`, and publisher parent/ancestor redirects fail with
  no outside writes). File opens use `O_RDONLY|O_NOFOLLOW|O_NONBLOCK`, require
  regular-file fstat before reading, and verify the pre-open metadata snapshot
  before/after reading; a FIFO swapped in after enumeration fails typedly
  without blocking. Broker JSON requests/responses must be objects; malformed
  JSON or non-object values receive typed `ERR_ARGS`/`ERR_BROKER` errors
  without a traceback, and `writeJsonReport` uses a pinned parent dir_fd,
  exclusive temp create, expected source/destination-state checked rename and
  no path-based write/rename. Publication requires the staged directory to be
  inside the validated artifacts directory (external paths with matching
  basenames are rejected).
- **Remaining residual limits (explicit, not claimed race-proof):** the tool
  does not take a filesystem snapshot or lock. A hostile concurrent same-user
  writer that modifies the *content* of an already-opened original file in
  place can race the read; the broker compares pre-open, post-read fstat
  identity/size/mtime/ctime and read byte count and rejects observed changes,
  but a writer able to restore all observable metadata between those
  checkpoints (or mutate an already-open original tree while restoring
  metadata/path state between checkpoints) is outside this trusted
  single-writer contract and is not detectable by portable stdlib APIs.
  Similarly, a concurrent writer mutating original directory entries while a
  readdir/hash pass is in progress is outside the single-writer contract; all
  opens are pinned and pathname/ancestor swaps fail closed at checkpoints, but
  a scan is not an atomic snapshot of concurrently edited content. Directory/
  file rename semantics across process crash are not journaled (owned
  backup/stage entries may remain for manual recovery, never mixed contents).
  Linux execution of the Python `dir_fd=` path is not yet tested on a Linux
  runner; macOS with Python 3.15.3 is the validated host. Unsupported
  platforms fail the preflight with `ERR_PLATFORM` and never fall back to path
  traversal.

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
script) plus all correction/re-review regressions (46 checker, 31 build = 77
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

- Absolute-URL and dangerous-property regressions: synthetic-origin absolute
  wasm URL (`https://d2s.invalid/d2s_web_bg.wasm`) rejected for glue and
  inline page script, network-path `//d2s.invalid/...`, world-obvious external
  host, alternate path with sibling filename, absolute URL alongside a good
  call; computed `({})["constructor"]["constructor"]` CLI repro, dot
  `.constructor`, template/concat static property names, constant-bound
  property names, and `Function`/`constructor` member accesses; local sibling
  forms bare/`./`/root-slash remain accepted and real pinned HTML/glue pass.
- Maintained-parser and latest re-review regressions: pinned tracked
  `index.html` and real generated `d2s_web.js` positive controls; HTML5 `--!>`
  comment close bad/good cases, raw `</script foo="\"><!--\">` case,
  default/classic script, `type=text/javascript src=...`, `nomodule`, NBSP
  type, `<base>`, template `${new URL(...)}` / `${import(...)}` /
  `${await import(...)}` substitutions, 260-binding import with a later decoy
  import, inline syntax error, and template-substitution positive control;
  ECMAScript AST cases for template substitutions, non-literal `new URL`,
  division/regex context, `globalThis["URL"]` computed alias and direct
  computed `new`, split `"evil.wa" + variable`, dynamic template
  `` `evil.wa${"sm"}` ``, syntax error, and glue static import; diagnostics and
  JSON report redaction of `/Users/...` private paths and offending specifiers;
  standalone `writeJsonReport` pinned parent replacement; ancestor directory
  swap during scan; final-root-hook swap; broker FIFO swap nonblocking and
  malformed JSON protocol typed errors; external staged-bundle path refusal;
  repository ancestor redirect; and missing/mismatched pinned parser
  dependency preflight failure.

- DeepSeek finding-3 regressions: two-level/three-level/100-level global
  aliases with computed identifier/concat/template property keys; possible
  string sets across declarations and plain assignments (including mutation
  `let y=".wa"; y="x"`); split wasm string/template/nested-template forms;
  `Reflect.construct`/`Reflect.apply` recovered-URL and direct-URL calls,
  aliased/computed Reflect, Reflect.get on a global object, direct
  Reflect.get/has/set positive control; `const e=({})["eval"]`,
  `f=({})["Function"]`, `"con"+"structor"`, template constructor, free/aliased
  constructor property keys; unknown dynamic template/multi-literal concat
  rejection; all mirrored for inline HTML module scripts; and behavior checks
  that actual pinned HTML/generated glue remain within the allowlist.

- Fresh tri-state/Object-alias/numeric regressions (glue and inline HTML):
  unknown function-return/member/conditional construct receivers rejected;
  nested-function outer mutation and conditional clears poison; explicit inert
  clears (`R={}`, `R={a:1}`) stay positive; Object alias and
  `globalThis.Object` descriptors/basics, destructured/computed descriptor
  extraction, `getOwnPropertyNames/Descriptors`, and bare helpers rejected
  while the canonical generated wrapper remains positive; arbitrary
  `.written`/`.length`/`.byteLength`/`.indexOf`/`.charCodeAt`/`.codePointAt`/
  `.search` string-return objects and fake `passStringToWasm0`/`isMimeLike`
  lookalikes rejected. Pinned tracked `index.html` and generated glue pass
  unchanged.

- Fresh Kimi/DeepSeek Reflect/alias regressions: sequence property
  `Reflect.get(Object,(0,"constructor"))` with post-result invocation, array
  `keys[0]`, `Reflect.set` string/sequence constructor, 2-level/3-level/100-level
  global aliases and split strings, assignment aliases (`let R; R=Reflect;
  R.construct(...)`, `let R={}; R=Reflect; R.construct(...)`), explicit clear
  positive (`let R=Reflect; R={}; R.construct(...)` accepted), Reflect helper
  `g(k)`/`k||""`/mutated `k+=""`/object property `o.a`, bare and
  Object.getOwnPropertyDescriptor/Names recovery via `getPrototypeOf(...)` or
  `.value`, `Object.getOwnPropertyDescriptor` wrapper positive, wrapper
  extraction/alias invocation rejection, arrow/call/member/conditional
  construct receivers, and unknown `+` unknown mutated/helper concatenations;
  mirrored for inline HTML modules. All actual pinned HTML and generated glue
  pass unchanged.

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
- **Post-absolute-URL/constructor correction real build/publication run**
  (`build-11.log`, ignored): Python dir_fd preflight `{"ok": true, "python":
  "3.15.3", "platform": "darwin", "dir_fd": true}`; parser preflight
  `{"ok":true,"parse5":"8.1.1","acorn":"8.19.2","entities":"9.0.0"}` printed
  before compile; cargo raw 52,202,885 / post-bindgen 53,477,650 / optimized
  23,610,806; publisher printed `final gate passed` with the same 5 files and
  hashes, `traversalMode: "dirfd"`, `rootIdentityRevalidated: true`,
  `withinLimit: true`; `artifacts/pages` mode 0755; artifacts contained only
  `pages/` and the report file (no `.pages-prev.*`, `.pages-stage.*`,
  `.pages-report*`, `.pages-quarantine.*` or guard leftovers). Browser smoke
  was re-run against this published directory with the same positive/negative
  results above (CANVAS 1280x577, sprites 291, floor cells 289, typed 404
  without pack mount; session/servers closed).
- **Tests/checks run:** `node --test tools/cloudflare-pages/check-size.test.mjs
  tools/cloudflare-pages/build.test.mjs` — **77/77 pass** in this worktree
  (46 checker incl. real generated glue, pinned HTML, absolute-URL/constructor,
  Reflect/alias-assignment, Object-alias descriptor and numeric-provenance
  regressions and parser/redaction/FIFO/ancestor cases; 31 build/publisher incl.
  Python/parser preflight, external stage refusal, ancestor redirect and
  rollback cases); all original 23 tests remain and pass. `node tools/asset-check/check-assets.mjs` — `asset-policy
  OK (202 tracked files inspected)` (expected updated count after the new
  package/parser files are tracked in the commit). `cargo fmt --all --
  --check` pass; `git diff --check` pass; `cargo test -p d2s-web --locked
  --offline` — 9 tests passed, 0 failed (doc-tests: 0); `Cargo.lock`
  unchanged. Parser dependencies were installed with
  `npm --prefix tools/cloudflare-pages ci --ignore-scripts` from the committed
  exact-version/integrity `package-lock.json`; `node_modules` stays ignored and
  no parser package install scripts were run. Real-repo negative controls:
  `D2S_WASM_OPT=/definitely/not/a/wasm-opt` exits 1 before compile and leaves
  `artifacts/pages` unchanged; passing any argument exits 2. Hostile
  swap/hijack/parser regressions are exercised against isolated temporary
  fake repositories so the real published artifacts are not mutated.

This evidence covers the bounded Gate 1 Classic presentation smoke on a local
localhost host only. It is **not** a Cloudflare deployment, account test, full
game acceptance, simulation/replay parity proof, or a claim that wasm-opt
preserves every future engine outcome.
