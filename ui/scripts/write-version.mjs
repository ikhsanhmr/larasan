#!/usr/bin/env node
// Menulis ui/src/version.ts dari versi di ui/package.json.
//
// Versi aplikasi hanya punya satu sumber: package.json. Konstanta di UI dibuat
// dari situ saat build, bukan disalin tangan, supaya judul/prompt tidak pernah
// tertinggal satu rilis seperti 0.1.4 yang masih menulis 0.1.3.
import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const akar = join(here, "..");
const pkg = JSON.parse(readFileSync(join(akar, "package.json"), "utf8"));
const target = join(akar, "src", "version.ts");
const isi = `// Dibuat otomatis oleh scripts/write-version.mjs dari package.json.
// Jangan diedit tangan: ubah versi di ui/package.json.
export const VERSION = "${pkg.version}";
`;
let lama = "";
try {
  lama = readFileSync(target, "utf8");
} catch {
  lama = "";
}
if (lama !== isi) {
  writeFileSync(target, isi);
  console.log(`src/version.ts ditulis untuk versi ${pkg.version}`);
}
