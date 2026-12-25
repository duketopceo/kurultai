#!/usr/bin/env python3
"""Compare Blood slice printer output to the Rust oracle."""

from __future__ import annotations

import math
import sys
from pathlib import Path


def parse_lines(text: str) -> dict[str, str]:
    rows: dict[str, str] = {}
    for raw in text.splitlines():
        if not raw or "=" not in raw:
            continue
        key, value = raw.split("=", 1)
        rows[key] = value
    return rows


def values_match(left: str, right: str) -> bool:
    if left == right:
        return True
    try:
        a = float(left)
        b = float(right)
    except ValueError:
        return False
    if math.isnan(a) and math.isnan(b):
        return True
    return abs(a - b) <= 1e-12


def main() -> int:
    if len(sys.argv) != 3:
        print("usage: compare.py RUST.txt BLOOD.txt", file=sys.stderr)
        return 2
    rust = parse_lines(Path(sys.argv[1]).read_text(encoding="utf-8"))
    blood = parse_lines(Path(sys.argv[2]).read_text(encoding="utf-8"))
    keys = sorted(set(rust) | set(blood))
    mismatches = 0
    missing = 0
    for key in keys:
        if key not in rust:
            print(f"MISSING rust {key}={blood[key]}")
            missing += 1
            continue
        if key not in blood:
            print(f"MISSING blood {key}={rust[key]}")
            missing += 1
            continue
        if not values_match(rust[key], blood[key]):
            print(f"DIFF {key}: rust={rust[key]!r} blood={blood[key]!r}")
            mismatches += 1
    print(
        f"compared={len(keys)} mismatches={mismatches} missing={missing}"
    )
    return 1 if mismatches or missing else 0


if __name__ == "__main__":
    sys.exit(main())
