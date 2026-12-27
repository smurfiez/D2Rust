#!/usr/bin/env bash
# Reproducible Cloudflare Pages static-asset build for the D2Rust Classic
# WASM shell.
#
# What this does:
#   1. Compiles `d2s-web` for wasm32-unknown-unknown in release mode with the
#      workspace's unchanged Cargo profiles (`--locked`).
#   2. Verifies the pinned wasm-bindgen CLI version (0.2.130).
#   3. Locates the pinned wasm-opt CLI (binaryen version 133, cargo crate
#      wasm-opt 0.133.0) from D2S_WASM_OPT, the workspace-local ignored tool
#      directory, or PATH. A missing or mismatched optimizer is a hard error;
#      optimization is never skipped and an unoptimized bundle is never
#      published as host-ready.
#   4. Runs `wasm-bindgen --target web --out-name d2s_web` and then
#      `wasm-opt -Oz` AFTER bindgen, replacing the staged wasm atomically only
#      on optimizer success. Cargo raw, post-bindgen and post-optimizer
#      uncompressed byte counts are printed separately.
#   5. Copies the tracked `apps/d2s-web/web/index.html` into the fresh staged
#      bundle and validates the complete staged bundle: exact tracked-page
#      structure/bytes, exact fresh pinned wasm-bindgen 0.2.130 output
#      comparison for d2s_web.js and optional .d.ts files from the raw cargo
#      wasm, plus allowlist, required entries, per-file cap and count gate.
#      There is no JavaScript semantic/dataflow permit-list; arbitrary
#      changed glue/bootstrap is rejected for review by exact comparison.
#   6. Publishes through `tools/cloudflare-pages/publish.mjs`: Python 3
#      stdlib `dir_fd=` operations (via fsbroker.py / fsdirfd.mjs, preflighted
#      early) pin the repository `artifacts` directory by an opened directory
#      descriptor and identity (no path-based fallback; unsupported platforms
#      fail typed). The previous `artifacts/pages` is kept as an owned backup,
#      the complete staged directory is renamed into place relative to the
#      pinned descriptor, the full checker re-runs on the pinned published
#      directory handle, and only then is the diagnostic report atomically
#      installed at `artifacts/cloudflare-pages-size-report.json` (ignored,
#      never committed). Any failure before commit rolls back both
#      `artifacts/pages` and the report to the previous complete publication
#      (or leaves them absent on a first build). No per-file publication into
#      `artifacts/pages` occurs, so a late error cannot leave a mixed bundle.
#      Symlinks/other unexpected leaves are cleared or quarantined without
#      following targets; the prior report is guarded by an owned hard link and
#      strict identity/content checks. No `.local/imports` media, packs,
#      archives, server files, Worker code or Cloudflare configuration is
#      included.
#
# This is static packaging and size instrumentation only. It performs no
# deployment, uses no Cloudflare account/token/config and makes no claim that
# the optimizer preserves every simulation/replay outcome or that a deployment
# would succeed.
#
# Usage: tools/cloudflare-pages/build.sh   (no arguments; safe from any cwd)
# Optional environment:
#   D2S_WASM_OPT  explicit wasm-opt executable path (must report version 133)
#   D2S_PYTHON    explicit Python 3 interpreter name/path (must pass dir_fd
#                 preflight; default python3)
#
# Provision the pinned optimizer locally (ignored tool folder, no global
# install) if it is missing:
#   cargo install wasm-opt --version 0.133.0 --locked \
#     --root target/tooling/wasm-opt

set -euo pipefail

EXPECTED_BINDGEN_VERSION="wasm-bindgen 0.2.130"
EXPECTED_WASM_OPT_VERSION="wasm-opt version 133 (version_133)"
ALLOWED_PAGE_FILES=" index.html d2s_web.js d2s_web_bg.wasm d2s_web.d.ts d2s_web_bg.wasm.d.ts "
REPORT_REL="artifacts/cloudflare-pages-size-report.json"

STAGE=""
ARTIFACTS_REAL=""

die() {
  printf 'cloudflare-pages build: error: %s\n' "$*" >&2
  exit 1
}

usage_error() {
  printf 'cloudflare-pages build: usage error: %s\n' "$*" >&2
  exit 2
}

cleanup() {
  local status=$?
  if [[ -n "${STAGE:-}" && -d "$STAGE" && ! -L "$STAGE" && -n "${ARTIFACTS_REAL:-}" ]]; then
    case "$STAGE" in
      "$ARTIFACTS_REAL"/.pages-stage.*)
        rm -rf -- "$STAGE"
        ;;
    esac
  fi
  exit "$status"
}

