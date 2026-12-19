#!/usr/bin/env node
// Menulis ui/src/version.ts dari versi biner, yaitu versi workspace di
// Cargo.toml akar.
//
// Satu sumber kebenaran: nomor versi yang ditampilkan About harus versi build
// itu sendiri. Dulu UI membaca ui/package.json, sumber kedua yang selalu
// tertinggal satu langkah dari Cargo.toml, dan About sempat menampilkan 0.1.13
// pada bundel sesudah v0.1.14. Uji di crates/larasan-core
// (versi_about_sama_dengan_versi_biner) merah kalau salah satunya menyimpang.
import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const akarUi = join(here, "..");
const akarRepo = join(akarUi, "..");

const cargo = readFileSync(join(akarRepo, "Cargo.toml"), "utf8");
const versi = (() => {
  const dalamWorkspace = cargo.match(/\[workspace\.package\]([\s\S]*?)(\n\[|$)/);
  const bagian = dalamWorkspace ? dalamWorkspace[1] : cargo;
  const cocok = bagian.match(/^version\s*=\s*"([^"]+)"/m);
  if (!cocok) {
    throw new Error("versi tidak ditemukan di Cargo.toml akar");
  }
  return cocok[1];
})();

const target = join(akarUi, "src", "version.ts");
const isi = `// Dibuat otomatis oleh scripts/write-version.mjs dari versi di Cargo.toml akar.
// Jangan diedit tangan: versi aplikasi hanya punya satu sumber, yaitu Cargo.toml.
export const VERSION = "${versi}";
`;
let lama = "";
try {
  lama = readFileSync(target, "utf8");
} catch {
  lama = "";
}
if (lama !== isi) {
  writeFileSync(target, isi);
  console.log(`src/version.ts ditulis untuk versi ${versi}`);
}
