#!/usr/bin/env python3
"""Gagal kalau kode produksi memakai unwrap(), expect(), atau panic!.

Modul tes (`#[cfg(test)]`) dilewati, karena di tes panik adalah cara yang wajar
untuk melaporkan kegagalan.
"""

import re
import sys
from pathlib import Path

ROOTS = [Path("crates/larasan-core/src"), Path("src-tauri/src")]
PATTERN = re.compile(r"\.unwrap\(\)|\.expect\(|panic!\(")


def strip_test_modules(text: str) -> str:
    lines = text.splitlines()
    output = []
    index = 0
    while index < len(lines):
        line = lines[index]
        if line.strip().startswith("#[cfg(test)]"):
            depth = 0
            started = False
            while index < len(lines):
                current = lines[index]
                depth += current.count("{") - current.count("}")
                if "{" in current:
                    started = True
                index += 1
                if started and depth <= 0:
                    break
            continue
        output.append(line)
        index += 1
    return "\n".join(output)


def main() -> int:
    problems = []
    for root in ROOTS:
        for path in sorted(root.rglob("*.rs")):
            text = strip_test_modules(path.read_text(encoding="utf-8"))
            for number, line in enumerate(text.splitlines(), start=1):
                stripped = line.strip()
                if stripped.startswith("//"):
                    continue
                if PATTERN.search(line):
                    problems.append(f"{path}:{number}: {stripped}")
    if problems:
        print("Ditemukan pemakaian unwrap/expect/panic di kode produksi:")
        for item in problems:
            print("  " + item)
        return 1
    print("Bersih: tidak ada unwrap/expect/panic di kode produksi.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