trap cleanup EXIT

if [[ $# -ne 0 ]]; then
  usage_error "tools/cloudflare-pages/build.sh takes no arguments (the output directory artifacts/pages is fixed)"
fi

SCRIPT_DIR="$(CDPATH= cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)" || die "cannot resolve script directory"
REPO_ROOT="$(CDPATH= cd -- "$SCRIPT_DIR/../.." && pwd -P)" || die "cannot resolve repository root"
[[ -f "$REPO_ROOT/Cargo.toml" ]] || die "repository root does not contain Cargo.toml"
[[ -f "$REPO_ROOT/apps/d2s-web/web/index.html" ]] || die "tracked page apps/d2s-web/web/index.html is missing"
CHECKER="$SCRIPT_DIR/check-size.mjs"
[[ -f "$CHECKER" && ! -L "$CHECKER" ]] || die "size checker tools/cloudflare-pages/check-size.mjs is missing"
PUBLISHER="$SCRIPT_DIR/publish.mjs"
[[ -f "$PUBLISHER" && ! -L "$PUBLISHER" ]] || die "publisher tools/cloudflare-pages/publish.mjs is missing"

ARTIFACTS="$REPO_ROOT/artifacts"
PAGES="$ARTIFACTS/pages"

# Canonical safety check for an existing directory below the repo root.
assert_real_dir() {
  local path="$1" expected="$2" label="$3" real
  [[ ! -L "$path" ]] || die "refusing symlink at $label (output paths must stay inside repository artifacts)"
  [[ -d "$path" ]] || die "$label is not a directory"
  real="$(CDPATH= cd -- "$path" && pwd -P)" || die "$label could not be resolved"
  [[ "$real" == "$expected" ]] || die "$label resolves outside repository artifacts"
}

check_existing_page_entries() {
  local pages_dir="$1" entry name
  local existing=()
  local saved_nullglob saved_dotglob
  saved_nullglob="$(shopt -p nullglob || true)"
  saved_dotglob="$(shopt -p dotglob || true)"
  shopt -s nullglob dotglob
  existing=( "$pages_dir"/* )
  eval "$saved_nullglob"
  eval "$saved_dotglob"
  if [[ "${#existing[@]}" -eq 0 ]]; then
    return 0
  fi
  for entry in "${existing[@]}"; do
    name="${entry##*/}"
    if [[ -L "$entry" || ! -f "$entry" ]]; then
      die "refusing to replace non-regular existing entry in artifacts/pages: $(printf '%q' "$name")"
    fi
    case " $ALLOWED_PAGE_FILES " in
      *" $name "*) ;;
      *) die "refusing to purge unexpected existing entry in artifacts/pages: $(printf '%q' "$name") (remove it manually)" ;;
    esac
  done
}

# Precheck output paths BEFORE resolving tools or compiling, so symlink escapes
# and unexpected stale entries fail fast without writing anything.
if [[ -L "$ARTIFACTS" ]]; then
  die "refusing symlink at artifacts (output root must be a real directory inside the repository)"
fi
if [[ -e "$ARTIFACTS" ]]; then
  assert_real_dir "$ARTIFACTS" "$REPO_ROOT/artifacts" "artifacts"
fi
if [[ -L "$PAGES" ]]; then
  die "refusing symlink at artifacts/pages (output root must be a real directory inside the repository)"
fi
if [[ -e "$PAGES" ]]; then
  [[ -d "$PAGES" ]] || die "artifacts/pages exists but is not a directory"
  assert_real_dir "$PAGES" "$ARTIFACTS/pages" "artifacts/pages"
  check_existing_page_entries "$PAGES"
fi

# Resolve and verify tools before creating any output.
CARGO_BIN="$(command -v cargo 2>/dev/null || true)"
[[ -n "$CARGO_BIN" ]] || die "cargo is required on PATH"
NODE_BIN="$(command -v node 2>/dev/null || true)"
[[ -n "$NODE_BIN" ]] || die "node is required on PATH"

