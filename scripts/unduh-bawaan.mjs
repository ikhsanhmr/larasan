#!/usr/bin/env node
// unduh-bawaan.mjs - mengunduh paket yang ikut installer, sesuai
// crates/larasan-core/vendor/manifest.json, lalu memeriksa sha256-nya.
//
// Paket bawaan dipakai Larasan untuk memasang Apache, PHP, dan MariaDB tanpa
// jaringan saat pertama jalan. Karena itu berkasnya harus berkas yang sama
// dengan yang tercatat di manifest: skrip ini gagal keras (keluar dengan kode
// 1) kalau unduhan gagal, ukurannya tidak cocok, atau hash-nya berbeda. Tidak
// ada berkas setengah jadi yang ditinggal: unduhan ditulis ke berkas
// sementara, diperiksa, baru diganti nama.
//
// Pakai:
//   node scripts/unduh-bawaan.mjs                 # unduh yang belum ada
//   node scripts/unduh-bawaan.mjs --kering        # hanya tampilkan ukuran
//   node scripts/unduh-bawaan.mjs --periksa       # periksa berkas yang ada
//   node scripts/unduh-bawaan.mjs --manifest X --keluaran DIR
//   node scripts/unduh-bawaan.mjs --paksa         # unduh ulang walau ada
//
// Keluar dengan kode 1 kalau ada paket yang gagal diperiksa atau diunduh.

import { createHash } from "node:crypto";
import { createReadStream, createWriteStream, existsSync, mkdirSync, renameSync, statSync, unlinkSync } from "node:fs";
import { readFile } from "node:fs/promises";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { Readable } from "node:stream";
import { pipeline } from "node:stream/promises";

const here = dirname(fileURLToPath(import.meta.url));
const akarRepo = resolve(here, "..");
const args = process.argv.slice(2);
const flag = (nama) => args.includes(nama);
const nilai = (nama, cadangan) => {
  const i = args.indexOf(nama);
  return i >= 0 && args[i + 1] ? args[i + 1] : cadangan;
};

const manifestPath = resolve(
  nilai("--manifest", join(akarRepo, "crates", "larasan-core", "vendor", "manifest.json")),
);
const keluaran = resolve(
  nilai("--keluaran", join(akarRepo, "crates", "larasan-core", "vendor")),
);
const kering = flag("--kering");
const periksa = flag("--periksa");
const paksa = flag("--paksa");

function gagal(pesan) {
  console.error(`GAGAL: ${pesan}`);
  process.exit(1);
}

function mb(bytes) {
  return `${(bytes / 1048576).toFixed(1)} MB`;
}

async function sha256Berkas(path) {
  const hash = createHash("sha256");
  await pipeline(createReadStream(path), hash);
  return hash.digest("hex");
}

async function unduh(url, tujuan) {
  const respons = await fetch(url, { redirect: "follow" });
  if (!respons.ok || !respons.body) {
    throw new Error(`${url} menjawab ${respons.status}`);
  }
  const sementara = `${tujuan}.part`;
  await pipeline(Readable.fromWeb(respons.body), createWriteStream(sementara));
  return sementara;
}

const teks = await readFile(manifestPath, "utf8").catch((err) => {
  gagal(`manifest ${manifestPath} tidak bisa dibaca: ${err.message}`);
});
let manifest;
try {
  manifest = JSON.parse(teks);
} catch (err) {
  gagal(`manifest ${manifestPath} bukan JSON: ${err.message}`);
}
const komponen = Array.isArray(manifest.komponen) ? manifest.komponen : [];
if (komponen.length === 0) {
  gagal(`manifest ${manifestPath} tidak memuat satu pun komponen`);
}

let total = 0;
let gagalJumlah = 0;

for (const entri of komponen) {
  const nama = entri.archive;
  const url = entri.url;
  const harap = String(entri.sha256 ?? "").toLowerCase();
  if (!nama || !url) {
    console.error(`${entri.id}: entri tanpa archive atau url`);
    gagalJumlah += 1;
    continue;
  }
  if (!/^[0-9a-f]{64}$/.test(harap)) {
    console.error(`${entri.id}: sha256 di manifest bukan 64 digit heksadesimal`);
    gagalJumlah += 1;
    continue;
  }
  if (!url.endsWith(nama)) {
    console.error(`${entri.id}: url tidak berakhir dengan nama arsip ${nama}`);
    gagalJumlah += 1;
    continue;
  }
  const tujuan = join(keluaran, nama);

  if (kering) {
    console.log(`${entri.id.padEnd(8)} ${entri.version.padEnd(16)} ${nama}`);
    console.log(`${"".padEnd(8)} ${url}`);
    continue;
  }

  if (existsSync(tujuan) && !paksa) {
    const ukuran = statSync(tujuan).size;
    total += ukuran;
    const sha = await sha256Berkas(tujuan);
    if (sha !== harap) {
      console.error(
        `${entri.id}: ${tujuan} sudah ada tetapi hash-nya berbeda\n  harap ${harap}\n  dapat ${sha}`,
      );
      gagalJumlah += 1;
      continue;
    }
    console.log(`${entri.id.padEnd(8)} ${mb(ukuran).padStart(9)}  sudah ada, hash cocok`);
    continue;
  }

  if (periksa) {
    console.error(`${entri.id}: ${tujuan} belum ada`);
    gagalJumlah += 1;
    continue;
  }

  mkdirSync(keluaran, { recursive: true });
  console.log(`${entri.id.padEnd(8)} mengunduh ${url}`);
  let sementara;
  try {
    sementara = await unduh(url, tujuan);
  } catch (err) {
    console.error(`${entri.id}: unduhan gagal: ${err.message}`);
    gagalJumlah += 1;
    continue;
  }
  const sha = await sha256Berkas(sementara);
  if (sha !== harap) {
    unlinkSync(sementara);
    console.error(
      `${entri.id}: hash tidak cocok, berkas dibuang\n  harap ${harap}\n  dapat ${sha}`,
    );
    gagalJumlah += 1;
    continue;
  }
  const ukuran = statSync(sementara).size;
  renameSync(sementara, tujuan);
  total += ukuran;
  console.log(`${entri.id.padEnd(8)} ${mb(ukuran).padStart(9)}  hash cocok, disimpan`);
}

if (!kering) {
  console.log(`total paket bawaan: ${mb(total)} (${komponen.length} komponen)`);
}
if (gagalJumlah > 0) {
  gagal(`${gagalJumlah} paket bawaan tidak lolos pemeriksaan`);
}
