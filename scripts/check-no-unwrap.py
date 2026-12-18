#!/usr/bin/env python3
"""Gagal kalau kode produksi memakai unwrap(), expect(), atau panic!.

Modul tes (`#[cfg(test)]`) dilewati, karena di tes panik adalah cara yang wajar
untuk melaporkan kegagalan.

Catatan: penentu batas modul tes menghitung kurung kurawal pada kode saja.
Isi literal string/char dan komentar dibuang lebih dulu, supaya `'}'` atau `"{"`
di dalam tes tidak membuat batas modul terpotong (itu pernah membuat tes
dianggap kode produksi).
"""

import re
import sys
from pathlib import Path

ROOTS = [Path("crates/larasan-core/src"), Path("src-tauri/src")]
PATTERN = re.compile(r"\.unwrap\(\)|\.expect\(|panic!\(")

# Literal string/char, supaya kurung di dalamnya tidak ikut dihitung.
LITERAL = re.compile(r'"(?:\\.|[^"\\])*"|\'(?:\\.|[^\'\\])*\'')
COMMENT = re.compile(r"//.*$")


def code_only(line: str) -> str:
    """Bagian baris yang bukan komentar dan bukan isi literal."""
    return LITERAL.sub('""', COMMENT.sub("", line))


def strip_test_modules(lines: list[str]) -> list[tuple[int, str]]:
    """Buang modul `#[cfg(test)]`, kembalikan (nomor_baris_asli, isi)."""
    output: list[tuple[int, str]] = []
    index = 0
    total = len(lines)
    while index < total:
        line = lines[index]
        if line.strip().startswith("#[cfg(test)]"):
            depth = 0
            started = False
            while index < total:
                current = lines[index]
                kode = code_only(current)
                depth += kode.count("{") - kode.count("}")
                if "{" in kode:
                    started = True
                index += 1
                if started and depth <= 0:
                    break
            continue
        output.append((index + 1, line))
        index += 1
    return output


def main() -> int:
    problems = []
    for root in ROOTS:
        for path in sorted(root.rglob("*.rs")):
            lines = path.read_text(encoding="utf-8").splitlines()
            for number, line in strip_test_modules(lines):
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