# Python 3 with stdlib dir_fd operations is required for descriptor-pinned
# traversal/publication (no path-based fallback). Preflight before compiling.
PYTHON_REQUEST="${D2S_PYTHON:-python3}"
if [[ "$PYTHON_REQUEST" == */* ]]; then
  if [[ -x "$PYTHON_REQUEST" && ! -d "$PYTHON_REQUEST" ]]; then
    PYTHON_BIN="$PYTHON_REQUEST"
  else
    PYTHON_BIN=""
  fi
else
  PYTHON_BIN="$(command -v "$PYTHON_REQUEST" 2>/dev/null || true)"
fi
[[ -n "$PYTHON_BIN" ]] || die "Python 3 with stdlib dir_fd support is required (expected python3; set D2S_PYTHON to an explicit interpreter)"
[[ -f "$SCRIPT_DIR/fsbroker.py" && ! -L "$SCRIPT_DIR/fsbroker.py" ]] || die "fsbroker.py is missing"
PREFLIGHT_OUTPUT="$("$PYTHON_BIN" "$SCRIPT_DIR/fsbroker.py" --preflight 2>&1)" || die "Python dir_fd preflight failed: $PREFLIGHT_OUTPUT"
export D2S_PYTHON="$PYTHON_BIN"
# Pinned maintained HTML5/ECMAScript parsers (parse5, acorn) are required for
# entry validation; missing/mismatched node_modules fails before compiling.
[[ -f "$SCRIPT_DIR/parsers.mjs" && ! -L "$SCRIPT_DIR/parsers.mjs" ]] || die "parsers.mjs is missing"
[[ -f "$SCRIPT_DIR/parser-preflight.mjs" && ! -L "$SCRIPT_DIR/parser-preflight.mjs" ]] || die "parser-preflight.mjs is missing"
PARSER_PREFLIGHT_OUTPUT="$("$NODE_BIN" "$SCRIPT_DIR/parser-preflight.mjs" 2>&1)" || die "pinned parser preflight failed: $PARSER_PREFLIGHT_OUTPUT (provision with: npm --prefix tools/cloudflare-pages ci --ignore-scripts)"
BINDGEN_BIN="$(command -v wasm-bindgen 2>/dev/null || true)"
[[ -n "$BINDGEN_BIN" ]] || die "wasm-bindgen CLI is required (expected $EXPECTED_BINDGEN_VERSION)"
BINDGEN_OUTPUT="$("$BINDGEN_BIN" --version 2>&1)" || die "wasm-bindgen --version failed"
BINDGEN_OUTPUT="${BINDGEN_OUTPUT%%$'\n'*}"
BINDGEN_OUTPUT="${BINDGEN_OUTPUT%$'\r'}"
if [[ "$BINDGEN_OUTPUT" != "$EXPECTED_BINDGEN_VERSION" ]]; then
  die "wasm-bindgen version mismatch: expected '$EXPECTED_BINDGEN_VERSION', got '$BINDGEN_OUTPUT'"
fi

WASM_OPT_BIN=""
WASM_OPT_SOURCE=""
WASM_OPT_VERSION_OUTPUT=""
check_wasm_opt() {
  local candidate="$1" source_label="$2" output
  [[ -n "$candidate" ]] || die "wasm-opt candidate from $source_label is empty"
  [[ -f "$candidate" ]] || die "wasm-opt candidate from $source_label is missing or not a regular file (expected $EXPECTED_WASM_OPT_VERSION; cargo crate wasm-opt 0.133.0)"
  [[ -x "$candidate" ]] || die "wasm-opt candidate from $source_label is not executable"
  output="$("$candidate" --version 2>&1)" || die "wasm-opt candidate from $source_label failed --version"
  output="${output%%$'\n'*}"
  output="${output%$'\r'}"
  if [[ "$output" != "$EXPECTED_WASM_OPT_VERSION" ]]; then
    die "wasm-opt version mismatch from $source_label: expected '$EXPECTED_WASM_OPT_VERSION' (cargo crate wasm-opt 0.133.0 / binaryen version 133), got '$output'"
  fi
  WASM_OPT_VERSION_OUTPUT="$output"
}

if [[ -n "${D2S_WASM_OPT+x}" ]]; then
  [[ -n "${D2S_WASM_OPT}" ]] || die "D2S_WASM_OPT is set but empty (expected an explicit wasm-opt executable path)"
  WASM_OPT_BIN="$D2S_WASM_OPT"
  WASM_OPT_SOURCE="D2S_WASM_OPT"
  check_wasm_opt "$WASM_OPT_BIN" "$WASM_OPT_SOURCE"
elif [[ -e "$REPO_ROOT/target/tooling/wasm-opt/bin/wasm-opt" || -L "$REPO_ROOT/target/tooling/wasm-opt/bin/wasm-opt" ]]; then
  WASM_OPT_BIN="$REPO_ROOT/target/tooling/wasm-opt/bin/wasm-opt"
  WASM_OPT_SOURCE="workspace-local target/tooling/wasm-opt/bin/wasm-opt"
  check_wasm_opt "$WASM_OPT_BIN" "$WASM_OPT_SOURCE"
else
  WASM_OPT_BIN="$(command -v wasm-opt 2>/dev/null || true)"
  if [[ -z "$WASM_OPT_BIN" ]]; then
    die "wasm-opt is required but was not found. Install the pinned optimizer into the ignored workspace tool folder: cargo install wasm-opt --version 0.133.0 --locked --root target/tooling/wasm-opt (or set D2S_WASM_OPT to a binary reporting '$EXPECTED_WASM_OPT_VERSION')"
  fi
  WASM_OPT_SOURCE="PATH"
  check_wasm_opt "$WASM_OPT_BIN" "$WASM_OPT_SOURCE"
fi

# Now create/validate output directories. All paths stay inside artifacts.
mkdir -p -- "$ARTIFACTS" || die "could not create repository artifacts directory"
assert_real_dir "$ARTIFACTS" "$REPO_ROOT/artifacts" "artifacts"
ARTIFACTS_REAL="$ARTIFACTS"

NODE_VERSION="$("$NODE_BIN" --version 2>&1)" || die "node --version failed"
CARGO_VERSION="$("$CARGO_BIN" --version 2>&1)" || die "cargo --version failed"
printf 'cloudflare-pages build: cargo: %s\n' "$CARGO_VERSION"
printf 'cloudflare-pages build: node: %s\n' "$NODE_VERSION"
printf 'cloudflare-pages build: python dir_fd preflight: %s\n' "$PREFLIGHT_OUTPUT"
printf 'cloudflare-pages build: parser preflight: %s\n' "$PARSER_PREFLIGHT_OUTPUT"
printf 'cloudflare-pages build: wasm-bindgen: %s\n' "$BINDGEN_OUTPUT"
printf 'cloudflare-pages build: wasm-opt (%s): %s\n' "$WASM_OPT_SOURCE" "$WASM_OPT_VERSION_OUTPUT"

cd "$REPO_ROOT"

# 1. Workspace-pinned release build (root profiles unchanged).
cargo_args=( build -p d2s-web --target wasm32-unknown-unknown --release --locked )
"$CARGO_BIN" "${cargo_args[@]}" || die "cargo build -p d2s-web --target wasm32-unknown-unknown --release --locked failed"
RAW_WASM="$REPO_ROOT/target/wasm32-unknown-unknown/release/d2s_web.wasm"
[[ -f "$RAW_WASM" && ! -L "$RAW_WASM" ]] || die "cargo build did not produce a regular target/wasm32-unknown-unknown/release/d2s_web.wasm"
[[ -s "$RAW_WASM" ]] || die "cargo build produced an empty d2s_web.wasm"
RAW_CARGO_BYTES="$(wc -c < "$RAW_WASM" | tr -d ' ')"
printf 'cloudflare-pages build: cargo raw wasm: %s bytes\n' "$RAW_CARGO_BYTES"

# Dedicated staging directory inside the ignored artifacts folder. Never uses
# an arbitrary path or reuses/deletes the published directory.
STAGE="$(mktemp -d "$ARTIFACTS_REAL/.pages-stage.XXXXXX")" || die "could not create staging directory"
case "$STAGE" in
  "$ARTIFACTS_REAL"/.pages-stage.*) ;;
  *) die "unexpected staging directory location" ;;
esac
[[ ! -L "$STAGE" && -d "$STAGE" ]] || die "staging directory is not a real directory"
# mktemp -d creates mode 0700; the published static directory should have the
# normal readable directory mode like a regular artifacts/pages directory.
chmod 0755 "$STAGE" || die "could not set staging directory permissions"

# 2. Bindgen web glue + wasm into the fresh staging directory.
BINDGEN_ARGS=( --target web --out-dir "$STAGE" --out-name d2s_web "$RAW_WASM" )
"$BINDGEN_BIN" "${BINDGEN_ARGS[@]}" || die "wasm-bindgen --target web failed"

# 3. Copy the existing tracked static page HTML (no server config, no media).
cp -- "$REPO_ROOT/apps/d2s-web/web/index.html" "$STAGE/index.html" || die "could not copy apps/d2s-web/web/index.html"

STAGE_WASM="$STAGE/d2s_web_bg.wasm"
[[ -f "$STAGE_WASM" && ! -L "$STAGE_WASM" ]] || die "wasm-bindgen did not produce d2s_web_bg.wasm"

# 4. wasm-opt -Oz AFTER bindgen, to a temporary file, replacing the intended
# filename atomically only on optimizer success.
WASM_BEFORE_BYTES="$(wc -c < "$STAGE_WASM" | tr -d ' ')"
printf 'cloudflare-pages build: post-bindgen wasm before wasm-opt: %s bytes\n' "$WASM_BEFORE_BYTES"
OPT_TMP="$STAGE/.d2s_web_bg.wasm.wasm-opt.tmp"
WASM_OPT_ARGS=( -Oz "$STAGE_WASM" -o "$OPT_TMP" )
if ! "$WASM_OPT_BIN" "${WASM_OPT_ARGS[@]}"; then
  die "wasm-opt -Oz failed; refusing to publish an unoptimized bundle"
fi
[[ -f "$OPT_TMP" && ! -L "$OPT_TMP" ]] || die "wasm-opt did not produce its regular output file"
[[ -s "$OPT_TMP" ]] || die "wasm-opt produced an empty wasm file"
WASM_AFTER_BYTES="$(wc -c < "$OPT_TMP" | tr -d ' ')"
mv -f -- "$OPT_TMP" "$STAGE_WASM" || die "could not atomically replace staged wasm with optimized output"
printf 'cloudflare-pages build: wasm-opt -Oz: before=%s bytes after=%s bytes delta=%s bytes (before is post-bindgen, not cargo raw)\n' \
  "$WASM_BEFORE_BYTES" "$WASM_AFTER_BYTES" "$((WASM_BEFORE_BYTES - WASM_AFTER_BYTES))"

# 5. Validate the staged output shape and exact pinned toolchain outputs before
# publishing anything. The checker compares index.html against the tracked
# source and d2s_web.js/.d.ts against fresh pinned wasm-bindgen 0.2.130 output
# generated from the raw cargo wasm; it does not classify JS expressions.
STAGE_ENTRIES=()
saved_nullglob="$(shopt -p nullglob || true)"
saved_dotglob="$(shopt -p dotglob || true)"
shopt -s nullglob dotglob
STAGE_ENTRIES=( "$STAGE"/* )
eval "$saved_nullglob"
eval "$saved_dotglob"
[[ "${#STAGE_ENTRIES[@]}" -gt 0 ]] || die "staged output is empty"
for entry in "${STAGE_ENTRIES[@]}"; do
  name="${entry##*/}"
  if [[ -L "$entry" || ! -f "$entry" ]]; then
    die "staged output contains a non-regular or unexpected entry: $(printf '%q' "$name")"
  fi
  case " $ALLOWED_PAGE_FILES " in
    *" $name "*) ;;
    *) die "staged output contains an unexpected file: $(printf '%q' "$name")" ;;
  esac
