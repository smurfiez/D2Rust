#!/usr/bin/env bash
# New D2Rust worktrees only. Never deletes or rewrites an existing worktree.
set -euo pipefail
usage() { printf 'usage: scripts/new-wt.sh <absolute-new-path> <new-branch> [commit-ish]\n' >&2; exit 2; }
die() { printf 'new-wt: %s\n' "$*" >&2; exit 1; }
[[ $# -ge 2 && $# -le 3 ]] || usage
DESTINATION=$1
BRANCH=$2
BASE=${3:-HEAD}
[[ "$DESTINATION" = /* && "$DESTINATION" != *$'\n'* && "$DESTINATION" != *$'\r'* ]] || usage
[[ "$BASE" != -* ]] || die 'base must not look like an option'
SCRIPT_ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd -P) || die 'cannot locate helper'
COMMON=$(git -C "$SCRIPT_ROOT" rev-parse --git-common-dir) || die 'cannot locate Git common directory'
COMMON_GIT_DIR=$(CDPATH= cd -- "$SCRIPT_ROOT" && cd -- "$COMMON" && pwd -P) || die 'cannot resolve common directory'
SOURCE_ROOT=$(CDPATH= cd -- "$COMMON_GIT_DIR/.." && pwd -P) || die 'cannot resolve primary checkout'
[[ -f "$SOURCE_ROOT/Cargo.toml" ]] || die 'primary checkout not found'
DEST_PARENT=$(dirname -- "$DESTINATION")
[[ -d "$DEST_PARENT" && ! -L "$DEST_PARENT" ]] || die 'destination parent must be a real existing directory'
DEST_PARENT=$(CDPATH= cd -- "$DEST_PARENT" && pwd -P)
DESTINATION="$DEST_PARENT/$(basename -- "$DESTINATION")"
SOURCE_TARGET=${D2S_WARM_TARGET:-"$SOURCE_ROOT/target"}
[[ -d "$SOURCE_TARGET" && ! -L "$SOURCE_TARGET" ]] || die 'warm target must be an existing real directory'
SOURCE_TARGET=$(CDPATH= cd -- "$SOURCE_TARGET" && pwd -P)
[[ ! -e "$DESTINATION" && ! -L "$DESTINATION" ]] || die 'destination already exists'
case "$DESTINATION" in */.[Gg][Ii][Tt]|*/.[Gg][Ii][Tt]/*) die 'destination may not be .git';; esac
cd "$SOURCE_ROOT"
case "$BRANCH" in refs/heads/*) die 'supply a short new branch name';; esac
git check-ref-format --branch "$BRANCH" >/dev/null || die 'invalid branch'
if git show-ref --verify --quiet "refs/heads/$BRANCH"; then die 'branch already exists'; else [[ $? -eq 1 ]] || die 'cannot inspect branches'; fi
BASE=$(git rev-parse --verify --quiet --end-of-options "$BASE^{commit}") || die 'base is not a commit'
LISTING=$(git worktree list --porcelain) || die 'cannot list worktrees'
SOURCE_KNOWN=0
while IFS= read -r candidate; do
  CANDIDATE_ROOT=$(CDPATH= cd -- "$candidate" && pwd -P) || die 'worktree location cannot be resolved'
  case "$DEST_PARENT/" in "$CANDIDATE_ROOT/"*) die 'destination may not be inside an existing worktree';; esac
  [[ "$SOURCE_TARGET" = "$CANDIDATE_ROOT/target" ]] && SOURCE_KNOWN=1
done < <(printf '%s\n' "$LISTING" | awk '/^worktree / {sub(/^worktree /, ""); print}')
[[ "$SOURCE_KNOWN" -eq 1 ]] || die 'warm source must be target/ of a registered D2Rust worktree'
[[ "$SOURCE_TARGET" != "$DESTINATION/target" ]] || die 'destination is inside source target'
readonly SOURCE_ROOT SOURCE_TARGET DESTINATION BRANCH BASE SOURCE_KNOWN
PLATFORM=$(uname -s)
DEVICE_OK=0
case "$PLATFORM" in
 Darwin)
  EXPECTED_BACKEND=apfs
  [[ "$(stat -f %d "$SOURCE_TARGET")" = "$(stat -f %d "$DEST_PARENT")" ]] && DEVICE_OK=1
  [[ "$(df -t apfs "$SOURCE_TARGET" 2>/dev/null | wc -l | tr -d ' ')" -ge 2 ]] || die 'source is not on APFS'
  [[ "$(df -t apfs "$DEST_PARENT" 2>/dev/null | wc -l | tr -d ' ')" -ge 2 ]] || die 'destination is not on APFS'
  ;;
 Linux)
  EXPECTED_BACKEND=ficlone
  [[ "$(stat -c %d "$SOURCE_TARGET")" = "$(stat -c %d "$DEST_PARENT")" ]] && DEVICE_OK=1
  ;;
 *) die 'unsupported platform; hardlink target/deps alternative requires separate approval';;
esac
[[ "$DEVICE_OK" -eq 1 ]] || die 'source and destination must be on the same filesystem'
unset CARGO_TARGET_DIR SPROUT_DISABLE
if [[ -x "$SOURCE_ROOT/target/tooling/git-sprout/bin/git-sprout" ]]; then
  SPROUT="$SOURCE_ROOT/target/tooling/git-sprout/bin/git-sprout"
elif command -v git-sprout >/dev/null 2>&1; then
  SPROUT=$(command -v git-sprout)
else
  die "install with: CARGO_HOME=\"$SOURCE_ROOT/target/tooling/cargo-home\" cargo install git-sprout --version 0.1.4 --locked --root \"$SOURCE_ROOT/target/tooling/git-sprout\""
fi
SPROUT_VERSION=$("$SPROUT" --version) || die 'cannot execute selected git-sprout'
printf 'new-wt: %s (%s); no plain-worktree fallback\n' "$SPROUT" "$SPROUT_VERSION"
# Check all links and the source/destination relationship before creating Git.
python3 "$SCRIPT_ROOT/scripts/reflink_tree.py" inspect "$SOURCE_TARGET"
PROBE=$(mktemp -d "$DEST_PARENT/.d2rust-reflink-probe.XXXXXX") || die 'cannot create probe directory'
cleanup_probe() {
  local status=$?
  case "$PROBE" in
    "$DEST_PARENT"/.d2rust-reflink-probe.*)
      if [[ -d "$PROBE" && ! -L "$PROBE" ]]; then
        rm -rf -- "$PROBE" || [[ "$status" -ne 0 ]] || return 1
      fi
      ;;
  esac
  return "$status"
}
trap cleanup_probe EXIT
PROBE_FILE="$SOURCE_TARGET/.rustc_info.json"
[[ -f "$PROBE_FILE" && ! -L "$PROBE_FILE" ]] || die 'standard warm-cache .rustc_info.json required for a read-only source probe'
if [[ "$PLATFORM" = Darwin ]]; then
  python3 "$SCRIPT_ROOT/scripts/reflink_tree.py" probe "$PROBE_FILE" "$PROBE/clone"
else
  cp --reflink=always "$PROBE_FILE" "$PROBE/clone" || die 'kernel refused reflink; no Git changes made'
  cmp -- "$PROBE_FILE" "$PROBE/clone"
  cp -- "$PROBE_FILE" "$PROBE/original"
  printf 'independent-append\n' >> "$PROBE/clone"
  cmp -- "$PROBE_FILE" "$PROBE/original"
  ! cmp -s -- "$PROBE_FILE" "$PROBE/clone" || die 'clone unexpectedly matches source after clone-only append'
  [[ "$(stat -c %i "$PROBE_FILE")" != "$(stat -c %i "$PROBE/clone")" ]] || die 'a hardlink is not a reflink'
  ! cmp -s -- "$PROBE/original" "$PROBE/clone" || die 'clone did not mutate independently'
fi
cleanup_probe
PROBE=''
trap - EXIT
printf 'new-wt: command: %q add %q -b %q %q\n' "$SPROUT" "$DESTINATION" "$BRANCH" "$BASE"
unset SPROUT_DISABLE
export SPROUT_STATS=1
STATS="$SOURCE_ROOT/artifacts/worktrees/sprout-${BRANCH//\//-}.jsonl"
[[ ! -e "$STATS" ]] || die 'a stats record already exists for this candidate; refusing to overwrite it'
mkdir -p -- "$(dirname -- "$STATS")"
export SPROUT_STATS_FILE="$STATS"
if ! "$SPROUT" add "$DESTINATION" -b "$BRANCH" "$BASE"; then
  printf 'new-wt: tool failed. Inspect `git worktree list` and `git branch --list %q`; retained tree=%s branch=%s\n' "$BRANCH" "$DESTINATION" "$BRANCH" >&2
  exit 1
fi
[[ -d "$DESTINATION" && ! -L "$DESTINATION" ]] || die 'creation did not produce a real directory; inspect `git worktree list`'
[[ "$(git -C "$DESTINATION" rev-parse HEAD)" = "$BASE" ]] || die 'created HEAD does not equal requested base'
[[ ! -e "$DESTINATION/target" && ! -L "$DESTINATION/target" ]] || die 'unexpected target in new worktree; inspect `git worktree list`'
python3 "$SCRIPT_ROOT/scripts/reflink_stats.py" verify-stats "$STATS" "$EXPECTED_BACKEND" "$SOURCE_ROOT"
if [[ "$PLATFORM" = Darwin ]]; then
  printf 'new-wt: seed command: python3 %q %q %q\n' "$SCRIPT_ROOT/scripts/reflink_tree.py" "$SOURCE_TARGET" "$DESTINATION/target"
  python3 "$SCRIPT_ROOT/scripts/reflink_tree.py" seed "$SOURCE_TARGET" "$DESTINATION/target"
else
  printf 'new-wt: seed command: cp -a --reflink=always %q %q\n' "$SOURCE_TARGET" "$DESTINATION"
  cp -a --reflink=always "$SOURCE_TARGET" "$DESTINATION" || die 'seed failed; inspect listed new worktree before any recovery'
  python3 "$SCRIPT_ROOT/scripts/reflink_tree.py" fix-links "$SOURCE_TARGET" "$DESTINATION/target"
fi
SOURCE_KIB=$(du -sk "$SOURCE_TARGET" 2>/dev/null | awk '{print $1}' || printf unavailable)
DEST_KIB=$(du -sk "$DESTINATION/target" 2>/dev/null | awk '{print $1}' || printf unavailable)
printf 'new-wt: created %s [%s], destination target independent from shared mutable CARGO_TARGET_DIR\n' "$DESTINATION" "$BRANCH"
printf 'new-wt: du -sk (shared extents may be counted per path; not exclusive ownership) source=%s destination=%s\n' "$SOURCE_KIB" "$DEST_KIB"
git worktree list
