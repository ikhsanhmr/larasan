#!/usr/bin/env node
// Gagal kalau versi aplikasi tidak sama di semua tempat.
//
// Versi 0.1.4 sempat terbit dengan UI yang masih menulis 0.1.3 dan lockfile
// yang tertinggal satu rilis. Pemeriksaan ini menutup celah itu: satu angka
// yang berbeda berarti rilisnya salah.
import { readFileSync } from "node:fs";
import { join } from "node:path";

const akar = process.cwd();
const baca = (jalur) => readFileSync(join(akar, jalur), "utf8");
const json = (jalur) => JSON.parse(baca(jalur));

const sumber = [];
const catat = (nama, versi) => sumber.push({ nama, versi });

const workspace = baca("Cargo.toml").match(/\[workspace\.package\][\s\S]*?version\s*=\s*"([^"]+)"/);
catat("Cargo.toml (workspace.package)", workspace ? workspace[1] : "(tidak ditemukan)");

const tauriToml = baca("src-tauri/Cargo.toml").match(/^version\s*=\s*"([^"]+)"/m);
catat("src-tauri/Cargo.toml", tauriToml ? tauriToml[1] : "(tidak ditemukan)");

catat("src-tauri/tauri.conf.json", json("src-tauri/tauri.conf.json").version);
catat("ui/package.json", json("ui/package.json").version);

const lock = json("ui/package-lock.json");
catat("ui/package-lock.json", lock.version);
catat("ui/package-lock.json (packages[\"\"])", lock.packages?.[""]?.version ?? "(tidak ada)");

const uiVersion = baca("ui/src/version.ts").match(/VERSION\s*=\s*"([^"]+)"/);
catat("ui/src/version.ts", uiVersion ? uiVersion[1] : "(tidak ditemukan)");

const coreLock = baca("Cargo.lock").match(/name = "larasan-core"\nversion = "([^"]+)"/);
catat("Cargo.lock (larasan-core)", coreLock ? coreLock[1] : "(tidak ditemukan)");

const appLock = baca("src-tauri/Cargo.lock").match(/name = "larasan"\nversion = "([^"]+)"/);
catat("src-tauri/Cargo.lock (larasan)", appLock ? appLock[1] : "(tidak ditemukan)");
const appCoreLock = baca("src-tauri/Cargo.lock").match(/name = "larasan-core"\nversion = "([^"]+)"/);
catat("src-tauri/Cargo.lock (larasan-core)", appCoreLock ? appCoreLock[1] : "(tidak ditemukan)");

let gagal = false;
for (const { nama, versi } of sumber) {
  const cocok = versi === sumber[0].versi;
  console.log(`${cocok ? "OK  " : "BEDA"} ${nama}: ${versi}`);
  if (!cocok) {
    gagal = true;
  }
}
if (gagal) {
  console.error(`\nVersi aplikasi harus sama di semua tempat. Acuan: ${sumber[0].nama} = ${sumber[0].versi}`);
  process.exit(1);
}
console.log(`\nSemua versi sama: ${sumber[0].versi}`);
