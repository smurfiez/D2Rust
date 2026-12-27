#!/usr/bin/env python3
"""Strict APFS cloning for newly created worktrees; never modifies the source."""
import ctypes
import os
from pathlib import Path
import shutil
import sys

# The public clonefile(2) syscall succeeds only for a real clone (unlike cp -c,
# which can fall back to copyfile). flags=0 also supports directories.
if sys.platform == "darwin":
    _raw_clone = ctypes.CFUNCTYPE(
        ctypes.c_int, ctypes.c_char_p, ctypes.c_char_p, ctypes.c_uint32,
        use_errno=True,
    )(("clonefile", ctypes.CDLL("libSystem.B.dylib")))
    _raw_clone.argtypes = [ctypes.c_char_p, ctypes.c_char_p, ctypes.c_uint32]
    _raw_clone.restype = ctypes.c_int
else:
    _raw_clone = None


def clone(source, destination):
    if _raw_clone is None:
        raise OSError("strict clonefile is available only on APFS")
    if _raw_clone(os.fsencode(source), os.fsencode(destination), 0) != 0:
        error = ctypes.get_errno()
        raise OSError(error, os.strerror(error))


def probe(source_text, destination_text):
    source = Path(source_text)
    destination = Path(destination_text)
    original = source.read_bytes()
    if len(original) > 2_000_000:
        raise OSError("probe source is unexpectedly large")
    clone(source, destination)
    if source.read_bytes() != original or destination.read_bytes() != original:
        raise OSError("initial source/clone content mismatch")
    if source.stat().st_ino == destination.stat().st_ino:
        raise OSError("hardlink rather than clone")
    # Change only the new clone, never the existing target. Compare its entire
    # content with the retained original and check the source is unchanged.
    with destination.open("ab") as output:
        output.write(b"D2Rust clone mutation\n")
    if destination.read_bytes() == original:
        raise OSError("clone did not accept independent writes")
    if source.read_bytes() != original:
        raise OSError("clone attempt modified the source")
    print("strict APFS clone and edit-independence: verified")


def inspect_links(source):
    """Reject any retained symlink leaving the warm target (tooling is separate)."""
    failures = []
    retained = []
    tooling = source / "tooling"
    if tooling.is_symlink():
        raise OSError("tooling itself must be a real directory under the warm target")
    for directory, folders, files in os.walk(source, followlinks=False, onerror=failures.append):
        for name in folders + files:
            path = Path(directory, name)
            if not path.is_symlink():
                continue
            relative = path.relative_to(source)
            if relative.parts and relative.parts[0] == "tooling":
                continue
            resolved = path.resolve(strict=True)
            try:
                inner = resolved.relative_to(source)
            except ValueError as error:
                raise OSError(f"symlink leaves warm cache: {relative}") from error
            if inner.parts and inner.parts[0] == "tooling":
                raise OSError(f"retained symlink points into tool cache: {relative}")
            retained.append(relative)
    if failures:
        raise failures[0]
    return retained


def inspect(source_text):
    source = Path(source_text).resolve(strict=True)
    if not source.is_dir():
        raise OSError("warm target is not a directory")
    retained = inspect_links(source)
    print(f"warm-cache links checked; safely rebased in clone: {len(retained)}")


def fix_links(source_text, destination_text):
    # This operates only on the separate newly seeded target, never the source.
    source = Path(source_text).resolve(strict=True)
    destination = Path(destination_text).resolve(strict=True)
    if destination == source or source in destination.parents:
        raise OSError("refusing to postprocess a target in place or within its source")
    retained = inspect_links(source)
    tooling = destination / "tooling"
    if tooling.is_symlink():
        raise OSError("cloned tooling unexpectedly is a symlink; refusing removal")
    if tooling.exists():
        if not tooling.is_dir():
            raise OSError("cloned tooling is not a directory")
        shutil.rmtree(tooling)
    for relative in retained:
        path = destination / relative
        if not path.is_symlink():
            raise OSError("cloned link kind changed unexpectedly")
        inner = (source / relative).resolve(strict=True).relative_to(source)
        # Both ends are beneath destination, so the new link cannot escape it.
        link_target = os.path.relpath(destination / inner, path.parent)
        path.unlink()
        path.symlink_to(link_target)
    for relative in retained:
        (destination / relative).resolve(strict=True).relative_to(destination)


def seed(source_text, destination_text):
    source = Path(source_text).resolve(strict=True)
    destination = Path(destination_text)
    if not source.is_dir() or destination.exists() or destination.is_symlink():
        raise OSError("seed requires a real warm source and a new destination")
    if destination.name != "target" or not destination.parent.is_dir():
        raise OSError("destination must be new-worktree/target")
    # inspect_links runs in the caller before worktree creation and again before
    # cloning. Reject an escaping link rather than silently retaining it.
    inspect_links(source)
    clone(source, destination)
    fix_links(source, destination)
    print("strict cloned target complete; separate host tooling cache not seeded")


if __name__ == "__main__":
    if len(sys.argv) not in (3, 4):
        raise SystemExit("usage: reflink_tree.py probe|seed|inspect|fix-links ...")
    if sys.argv[1] == "probe":
        probe(sys.argv[2], sys.argv[3])
    elif sys.argv[1] == "seed":
        seed(sys.argv[2], sys.argv[3])
    elif sys.argv[1] == "inspect":
        inspect(sys.argv[2])
    elif sys.argv[1] == "fix-links":
        fix_links(sys.argv[2], sys.argv[3])
    else:
        raise SystemExit("usage: reflink_tree.py probe|seed|inspect|fix-links <source> <destination>")
