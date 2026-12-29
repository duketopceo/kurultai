#!/usr/bin/env python3
"""Run the Blood core binary against golden fixtures and compare to Python reference."""
from __future__ import annotations

import json
import math
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
BIN = ROOT / "kurultai-core"
FIXTURES = ROOT / "fixtures"


def close(a: float, b: float) -> bool:
    if math.isnan(a) or math.isnan(b):
        return False
    return abs(a - b) <= max(1e-12, 1e-12 * abs(a), 1e-12 * abs(b))


def diff(path: str, expected, actual) -> list[str]:
    if isinstance(expected, dict):
        if not isinstance(actual, dict):
            return [f"{path}: expected object, got {type(actual).__name__}"]
        errs = []
        if expected.get("ok") is False and actual.get("ok") is False:
            ee, ae = expected.get("error"), actual.get("error")
            if isinstance(ee, str) or isinstance(ae, str):
                if ee != ae:
                    errs.append(f"{path}.error: expected {ee!r}, got {ae!r}")
                return errs
            ec = (ee or {}).get("code")
            ac = (ae or {}).get("code")
            if ec != ac:
                errs.append(f"{path}.error.code: expected {ec!r}, got {ac!r}")
            return errs
        ek, ak = set(expected), set(actual)
        if ek != ak:
            errs.append(f"{path}: keys differ expected-only={sorted(ek-ak)} actual-only={sorted(ak-ek)}")
        for k in sorted(ek & ak):
            errs.extend(diff(f"{path}.{k}", expected[k], actual[k]))
        return errs
    if isinstance(expected, list):
        if not isinstance(actual, list):
            return [f"{path}: expected list, got {type(actual).__name__}"]
        if len(expected) != len(actual):
            return [f"{path}: len expected {len(expected)}, got {len(actual)}"]
        errs = []
        for i, (e, a) in enumerate(zip(expected, actual)):
            errs.extend(diff(f"{path}[{i}]", e, a))
        return errs
    if isinstance(expected, bool) or expected is None:
        return [] if expected is actual else [f"{path}: expected {expected!r}, got {actual!r}"]
    if isinstance(expected, (int, float)) and not isinstance(expected, bool):
        if not isinstance(actual, (int, float)) or isinstance(actual, bool):
            return [f"{path}: expected number {expected!r}, got {actual!r}"]
        if isinstance(expected, int) and isinstance(actual, int):
            return [] if expected == actual else [f"{path}: expected {expected}, got {actual}"]
        return [] if close(float(expected), float(actual)) else [f"{path}: expected {expected!r}, got {actual!r}"]
    return [] if expected == actual else [f"{path}: expected {expected!r}, got {actual!r}"]


def main() -> int:
    if not BIN.exists():
        print(f"missing binary: {BIN}", file=sys.stderr)
        return 2
    inputs = sorted(FIXTURES.glob("*.input.json")) + sorted(FIXTURES.glob("*.input.txt"))
    passed = 0
    failed = 0
    for inp in inputs:
        name = inp.name.replace(".input.json", "").replace(".input.txt", "")
        exp_path = FIXTURES / f"{name}.expected.json"
        expected = json.loads(exp_path.read_text(encoding="utf-8"))
        proc = subprocess.run([str(BIN), str(inp)], capture_output=True, text=True)
        if expected.get("__error__"):
            ok = proc.returncode != 0 and proc.stdout.strip() == ""
            if ok:
                print(f"PASS {name}")
                passed += 1
            else:
                print(f"FAIL {name}: expected nonzero exit with empty stdout, rc={proc.returncode} stdout={proc.stdout!r} stderr={proc.stderr!r}")
                failed += 1
            continue
        if proc.returncode != 0:
            print(f"FAIL {name}: rc={proc.returncode} stderr={proc.stderr.strip()}")
            failed += 1
            continue
        try:
            actual = json.loads(proc.stdout)
        except json.JSONDecodeError as exc:
            print(f"FAIL {name}: invalid JSON stdout: {exc}: {proc.stdout!r}")
            failed += 1
            continue
        errs = diff("$", expected, actual)
        if errs:
            print(f"FAIL {name}:")
            for e in errs[:12]:
                print("  " + e)
            if len(errs) > 12:
                print(f"  ... {len(errs)-12} more")
            failed += 1
        else:
            print(f"PASS {name}")
            passed += 1
    print(f"parity: {passed}/{len(inputs)}")
    return 0 if failed == 0 else 1


if __name__ == "__main__":
    raise SystemExit(main())
