// Penjaga template NSIS kustom.
//
// Template src-tauri/nsis/installer.nsi disalin dari tauri-bundler milik satu
// versi tauri-cli tertentu. Kalau tauri-cli naik tanpa template ikut disalin
// ulang, template bisa memanggil perintah yang tidak ada lagi di bundler baru,
// dan build installer baru ketahuan merah saat rilis. Skrip ini gagal keras
// pada keadaan itu.
//
// Dipanggil dari .github/workflows/build-windows.yml dan
// .github/workflows/build-installer-uji.yml.

import { readFileSync } from "node:fs";
import { join } from "node:path";

// Pasangan yang sudah dibuktikan: template disalin dari bundler versi ini,
// dipakai oleh cli versi itu. Menambah pasangan baru hanya setelah template
// benar-benar disalin ulang dari bundler yang bersangkutan.
const PASANGAN = {
  "2.13.1": "2.11.1",
};

const akar = process.cwd();
const gagal = [];

function baca(jalur) {
  try {
    return readFileSync(join(akar, jalur), "utf8");
  } catch (e) {
    gagal.push(`tidak bisa membaca ${jalur}: ${e.message}`);
    return "";
  }
}

const template = baca("src-tauri/nsis/installer.nsi");
const rilis = baca(".github/workflows/build-windows.yml");
const uji = baca(".github/workflows/build-installer-uji.yml");

const cliTemplate = template.match(/tauri-cli\s+([0-9]+\.[0-9]+\.[0-9]+)/);
const bundlerTemplate = template.match(/tauri-bundler\s+([0-9]+\.[0-9]+\.[0-9]+)/);

const cliRilis = rilis.match(/cargo install tauri-cli --version (\S+)/);
const cliUji = uji.match(/@tauri-apps\/cli@(\S+)/);

const versi = {
  "template menyebut tauri-cli": cliTemplate ? cliTemplate[1] : null,
  "template menyebut tauri-bundler": bundlerTemplate ? bundlerTemplate[1] : null,
  "build-windows.yml memin tauri-cli": cliRilis ? cliRilis[1] : null,
  "build-installer-uji.yml memakai tauri-cli": cliUji ? cliUji[1] : null,
};

for (const [nama, nilai] of Object.entries(versi)) {
  if (!nilai) gagal.push(`${nama}: tidak ditemukan`);
}

for (const [nama, nilai] of Object.entries(versi)) {
  if (nilai && !/^[0-9]+\.[0-9]+\.[0-9]+$/.test(nilai)) {
    gagal.push(`${nama}: "${nilai}" bukan versi persis (jangan pakai ^ atau ~)`);
  }
}

const dipakai = new Set(
  [versi["template menyebut tauri-cli"], versi["build-windows.yml memin tauri-cli"], versi["build-installer-uji.yml memakai tauri-cli"]].filter(Boolean),
);
if (dipakai.size > 1) {
  gagal.push(
    `versi tauri-cli tidak sama di ketiga tempat: ${[...dipakai].join(", ")}. ` +
      `Samakan pin di kedua workflow dan perbarui kepala template.`,
  );
}

const cli = versi["template menyebut tauri-cli"];
const bundler = versi["template menyebut tauri-bundler"];
if (cli && bundler && PASANGAN[cli] !== bundler) {
  gagal.push(
    `template disalin dari tauri-bundler ${bundler}, tetapi tauri-cli ${cli} ` +
      `dipasangkan dengan bundler ${PASANGAN[cli] ?? "(belum tercatat)"}. ` +
      `Salin ulang src-tauri/nsis/installer.nsi dari tauri-bundler ${PASANGAN[cli] ?? "versi yang benar"} ` +
      `lalu perbarui tabel PASANGAN di skrip ini.`,
  );
}

if (gagal.length) {
  console.error("Penjaga template NSIS gagal:");
  for (const g of gagal) console.error(`  - ${g}`);
  process.exit(1);
}

console.log(
  `Template NSIS cocok: tauri-cli ${cli} (dipin di kedua workflow), tauri-bundler ${bundler}.`,
);
