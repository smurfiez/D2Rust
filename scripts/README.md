# Reflinked D2Rust worktrees

This is a small one-command helper for **new** D2Rust worktrees, implemented
with the user's first-choice [`git-sprout`](https://github.com/alltuner/git-sprout)
and an independent warm Cargo target per worktree.

```sh
scripts/new-wt.sh <absolute-new-path> <new-branch> [commit-ish]
```

The defaults are the primary checkout's `HEAD` and its warm `target/`.
`D2S_WARM_TARGET` may explicitly choose another registered D2Rust worktree's
`target/`, but never an arbitrary filesystem directory. New destinations and
branches must not already exist. Destinations nested in an existing worktree,
inside its warm cache, or under `.git` are rejected. A default branch/ref is
resolved before any changes and records resolve under the main checkout.
The helper never sets a shared mutable `CARGO_TARGET_DIR`.

## What gets cloned

1. Git-sprout adds the ordinary new checkout. Its documented behavior clones
   only qualifying tracked files, not ignored `target/`, `.local/` or `artifacts/`.
   No Git alias is substituted: the selected tool executable is invoked directly.
2. `SPROUT_DISABLE` is cleared for the invocation. `SPROUT_STATS=1` produces a
   bounded JSON record. The helper requires APFS cloning with `fell_back=false`,
   `clone_backend=apfs`, a positive cloned count and the selected source checkout;
   an incomplete record, wrong source, zero cloned paths or fallback fails loudly.
3. The warm target is separately seeded as `new-worktree/target`. On APFS,
   `scripts/reflink_tree.py` uses the actual `clonefile` system call, not `cp -c`
   merely assuming success. Apple's `cp -c` can fall back to an ordinary copy on
   unsupported filesystems; direct `clonefile` instead rejects that condition.
   Linux uses `cp --reflink=always`, not a best-effort plain copy. Both source and
   destination must be on the same filesystem, proven before any Git mutation.
   Optional host-specific `target/tooling/` data is intentionally excluded from
   new seeds. Other links must resolve inside the cloned target or creation fails.
   Source target contents are never modified.

A retained link is rebased into the new target before use. The main cache had
host-tool links whose targets must not leak into a new worktree; now those tool
artifacts are excluded, and retained links are validated rather than silently
left pointing into the source. No plain-copy fallback or hardlink shortcut is
silently enabled. If cloning is unsupported, stop before creation. A proposed
alternative is hardlinks only under immutable, content-hashed `target/deps/`
(safe if written once), with ordinary copies for the rest; that different design
requires further explicit approval and warning rather than being assumed here.

This is copy-on-write fileblock sharing, not unsafe reuse of one mutable Cargo
output directory. Cargo checks write into each checkout's own target. A warm
seed can preserve useful dependency work, but incremental compilation is not
promised to be instant and copied build output is not replay acceptance. Do not
seed while a build is actively rewriting the source cache.

## Tool setup

APFS/strict directory-clone availability was tested locally with a source file,
a directory and edits. Neither `git-sprout`, `git-cow` nor `cargo-shared-target`
was installed initially. Following the user's approval, exactly this candidate
was installed locally (inside ignored `target/`), not configured globally:

```sh
CARGO_HOME=target/tooling/cargo-home cargo install git-sprout \
  --version 0.1.4 --locked --root target/tooling/git-sprout
```

Run this representation from the primary root; the equivalent absolute command
is used by automation. The helper first checks that root's tool, then an existing
`git-sprout` on `PATH`. It never fetches registry/game assets or accesses private
server credentials. Tool/version pinning does not claim full review of upstream.

## Measured verification

The successful explicitly named test `D2Rust-reflink-check-3` was created with
the helper at full HEAD `27081947`, with no previous directory or branch being
rewritten, and seed skipped only the separate tool cache. It reported
`clone_backend=apfs`, `cloned=201`, `cloned_directories=9`, `fell_back=false`,
and a real selected main checkout.

Observed results in this trial:

| Evidence | Observed value | Meaning |
| --- | ---: | --- |
| Source target `du -sh` | 32 GiB | Apparent per-path disk accounting, not exclusive block ownership. |
| Seeded target `du -sh` | 36 GiB | Additional metadata/clone accounting; **not** proof of another 36 GiB used. |
| Whole-volume free-block delta during create/seed | 16,424 KiB consumed | Allocation evidence including other possible host writes, not an exact per-directory clone-cost oracle. |
| `cargo check -p d2s-model --locked` in new worktree | 1.77 s | One successful build with its own seeded target, not whole-project/platform acceptance. |

`du` can count per-path allocated extents even where those extents are shared
by APFS cloning; it must not be mislabeled an exclusive-byte report. Use
`df -k` before/after a trial for host-wide allocation evidence and explicitly
state its attribution limitation. Do not infer whole-engine replay or game
correctness from size or build-cache reuse alone.

The helper prints its exact tool and seed commands. Temporary unit probes
covered editable clones, strict directory seeding, source preservation,
internal-link rebasing and an external-link rejection. Experiments retain any
problematic tree for diagnosis instead of silently deleting it. Failed probes
and their explicit listings matter; passing syntax alone is not acceptance.

## Repair and migration boundaries

Before any removal, list the exact worktree. The user authorized removing the
named throwaway test tree after measurement, not prior/foreign worktrees, and
not a test branch without a separate branch-listing/confirmation. New-tree
failures print the saved tree and branch for inspection; they do not erase it.

For all pre-existing caches, merely list paths and `du -sh` sizes. Do not
rewrite full existing targets, alter dirty/unmerged work, or replace active
worker trees. Migration via remove-and-recreate requires separate confirmation
and preservation of local imports/proof artifacts. This storage change is not
an authorization to deploy a bundle or introduce a server/Workers component.
