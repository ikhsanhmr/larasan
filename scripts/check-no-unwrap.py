#!/usr/bin/env python3
"""Gagal kalau kode produksi memakai unwrap(), expect(), atau panic!.

Modul tes (`#[cfg(test)]`) dilewati, karena di tes panik adalah cara yang wajar
untuk melaporkan kegagalan.

Batas modul tes dicari dengan menghitung kurung kurawal, dan kurung kurawal di
dalam string atau komentar tidak boleh ikut dihitung: `assert!(x.contains("}"))`
pernah membuat skrip ini berhenti terlalu awal, lalu sisa modul tes dilaporkan
sebagai kode produksi.
"""

import re
import sys
from pathlib import Path

ROOTS = [Path("crates/larasan-core/src"), Path("src-tauri/src")]
PATTERN = re.compile(r"\.unwrap\(\)|\.expect\(|panic!\(")


def mask(potongan: str) -> str:
    """Spasi sepanjang potongan, tetapi baris baru dipertahankan.

    Jumlah baris harus tetap sama dengan aslinya, kalau tidak penomoran baris
    dan pencarian batas modul tes ikut bergeser.
    """
    return "".join("\n" if huruf == "\n" else " " for huruf in potongan)


def code_only(text: str) -> str:
    """Teks dengan string, karakter, dan komentar diganti spasi.

    Panjangnya sama dengan aslinya supaya posisi baris tetap bisa dipakai.
    """
    hasil = []
    index = 0
    panjang = len(text)
    while index < panjang:
        huruf = text[index]
        sisa = text[index:]
        # Komentar baris.
        if sisa.startswith("//"):
            akhir = text.find("\n", index)
            akhir = panjang if akhir < 0 else akhir
            hasil.append(mask(text[index:akhir]))
            index = akhir
            continue
        # Komentar blok (boleh bersarang di Rust, tetapi satu tingkat cukup
        # untuk berkas di repo ini; kedalaman tetap dihitung).
        if sisa.startswith("/*"):
            kedalaman = 1
            mulai = index
            index += 2
            while index < panjang and kedalaman > 0:
                if text.startswith("/*", index):
                    kedalaman += 1
                    index += 2
                elif text.startswith("*/", index):
                    kedalaman -= 1
                    index += 2
                else:
                    index += 1
            hasil.append(mask(text[mulai:index]))
            continue
        # String mentah: r"..." atau r#"..."#.
        mentah = re.match(r'r(#*)"', sisa)
        if mentah:
            pagar = mentah.group(1)
            penutup = '"' + pagar
            akhir = text.find(penutup, index + mentah.end())
            akhir = panjang if akhir < 0 else akhir + len(penutup)
            hasil.append(mask(text[index:akhir]))
            index = akhir
            continue
        # String biasa, termasuk byte string b"...".
        if huruf == '"':
            mulai = index
            index += 1
            while index < panjang:
                if text[index] == "\\":
                    index += 2
                    continue
                if text[index] == '"':
                    index += 1
                    break
                index += 1
            hasil.append(mask(text[mulai:index]))
            continue
        # Karakter literal: '}', '\n', 'a'. Petik tunggal juga dipakai untuk
        # lifetime ('a), jadi hanya dianggap literal kalau ada penutup dekat.
        if huruf == "'":
            literal = re.match(r"'(\\.[^']*|[^'\\])'", sisa)
            if literal:
                hasil.append(" " * literal.end())
                index += literal.end()
                continue
        hasil.append(huruf)
        index += 1
    return "".join(hasil)


def strip_test_modules(text: str) -> str:
    """Buang setiap modul `#[cfg(test)]` dari teks, pakai salinan aslinya."""
    baris = text.splitlines()
    kode = code_only(text).splitlines()
    keluaran = []
    index = 0
    while index < len(baris):
        if baris[index].strip().startswith("#[cfg(test)]"):
            kedalaman = 0
            mulai = False
            while index < len(baris):
                potong = kode[index] if index < len(kode) else baris[index]
                kedalaman += potong.count("{") - potong.count("}")
                if "{" in potong:
                    mulai = True
                index += 1
                if mulai and kedalaman <= 0:
                    break
            continue
        keluaran.append(baris[index])
        index += 1
    return "\n".join(keluaran)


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