done
for required in index.html d2s_web.js d2s_web_bg.wasm; do
  [[ -f "$STAGE/$required" && ! -L "$STAGE/$required" && -s "$STAGE/$required" ]] || die "staged output is missing required non-empty file: $required"
done
STAGE_FILE_COUNT="${#STAGE_ENTRIES[@]}"

# Stage gate: fail before touching artifacts/pages if the optimized bundle is
# over budget, malformed, or its bootstrap/glue/declarations are not exact
# pinned source/toolchain output.
CHECK_ARGS=( --root "$STAGE" --wasm-opt-version "$WASM_OPT_VERSION_OUTPUT" --raw-wasm "$RAW_WASM" --bindgen "$BINDGEN_BIN" )
if ! "$NODE_BIN" "$CHECKER" "${CHECK_ARGS[@]}" >/dev/null; then
  die "staged static asset bundle failed the per-file budget/entry gate; artifacts/pages was not modified"
fi

# 6. Bundle-atomic publication with rollback (see publish.mjs): validates the
# complete staged bundle, swaps the complete directory into artifacts/pages,
# re-runs the full gate on the published directory, installs the size report
# atomically, and rolls back pages + report on any failure before commit.
PUBLISH_ARGS=( "$STAGE" "$WASM_OPT_VERSION_OUTPUT" --raw-wasm "$RAW_WASM" --bindgen "$BINDGEN_BIN" )
if ! "$NODE_BIN" "$PUBLISHER" "${PUBLISH_ARGS[@]}"; then
  die "publication failed; previous artifacts/pages and size report were preserved (rollback) where possible"
fi
# The staged directory was renamed into artifacts/pages; nothing left to stage.
STAGE=""

printf 'cloudflare-pages build: published %s static files to artifacts/pages (whole-bundle swap)\n' "$STAGE_FILE_COUNT"
printf 'cloudflare-pages build: size report (ignored artifact): %s\n' "$REPORT_REL"
printf 'cloudflare-pages build: per-file 25 MiB gate passed on uncompressed bytes; no deployment, account or Cloudflare configuration was used\n'
