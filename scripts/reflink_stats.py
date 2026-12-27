#!/usr/bin/env python3
"""Validate the git-sprout clone-stat document without interpreting its contents."""
import json
from pathlib import Path
import sys


def verify_stats(name, expected_backend, source_root):
    stats_file = Path(name)
    if not stats_file.is_file() or stats_file.is_symlink():
        raise OSError("missing or non-regular git-sprout stats")
    if stats_file.stat().st_size > 256_000:
        raise OSError("oversized git-sprout stats")
    text = stats_file.read_text(encoding="utf-8")
    records = [record.strip() for record in text.splitlines() if record.strip()]
    if len(records) != 1:
        raise OSError("expected exactly one git-sprout stats record")
    record = records[0]
    if record.startswith("sprout-stats:"):
        record = record[len("sprout-stats:"):].strip()
    data = json.loads(record)
    if not isinstance(data, dict):
        raise OSError("git-sprout stats are not an object")
    if data.get("fell_back") is not False:
        if data.get("fell_back") is True:
            raise OSError("git-sprout fell back to plain checkout; refusing that mode")
        raise OSError("git-sprout did not explicitly report fell_back=false")
    backend = data.get("clone_backend")
    if backend != expected_backend:
        raise OSError(f"unexpected git-sprout clone backend: {backend!r}")
    counts = []
    for field in ("cloned", "cloned_directories"):
        value = data.get(field)
        if type(value) is not int or value < 0:
            raise OSError(f"invalid {field} count in git-sprout stats")
        counts.append(value)
    if counts[0] <= 0:
        raise OSError("git-sprout reports zero shared-clone paths; refusing ordinary checkout")
    source = data.get("source")
    if not isinstance(source, str) or not source:
        raise OSError("missing git-sprout source path")
    if Path(source).resolve() != Path(source_root).resolve():
        raise OSError("git-sprout selected a different source checkout than requested")
    print(f"verified git-sprout: cloned={counts[0]} cloned_directories={counts[1]} backend={data['clone_backend']}")


if __name__ == "__main__":
    if len(sys.argv) != 5 or sys.argv[1] != "verify-stats":
        raise SystemExit("expected: verify-stats <stats.json|jsonl> <backend> <source>")
    verify_stats(sys.argv[2], sys.argv[3], sys.argv[4])
