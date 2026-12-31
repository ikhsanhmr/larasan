#!/usr/bin/env node
// verify.js — jalankan UI hasil `npm run build` di Chromium headless dengan
// jembatan Tauri tiruan (mock-tauri.js) dan cetak hasil pemeriksaan.
//
// Pakai:  node ui/harness/verify.js
//         CHROME=/usr/bin/chromium node ui/harness/verify.js
//         CHROME_PATH="/Applications/Google Chrome.app/Contents/MacOS/Google Chrome" node ui/harness/verify.js
//         node ui/harness/verify.js --port 8899 --json
//
// Peramban dicari berurutan: --chrome, CHROME, CHROME_PATH, lalu lokasi baku
// per sistem operasi. Nama "google-chrome" saja tidak cukup: di Windows
// binernya chrome.exe di folder Program Files dan tidak ada di PATH, sehingga
// spawn gagal dengan ENOENT.
//
// Keluar dengan kode 1 bila ada pemeriksaan yang gagal. Butuh `npm run build`
// lebih dulu (dist/main.js, dist/bridge.js, dist/styles.css, dist/index.html).

import { spawn } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import { createServer } from "node:http";
import { execFileSync } from "node:child_process";
import { tmpdir } from "node:os";
import { writeFileSync } from "node:fs";
import { dirname, extname, join } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
// Versi aplikasi dibaca dari sumbernya (src/version.ts), bukan dikarang di
// mock: spanduk pembaruan di harness harus memperlihatkan nomor yang sama
// dengan aplikasi, bukan nomor karangan yang tidak pernah ada.
const APP_VERSION = (() => {
  const teks = readFileSync(join(here, "..", "src", "version.ts"), "utf8");
  const cocok = /VERSION\s*=\s*"([^"]+)"/.exec(teks);
  if (!cocok) {
    throw new Error("src/version.ts tidak memuat VERSION");
  }
  return cocok[1];
})();
const dist = join(here, "..", "dist");
const args = process.argv.slice(2);
const flag = (name, fallback) => {
  const index = args.indexOf(name);
  return index >= 0 && args[index + 1] ? args[index + 1] : fallback;
};
const asJson = args.includes("--json");
const port = Number(flag("--port", "8788"));
const chrome = resolveChrome();

// Mencari peramban yang bisa dijalankan. Yang pertama ditemukan dipakai.
function resolveChrome() {
  const dipilih = flag("--chrome", null);
  if (dipilih) {
    return dipilih;
  }
  const dariEnv = [process.env.CHROME, process.env.CHROME_PATH].filter(Boolean);
  for (const jalur of dariEnv) {
    if (existsSync(jalur)) {
      return jalur;
    }
    console.error(`Peramban dari environment tidak ditemukan: ${jalur}`);
  }

  const kandidat =
    process.platform === "win32"
      ? [
          join(process.env["ProgramFiles"] || "C:\\Program Files", "Google\\Chrome\\Application\\chrome.exe"),
          join(process.env["ProgramFiles(x86)"] || "C:\\Program Files (x86)", "Google\\Chrome\\Application\\chrome.exe"),
          join(process.env["LOCALAPPDATA"] || "", "Google\\Chrome\\Application\\chrome.exe"),
          join(process.env["ProgramFiles"] || "C:\\Program Files", "Microsoft\\Edge\\Application\\msedge.exe"),
        ]
      : process.platform === "darwin"
        ? ["/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"]
        : ["/usr/bin/google-chrome", "/usr/bin/chromium", "/usr/bin/chromium-browser", "/snap/bin/chromium"];

  for (const jalur of kandidat) {
    if (jalur && existsSync(jalur)) {
      return jalur;
    }
  }
  // Nama tanpa jalur: biarkan sistem mencari di PATH.
  for (const nama of ["google-chrome", "chromium", "chromium-browser", "chrome"]) {
    if (diPath(nama)) {
      return nama;
    }
  }
  console.error(
    `Peramban tidak ditemukan. Setel CHROME_PATH ke chrome.exe/chromium yang ada, atau jalankan dengan --chrome <jalur>. Dicoba: ${kandidat.join(", ")}`,
  );
  process.exit(2);
}

// Apakah sebuah nama program bisa ditemukan di PATH.
function diPath(nama) {
  const pemisah = process.platform === "win32" ? ";" : ":";
  const folder = (process.env.PATH || "").split(pemisah).filter(Boolean);
  const akhiran = process.platform === "win32" ? [".exe", ".cmd", ".bat", ""] : [""];
  for (const direktori of folder) {
    for (const ekstensi of akhiran) {
      if (existsSync(join(direktori, nama + ekstensi))) {
        return true;
      }
    }
  }
  return false;
}

for (const file of ["index.html", "main.js", "bridge.js", "styles.css"]) {
  if (!existsSync(join(dist, file))) {
    console.error(`dist/${file} tidak ada. Jalankan: npm run build`);
    process.exit(2);
  }
}

// Pemeriksaan dijalankan di dalam halaman aplikasi sendiri.
const checks = String.raw`
const results = [];
const flush = () => { const node = document.getElementById("out"); if (node) node.textContent = JSON.stringify(results); };
const ok = (name, pass, detail) => { results.push({ name, pass: !!pass, detail: detail === undefined ? "" : String(detail) }); flush(); };
const kanalWarna = (v) => { const s = v / 255; return s <= 0.03928 ? s / 12.92 : Math.pow((s + 0.055) / 1.055, 2.4); };
const warnaRgb = (teks) => { const m = /rgba?\(([^)]+)\)/.exec(teks); if (!m) return null; return m[1].split(",").map((n) => parseFloat(n)).slice(0, 3); };
const kontrasWarna = (a, b) => { const pa = warnaRgb(a); const pb = warnaRgb(b); if (!pa || !pb) return 0;
  const la = 0.2126 * kanalWarna(pa[0]) + 0.7152 * kanalWarna(pa[1]) + 0.0722 * kanalWarna(pa[2]);
  const lb = 0.2126 * kanalWarna(pb[0]) + 0.7152 * kanalWarna(pb[1]) + 0.0722 * kanalWarna(pb[2]);
  return (Math.max(la, lb) + 0.05) / (Math.min(la, lb) + 0.05); };
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
const click = (id) => document.getElementById(id).click();
const item = (label) => [...document.querySelectorAll("#menu .menu-item")].find((n) => n.querySelector(".label")?.textContent === label);
const type = (node, value) => { node.value = value; node.dispatchEvent(new Event("input", { bubbles: true })); };
const prefInput = (doc, label) => [...doc.querySelectorAll("#panel-body label")].find((node) => node.textContent.startsWith(label))?.querySelector("input") ?? null;
const openQuick = async (kind) => {
  click("menu-button");
  await wait(140);
  const quick = item("Quick app");
  quick.dispatchEvent(new MouseEvent("mouseenter", { bubbles: false }));
  await wait(80);
  item(kind).click();
  await wait(260);
};
// Menu bertingkat: arahkan kursor ke tiap label kecuali yang terakhir, lalu
// klik label terakhir. Dipakai untuk Tools > Profiles > <nama>.
const hoverLabel = (doc, label) => {
  const node = [...doc.querySelectorAll("#menu .menu-item")].find((n) => n.querySelector(".label")?.textContent === label);
  if (node) node.dispatchEvent(new MouseEvent("mouseenter", { bubbles: false }));
  return node;
};
const clickLabel = (doc, label) => {
  const node = [...doc.querySelectorAll("#menu .menu-item")].find((n) => n.querySelector(".label")?.textContent === label);
  if (node) node.click();
  return node;
};
const openPath = async (doc, labels) => {
  doc.body.click();
  await wait(90);
  doc.getElementById("menu-button").click();
  await wait(170);
  for (const label of labels.slice(0, -1)) {
    hoverLabel(doc, label);
    await wait(120);
  }
  clickLabel(doc, labels[labels.length - 1]);
  await wait(380);
};
(async () => {
  // Halaman yang dimuat di dalam iframe (untuk memeriksa keadaan lain) juga
  // menerima skrip ini; hanya jendela teratas yang menjalankan pemeriksaan.
  if (window.top !== window) {
    const node = document.getElementById("out");
    if (node) {
      node.textContent = "[]";
    }
    return;
  }
  await wait(1000);
  // Mode tangkapan layar: buka satu keadaan, lalu berhenti. Peramban mengambil
  // gambarnya sendiri sesudah anggaran waktu maya habis, jadi halaman harus
  // dibiarkan di keadaan yang ingin dilihat - bukan ditutup lagi.
  const shoot = new URLSearchParams(location.search).get("shoot");
  if (shoot === "proses" || shoot === "kartu" || shoot === "tunnel" || shoot === "preferensi" || shoot === "database" || shoot === "layanan" || shoot === "galat" || shoot === "catatan" || shoot === "jump" || shoot === "jump-bawah" || shoot === "php-ganti" || shoot === "database-atas") {
    if (shoot === "php-ganti") {
      // Sesudah mengganti versi PHP situs: kepala kartu dan select harus sama.
      const namaSitus = [...document.querySelectorAll("#site-list .site-name")]
        .find((node) => node.textContent.includes("laravel-app"));
      namaSitus?.click();
      await wait(900);
      const pilihPhp = document.querySelector("#panel-body .site-php-picker select");
      if (pilihPhp && pilihPhp.options.length > 1) {
        const lain = [...pilihPhp.options].map((o) => o.value).find((v) => v !== pilihPhp.value);
        pilihPhp.value = lain;
        pilihPhp.dispatchEvent(new Event("change", { bubbles: true }));
        await wait(700);
      }
      document.querySelector("#panel-body .site-php-picker")?.scrollIntoView({ block: "center" });
      await wait(400);
      document.getElementById("out").setAttribute("data-done", "1");
      return;
    }
    if (shoot === "jump-bawah") {
      // Sesudah memilih bagian paling bawah: judulnya harus benar-benar
      // berada di daerah pandang, bukan hanya tergulir sebagian.
      await openPath(document, ["Tools", "Preferences..."]);
      await wait(700);
      const pilih = document.querySelector("#panel-body select.settings-jump-select");
      if (pilih) {
        pilih.value = "PostgreSQL leftovers";
        pilih.dispatchEvent(new Event("change", { bubbles: true }));
      }
      await wait(500);
      document.getElementById("out").setAttribute("data-done", "1");
      return;
    }
    if (shoot === "jump") {
      // Daftar "Jump to" dibuka lebar (size=11) supaya kesebelas bagiannya
      // terlihat di tangkapan layar. Ini keadaan bantuan render: dropdown asli
      // digambar sistem, bukan halaman.
      await openPath(document, ["Tools", "Preferences..."]);
      await wait(700);
      const pilih = document.querySelector("#panel-body select.settings-jump-select");
      if (pilih) {
        pilih.size = 11;
        pilih.focus();
      }
      await wait(400);
      document.getElementById("out").setAttribute("data-done", "1");
      return;
    }
    if (shoot === "galat") {
      // Layar gagal buka apa adanya: tidak ada yang perlu diklik, halamannya
      // sudah menampilkan kartu galat sejak snapshot pertama.
      await wait(700);
      const keluaran = document.getElementById("out");
      keluaran.textContent = "[]";
      keluaran.setAttribute("data-done", "1");
      return;
    }
    if (shoot === "catatan") {
      // Kotak Notes dengan ketikan yang belum disimpan: satu-satunya cara
      // memperlihatkan keadaan "Unsaved changes" tanpa mengetik di jendela.
      const namaCatatan = [...document.querySelectorAll("#site-list .site-name")]
        .find((node) => node.textContent.includes("laravel-app"));
      namaCatatan?.click();
      await wait(900);
      const kotakCatatan = document.querySelector("#panel-body .site-notes");
      if (kotakCatatan) {
        kotakCatatan.value = "Client wants the staging copy on port 8081 before Friday.";
        kotakCatatan.dispatchEvent(new Event("input", { bubbles: true }));
        await wait(200);
        kotakCatatan.closest(".site-card")?.scrollIntoView({ block: "center" });
        await wait(300);
      }
      const keluaranCatatan = document.getElementById("out");
      keluaranCatatan.textContent = "[]";
      keluaranCatatan.setAttribute("data-done", "1");
      return;
    }
    if (shoot === "layanan") {
      // Daftar layanan apa adanya, tanpa membuka detail situs: chip port tiap
      // layanan (termasuk PostgreSQL) hanya terlihat di sini.
      const baris = [...document.querySelectorAll("#service-list .svc")]
        .find((node) => node.textContent.includes("PostgreSQL"));
      baris?.scrollIntoView({ block: "center" });
      await wait(400);
      const keluaran = document.getElementById("out");
      keluaran.textContent = "[]";
      keluaran.setAttribute("data-done", "1");
      return;
    }
    if (shoot === "preferensi") {
      await openPath(document, ["Tools", "Preferences..."]);
      await wait(600);
      const bagian = [...document.querySelectorAll("#panel-body .settings-section")]
        .find((node) => node.textContent?.includes("Keep backups")) ?? null;
      bagian?.scrollIntoView({ block: "center" });
      await wait(400);
      document.getElementById("out").setAttribute("data-done", "1");
      return;
    }
    if (shoot === "database") {
      await openPath(document, ["Tools", "Database..."]);
      await wait(600);
      const status = document.querySelector("#panel-body .backup-otomatis");
      status?.scrollIntoView({ block: "center" });
      await wait(300);
      document.getElementById("out").setAttribute("data-done", "1");
      return;
    }
    if (shoot === "database-atas") {
      // Keadaan yang sama tanpa digulir: blok tiap mesin dan tombol SQLsan-nya
      // harus terlihat sekaligus, bukan terpotong di atas daerah pandang.
      await openPath(document, ["Tools", "Database..."]);
      await wait(600);
      const badan = document.getElementById("panel-body");
      if (badan) {
        badan.scrollTop = 0;
      }
      await wait(300);
      document.getElementById("out").setAttribute("data-done", "1");
      return;
    }
    const nama = [...document.querySelectorAll("#site-list .site-name")]
      .find((node) => node.textContent.includes("laravel-app"));
    if (nama) {
      nama.click();
      await wait(900);
    }
    if (shoot === "proses") {
      const tombolLog = [...document.querySelectorAll("#panel-body .site-process .link-btn")]
        .find((b) => b.textContent === "Log");
      if (tombolLog) {
        tombolLog.click();
        await wait(700);
      }
    }
    // Bagian yang diperiksa digulir ke tengah, supaya gambarnya memperlihatkan
    // bagian itu utuh dan bukan terpotong di tepi area gulir.
    const target =
      shoot === "proses"
        ? document.querySelector("#panel-body .site-process-log:not(.hidden)")
        : document.querySelector("#panel-body .ngrok-site")?.closest(".site-card") ?? null;
    if (target) {
      target.scrollIntoView({ block: "center" });
      await wait(400);
    }
    const outNode = document.getElementById("out");
    outNode.textContent = "[]";
    outNode.setAttribute("data-done", "1");
    return;
  }
  // Pemicu backup otomatis: sekali saat aplikasi siap, bukan berkali-kali.
  // Tanpa pemeriksaan ini, pemicu yang tidak pernah jalan (atau jalan tiap
  // penyegaran) tidak akan ketahuan sampai pengguna melihatnya sendiri.
  const backupAwal = window.__CALLS__.filter((call) => call.cmd === "backup_otomatis");
  ok("backup otomatis dipanggil sekali saat aplikasi dibuka",
    backupAwal.length === 1,
    backupAwal.length + " panggilan");

  const toggle = document.querySelector(".toggle");
  const toggleRect = toggle.getBoundingClientRect();
  const rowRect = document.querySelector(".svc").getBoundingClientRect();
  ok("sakelar 34x18 muat di baris 28 px",
    Math.round(toggleRect.width) === 34 && Math.round(toggleRect.height) === 18 && Math.round(rowRect.height) === 28,
    Math.round(toggleRect.width) + "x" + Math.round(toggleRect.height) + " di baris " + Math.round(rowRect.height));

  // Quick App hanya menawarkan proyek kosong dan Laravel, tanpa kolom checksum.
  click("menu-button");
  await wait(160);
  const quickItem = [...document.querySelectorAll("#menu .menu-item")].find((node) => node.querySelector(".label")?.textContent === "Quick app");
  quickItem.dispatchEvent(new MouseEvent("mouseenter", { bubbles: false }));
  await wait(90);
  const offered = [...quickItem.querySelectorAll(".submenu .menu-item .label")].map((node) => node.textContent);
  ok("Quick app hanya menawarkan Blank project dan Laravel",
    offered.length === 2 && offered.includes("Blank project") && offered.includes("Laravel"), offered.join(", "));
  document.body.click();
  await wait(120);

  await openQuick("Laravel");
  const fields = [...document.querySelectorAll("#dialog-body input")];
  ok("dialog Quick App satu kolom nama tanpa checksum",
    fields.length === 1 && fields[0].name === "name" && !/checksum/i.test(document.getElementById("dialog-body").textContent),
    fields.map((f) => f.name).join(","));
  ok("dialog dibuka tanpa pesan galat merah",
    [...document.querySelectorAll("#dialog-body .field-error")].every((node) => node.textContent === ""),
    [...document.querySelectorAll("#dialog-body .field-error")].map((node) => node.textContent).join("|"));
  const run = document.getElementById("dialog-ok");
  type(fields[0], "demo-app");
  ok("Run aktif setelah nama diisi", !run.disabled);
  document.getElementById("dialog-form").requestSubmit();
  await wait(300);
  const created = window.__CALLS__.filter((c) => c.cmd === "quick_app").pop();
  ok("quick_app menerima kind dan nama saja",
    created && created.args.kind === "laravel" && created.args.name === "demo-app" && !("checksum" in created.args),
    JSON.stringify(created && created.args));
  ok("banner pesan sukses bertahan", document.getElementById("banner").textContent.includes("created at"), document.getElementById("banner").textContent.slice(0, 60));

  click("btn-preferences");
  await wait(320);
  const tld = document.querySelectorAll("#panel-body input")[0];
  const save = [...document.querySelectorAll("#panel-body .link-btn")].find((b) => b.textContent === "Save");
  type(tld, "co.uk");
  ok("TLD bertitik ditolak di kolomnya", save.disabled && tld.getAttribute("aria-invalid") === "true", tld.parentElement.querySelector(".field-error").textContent);
  type(tld, "local");
  ok("TLD tanpa titik diterima", !save.disabled);
  type(tld, "test");
  const savesBefore = window.__CALLS__.filter((c) => c.cmd === "save_settings").length;
  save.click();
  await wait(300);
  ok("Save tanpa perubahan tidak mengirim apa pun", window.__CALLS__.filter((c) => c.cmd === "save_settings").length === savesBefore);
  ok("Save nonaktif berupa tombol, bukan tautan", save.tagName === "BUTTON" && getComputedStyle(save).borderTopWidth !== "0px", save.tagName + " " + getComputedStyle(save).borderTopWidth);

  // Tombol pilih port: mati selama ada service menyala, dengan alasannya.
  const choosePorts = [...document.querySelectorAll("#panel-body .link-btn")].find((b) => b.textContent === "Choose other ports");
  const portsStatus = document.getElementById("ports-status");
  ok("Preferences punya tombol pilih port di dekat kolom port",
    !!choosePorts && choosePorts.closest(".ports-row") !== null &&
      !!prefInput(document, "Port HTTP") && !!prefInput(document, "Port MySQL"),
    choosePorts ? choosePorts.parentElement.className : "tidak ada tombol");
  ok("tombol pilih port mati saat service menyala",
    !!choosePorts && choosePorts.disabled === true && /Stop every service first \(Apache, PHP\)/.test(portsStatus.textContent),
    portsStatus.textContent);
  ok("alasan tombol mati juga ada di title",
    !!choosePorts && (choosePorts.title || "").includes("Stop Apache, PHP first"),
    choosePorts ? choosePorts.title : "");

  // Cari lewat labelnya, bukan urutan: kepala panel sekarang punya select
  // "Jump to" di urutan pertama.
  // Butir 7: satu kontrol "Jump to" berisi sebelas bagian, dan memilih satu
  // bagian menggulir daerah gulir Preferences ke judulnya.
  const pilihLompat = document.querySelector("#panel-body select.settings-jump-select");
  const isiLompat = pilihLompat ? [...pilihLompat.options].map((o) => o.textContent) : [];
  ok("Preferences: Jump to berisi sebelas bagian",
    isiLompat.length === 11 &&
      isiLompat[0] === "Hosts file" && isiLompat[10] === "PostgreSQL leftovers",
    isiLompat.join(" | "));

  const theme = [...document.querySelectorAll("#panel-body label")]
    .find((node) => node.textContent.startsWith("Theme"))
    ?.querySelector("select") ?? null;
  theme.value = "dark";
  theme.dispatchEvent(new Event("change", { bubbles: true }));
  await wait(400);
  const themeSave = window.__CALLS__.filter((c) => c.cmd === "save_settings").pop();
  ok("ganti tema mengirim pengaturan lengkap", themeSave && themeSave.args.settings.theme === "dark" && themeSave.args.settings.http_port === 80, JSON.stringify(themeSave && { http_port: themeSave.args.settings.http_port, theme: themeSave.args.settings.theme }));
  ok("tema gelap terpasang", document.documentElement.dataset.theme === "dark");

  // C24: isian berjenis sama memakai lebar yang sama. Dulu lebar isian datang
  // dari wadahnya, jadi Port HTTP 279 px dan Port PHP FastCGI 1147 px.
  const portLebar = [...document.querySelectorAll("#panel-body input[type=number]")]
    .map((node) => ({
      nama: node.closest(".field")?.textContent?.trim().split("\n")[0] ?? "",
      lebar: Math.round(node.getBoundingClientRect().width),
    }));
  ok("Preferences: semua isian angka sama lebar",
    portLebar.length >= 4 && portLebar.every((item) => item.lebar === portLebar[0].lebar),
    portLebar.map((item) => item.nama + " " + item.lebar + "px").join(", "));

  // Unduhan pembaruan otomatis: kotaknya ada di Preferences dan nilainya ikut
  // terkirim saat menyimpan.
  const autoLabel = [...document.querySelectorAll("#panel-body label")]
    .find((label) => label.textContent.includes("Download updates automatically"));
  const autoBox = autoLabel ? autoLabel.querySelector("input[type=checkbox]") : null;
  ok("Preferences: kotak Download updates automatically ada dan menyala",
    !!autoBox && autoBox.checked === true,
    autoBox ? ("checked=" + autoBox.checked) : "tidak ada kotak");
  ok("simpan mengirim auto_download_updates",
    !!themeSave && themeSave.args.settings.auto_download_updates === true,
    JSON.stringify(themeSave && { auto_download_updates: themeSave.args.settings.auto_download_updates }));
  if (autoBox) {
    autoBox.checked = false;
    autoBox.dispatchEvent(new Event("change", { bubbles: true }));
    await wait(50);
    const sebelum = window.__CALLS__.filter((c) => c.cmd === "save_settings").length;
    const simpan = [...document.querySelectorAll("#panel-body .link-btn")].find((b) => b.textContent === "Save");
    if (simpan) {
      simpan.click();
      await wait(300);
    }
    const sesudah = window.__CALLS__.filter((c) => c.cmd === "save_settings");
    ok("mematikan unduhan otomatis ikut tersimpan",
      sesudah.length > sebelum && sesudah[sesudah.length - 1].args.settings.auto_download_updates === false,
      JSON.stringify(sesudah.length > sebelum ? sesudah[sesudah.length - 1].args.settings.auto_download_updates : "tidak ada simpan"));
    autoBox.checked = true;
    autoBox.dispatchEvent(new Event("change", { bubbles: true }));
    await wait(50);
  }

  // Sisa PostgreSQL: tombol manual di Preferences memakai perintah yang sama
  // dengan pembersihan otomatis saat aplikasi dibuka.
  const sisa = [...document.querySelectorAll("#panel-body .link-btn")]
    .find((button) => button.textContent === "Remove PostgreSQL leftovers");
  ok("Preferences: tombol Bersihkan sisa PostgreSQL ada", !!sisa);
  if (sisa) {
    sisa.click();
    await wait(450);
    const sisaCall = window.__CALLS__.filter((c) => c.cmd === "clean_postgres_remnants").pop();
    const sisaStatus = [...document.querySelectorAll("#panel-body .setup-state")]
      .map((node) => node.textContent).join(" | ");
    ok("Preferences: pembersihan memanggil clean_postgres_remnants dan hasilnya tampil",
      !!sisaCall && sisaStatus.includes("PostgreSQL leftovers removed"), sisaStatus);
    const sisaBanner = document.getElementById("banner").textContent;
    ok("Preferences: banner menyebut sisa PostgreSQL dihapus",
      sisaBanner.includes("PostgreSQL leftovers removed"), sisaBanner);
  }
  document.getElementById("panel-close").click();
  await wait(150);


  document.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: 1000, clientY: 690 }));
  await wait(200);
  const menu = document.getElementById("menu");
  const menuRect = menu.getBoundingClientRect();
  ok("menu klik kanan dijepit ke jendela",
    !menu.classList.contains("hidden") && menuRect.right <= window.innerWidth - 7 && menuRect.bottom <= window.innerHeight - 7,
    [menuRect.left, menuRect.top, menuRect.right, menuRect.bottom].map(Math.round).join(","));
  ok("menu punya role dan item bisa difokus",
    menu.getAttribute("role") === "menu" && menu.querySelector(".menu-item").getAttribute("tabindex") === "-1",
    menu.getAttribute("role") + "/" + menu.querySelector(".menu-item").getAttribute("tabindex"));
  document.body.click();
  await wait(120);

  const php = item("PHP");
  click("menu-button");
  await wait(140);
  item("Log").click();
  await wait(500);
  const panelRect = document.getElementById("panel").getBoundingClientRect();
  const bannerRect = document.getElementById("banner").getBoundingClientRect();
  ok("panel tidak menutupi banner", Math.max(0, panelRect.bottom - bannerRect.top) === 0,
    "panel bottom " + Math.round(panelRect.bottom) + ", banner top " + Math.round(bannerRect.top));
  const pre = document.querySelector("#panel-body pre");
  ok("teks log memakai warna terang di tema gelap", getComputedStyle(pre).color !== "rgb(0, 0, 0)", getComputedStyle(pre).color);
  ok("panel log punya tombol Refresh", [...document.querySelectorAll("#panel-body .link-btn")].some((b) => b.textContent === "Refresh"));


  // Banner Sync sites untuk setiap bentuk SyncReport.
  const frame = async (query) => {
    const frameNode = document.createElement("iframe");
    frameNode.width = 1024;
    frameNode.height = 700;
    frameNode.src = location.pathname + "?" + query;
    document.body.appendChild(frameNode);
    await new Promise((resolve) => { frameNode.onload = resolve; });
    await wait(950);
    return frameNode;
  };
  // Cacat layar 0.1.15: folder versi ada di disk tetapi berkas programnya
  // tidak. Keadaan ini bukan "Installed" dan bukan "not installed": panduan,
  // panel, dan bilah status harus menyebut hal yang sama.
  const hilangFrame = await frame("programhilang=1");
  const hilangTeks = hilangFrame.contentWindow.document.body.textContent;
  ok(
    "komponen: folder versi tanpa program disebut apa adanya",
    hilangTeks.includes("is on disk, but its program was not found") &&
      hilangTeks.includes("bin/httpd.exe was not found in that folder") &&
      !hilangTeks.includes("Installed: Apache") &&
      !hilangTeks.includes("PHP is not installed") &&
      !hilangTeks.includes("MariaDB is not installed"),
    [
      hilangTeks.includes("is on disk, but its program was not found") ? "panduan benar" : "panduan tidak menyebut",
      hilangTeks.includes("bin/httpd.exe was not found in that folder") ? "bilah status benar" : "bilah status tidak menyebut",
      hilangTeks.includes("Installed: Apache") ? "masih ada Installed: Apache" : "",
      hilangTeks.includes("PHP is not installed") ? "masih ada PHP is not installed" : "",
      hilangTeks.includes("MariaDB is not installed") ? "masih ada MariaDB is not installed" : "",
    ].filter(Boolean).join(" / "),
  );
  hilangFrame.remove();

  const syncBanner = async (query) => {
    const frameNode = await frame(query);
    const doc = frameNode.contentWindow.document;
    const button = doc.getElementById("btn-sync");
    button.click();
    await wait(450);
    const node = doc.getElementById("banner");
    const result = { text: node.textContent, title: node.title, kind: node.className };
    frameNode.remove();
    return result;
  };

  // C1 dan C2: penanda baris terpotong harus terlihat di penampil log, dan
  // berkas biner harus ditolak dengan pesan yang bisa dibaca.
  {
    const f = await frame("logcut=1");
    const d = f.contentWindow.document;
    d.getElementById("menu-button").click();
    await wait(200);
    const logItem = [...d.querySelectorAll("#menu .menu-item")]
      .find((node) => node.textContent === "Log");
    if (logItem) {
      logItem.click();
      await wait(500);
    }
    const potong = [...d.querySelectorAll("#panel-body pre .log-cut")].map((n) => n.textContent);
    const utuh = [...d.querySelectorAll("#panel-body pre .log-line")]
      .filter((n) => !n.classList.contains("log-cut"))
      .map((n) => n.textContent);
    ok("penampil log menandai baris yang dipotong dan membiarkan baris lain apa adanya",
      potong.length === 1 && potong[0].includes("[line cut: 2000 of 91234 characters shown]") &&
        utuh.some((teks) => teks.includes("baris biasa yang utuh")),
      "terpotong: " + potong.join(" | ") + " / utuh: " + utuh.length);
    f.remove();

    const g = await frame("logbiner=1");
    const gd = g.contentWindow.document;
    gd.getElementById("menu-button").click();
    await wait(200);
    const logItem2 = [...gd.querySelectorAll("#menu .menu-item")]
      .find((node) => node.textContent === "Log");
    if (logItem2) {
      logItem2.click();
      await wait(500);
    }
    const galat = gd.querySelector("#panel-body .panel-error");
    ok("penampil log menolak berkas biner dengan pesan yang menyebut sebabnya",
      !!galat && !galat.classList.contains("hidden") &&
        galat.textContent.includes("not a text log"),
      galat ? galat.textContent.slice(0, 90) : "tidak ada pesan");
    g.remove();
  }

  const reloaded = await syncBanner("sync=reloaded");
  ok("sync: Apache disebut restarted, bukan reloaded", reloaded.text === "3 vhost files written, hosts updated, Apache restarted.", reloaded.text);
  const nginx = await syncBanner("sync=nginx");
  ok("sync: Nginx disebut reloaded", nginx.text === "3 vhost files written, hosts updated, Nginx reloaded.", nginx.text);
  const unchanged = await syncBanner("sync=unchanged");
  ok("sync: konfigurasi tidak berubah tidak mengaku restart",
    unchanged.text === "3 vhost files written, hosts unchanged. No site configuration changed, so Apache was left running.",
    unchanged.text);

  // B-30: pekerjaan berat berjalan di tugas latar. Selama menunggu, banner
  // menyebut apa yang sedang dikerjakan, lalu hilang lagi sesudah selesai.
  const kerjaFrame = await frame("norun=1&servicelambat=1500");
  const kerjaDoc = kerjaFrame.contentWindow.document;
  const apacheToggle = [...kerjaDoc.querySelectorAll("#service-list .toggle")]
    .find((b) => b.getAttribute("aria-label") === "Apache service");
  if (apacheToggle) apacheToggle.click();
  await wait(400);
  const kerjaBanner = kerjaDoc.getElementById("banner");
  const kerjaTeks = kerjaBanner.textContent;
  const kerjaTersembunyiSaatKerja = kerjaBanner.hidden;
  await wait(1900);
  const sesudahKerja = kerjaDoc.getElementById("banner");
  ok("layanan: selama menyalakan, banner menyebut pekerjaannya lalu hilang sesudah selesai",
    !!apacheToggle && kerjaTeks === "Working... starting Apache" && kerjaTersembunyiSaatKerja === false &&
      sesudahKerja.hidden === true,
    (apacheToggle ? "tombol ada" : "tombol tidak ada") + " / " + kerjaTeks + " / sesudah: " +
      (sesudahKerja.hidden ? "tersembunyi" : sesudahKerja.textContent.slice(0, 60)));
  kerjaFrame.remove();
  const notRunning = await syncBanner("sync=notrunning");
  ok("sync: web server berhenti disebut apa adanya",
    notRunning.text === "3 vhost files written, hosts unchanged. Apache is not running, so the change applies the next time it starts.",
    notRunning.text);
  const notInstalled = await syncBanner("sync=notinstalled");
  ok("sync: tanpa web server terpasang disebut",
    notInstalled.text === "3 vhost files written. No web server is installed yet, so nothing was reloaded.",
    notInstalled.text);
  const skipped = await syncBanner("sync=skipped");
  ok("sync: folder terlewat dihitung dan dinamai",
    skipped.text === "3 vhost files written, hosts updated, Apache restarted, 1 folder in www was skipped." && skipped.title.includes("shop"),
    skipped.text + " / " + skipped.title);
  const legacy = await syncBanner("sync=legacy");
  ok("sync: laporan tanpa field reload tidak menebak",
    legacy.text === "3 vhost files written, hosts unchanged.", legacy.text);
  const failed = await syncBanner("sync=fail");
  ok("sync: galat engine ditampilkan apa adanya",
    failed.kind.includes("banner--error") && failed.text.includes("could not write") && failed.text.includes("shop.conf"),
    failed.text);

  // Panel Sites tanpa sync lebih dulu: tidak mengarang daftar, tapi memberi jalan.
  const freshFrame = await frame("scene=dashboard");
  const freshDoc = freshFrame.contentWindow.document;
  freshDoc.getElementById("menu-button").click();
  await wait(160);
  const wwwFresh = [...freshDoc.querySelectorAll("#menu .menu-item")].find((node) => node.querySelector(".label")?.textContent === "www");
  wwwFresh.dispatchEvent(new MouseEvent("mouseenter", { bubbles: false }));
  await wait(90);
  [...freshDoc.querySelectorAll("#menu .menu-item")].find((node) => node.querySelector(".label")?.textContent === "Sites...").click();
  await wait(320);
  const sitesNote = freshDoc.querySelector("#panel-body .panel-note")?.textContent ?? "";
  const syncNow = [...freshDoc.querySelectorAll("#panel-body .panel-btn")].find((node) => node.textContent === "Sync sites now");
  ok("Sites tanpa sync tidak mengarang daftar, tapi menyediakan tombol",
    sitesNote.includes("run Sync sites to see which ones") && !!syncNow, sitesNote);
  if (syncNow) {
    syncNow.click();
    await wait(600);
    const afterSync = freshDoc.getElementById("banner").textContent + " @" + freshDoc.location.search;
    ok("Sites: tombol Sync sites now memakai laporan yang sama",
      afterSync.includes("vhost files written"), afterSync);
    const stillThere = [...freshDoc.querySelectorAll("#panel-body .panel-btn")].find((node) => node.textContent === "Sync sites now");
    ok("Sites: tombol sync tetap ada setelah sync pertama", !!stillThere);
  }
  freshFrame.remove();

  // Pause di panel Sites memakai laporan sync yang sama.
  const sitesFrame = await frame("sync=notrunning");
  const sitesDoc = sitesFrame.contentWindow.document;
  sitesDoc.getElementById("menu-button").click();
  await wait(160);
  const wwwItem = [...sitesDoc.querySelectorAll("#menu .menu-item")].find((node) => node.querySelector(".label")?.textContent === "www");
  wwwItem.dispatchEvent(new MouseEvent("mouseenter", { bubbles: false }));
  await wait(90);
  [...sitesDoc.querySelectorAll("#menu .menu-item")].find((node) => node.querySelector(".label")?.textContent === "Sites...").click();
  await wait(320);
  [...sitesDoc.querySelectorAll("#panel-body .link-btn")].find((node) => node.textContent === "Pause").click();
  await wait(500);
  const pauseBanner = sitesDoc.getElementById("banner").textContent;
  ok("Sites: Pause menyertakan hasil sync",
    pauseBanner.startsWith("laravel-app paused.") && pauseBanner.includes("Apache is not running"), pauseBanner);
  sitesFrame.remove();

  // ---- Tombol pilih port: service berhenti, port dipindah
  const portFrame = await frame("norun=1");
  const portDoc = portFrame.contentWindow.document;
  portDoc.getElementById("btn-preferences").click();
  await wait(350);
  const portButton = [...portDoc.querySelectorAll("#panel-body .link-btn")].find((b) => b.textContent === "Choose other ports");
  const portStatus = portDoc.getElementById("ports-status");
  ok("tombol pilih port hidup saat semua service berhenti",
    !!portButton && portButton.disabled === false && portStatus.textContent.includes("moves only the ports another program is using"),
    portStatus.textContent);
  portButton.click();
  portButton.click();
  await wait(80);
  ok("tombol pilih port menampilkan status bekerja dan tidak mengirim dua perintah",
    portButton.textContent === "Checking ports..." && portButton.disabled === true &&
      portButton.getAttribute("aria-busy") === "true" &&
      portFrame.contentWindow.__CALLS__.filter((c) => c.cmd === "choose_free_ports").length === 1,
    portButton.textContent + " / " + portFrame.contentWindow.__CALLS__.filter((c) => c.cmd === "choose_free_ports").length);
  await wait(500);
  const portBanner = portDoc.getElementById("banner").textContent;
  ok("catatan port tampil sebagai banner",
    portBanner.includes("HTTP port 80 was in use (PID 4242), so Larasan switched to 8889"), portBanner);
  ok("catatan port tampil di baris status Preferences",
    portStatus.textContent.includes("switched to 8889"), portStatus.textContent);
  ok("nilai Port HTTP di form ikut diperbarui tanpa menutup Preferences",
    prefInput(portDoc, "Port HTTP")?.value === "8889" && portDoc.getElementById("panel-title").textContent === "Preferences",
    (prefInput(portDoc, "Port HTTP")?.value ?? "") + " / " + portDoc.getElementById("panel-title").textContent);
  ok("tombol pilih port pulih setelah selesai",
    portButton.textContent === "Choose other ports" && portButton.disabled === false, portButton.textContent);
  portFrame.remove();

  // Port yang semuanya kosong: tidak ada yang dipindah.
  const freeFrame = await frame("norun=1&ports=free");
  const freeDoc = freeFrame.contentWindow.document;
  freeDoc.getElementById("btn-preferences").click();
  await wait(350);
  [...freeDoc.querySelectorAll("#panel-body .link-btn")].find((b) => b.textContent === "Choose other ports").click();
  await wait(500);
  ok("semua port kosong dilaporkan dengan jelas",
    freeDoc.getElementById("ports-status").textContent === "Every port Larasan needs is already free. Nothing was moved." &&
      freeDoc.getElementById("banner").textContent.includes("already free") &&
      prefInput(freeDoc, "Port HTTP")?.value === "80",
    freeDoc.getElementById("ports-status").textContent);
  freeFrame.remove();

  // Backup PostgreSQL harus ditawarkan di daftar pulihkan, dan mesin yang
  // dikirim ke backend harus benar. Ini menekan tombolnya, bukan membaca kode.
  const pgRestoreFrame = await frame("pgrestore=1");
  const pgRestoreDoc = pgRestoreFrame.contentWindow.document;
  pgRestoreDoc.getElementById("menu-button").click();
  await wait(200);
  const pgTools = [...pgRestoreDoc.querySelectorAll("#menu .menu-item")].find(
    (node) => node.querySelector(".label")?.textContent === "Tools",
  );
  if (pgTools) {
    pgTools.dispatchEvent(new MouseEvent("mouseenter", { bubbles: false }));
  }
  await wait(200);
  const pgDb = [...pgRestoreDoc.querySelectorAll("#menu .menu-item")].find(
    (node) => node.querySelector(".label")?.textContent === "Database...",
  );
  if (pgDb) {
    pgDb.click();
    await wait(600);
  }
  const pgSelect = pgRestoreDoc.querySelector("#panel-body select");
  const opsiPg = pgSelect ? [...pgSelect.options].map((option) => option.value) : [];
  ok("Database: backup PostgreSQL ditawarkan di daftar pulihkan",
    opsiPg.includes("postgres-larasan-1700000300.sql"),
    opsiPg.join(","));
  if (pgSelect) {
    pgSelect.value = "postgres-larasan-1700000300.sql";
    pgSelect.dispatchEvent(new Event("change", { bubbles: true }));
    await wait(150);
  }
  const pgRestoreBtn = [...pgRestoreDoc.querySelectorAll("#panel-body .link-btn")].find(
    (b) => b.textContent === "Restore...",
  );
  if (pgRestoreBtn) {
    pgRestoreBtn.click();
    await wait(250);
    const pgField = pgRestoreDoc.querySelector("#dialog-body input");
    if (pgField) {
      pgField.value = "larasan";
      pgField.dispatchEvent(new Event("input", { bubbles: true }));
    }
    pgRestoreDoc.getElementById("dialog-form").requestSubmit();
    await wait(600);
  }
  const pgRestoreCall = pgRestoreFrame.contentWindow.__CALLS__.filter((c) => c.cmd === "restore_database").pop();
  ok("Database: tombol Restore mengirim mesin postgres untuk dump PostgreSQL",
    !!pgRestoreCall && pgRestoreCall.args.engine === "postgres" && pgRestoreCall.args.database === "larasan" &&
      String(pgRestoreCall.args.dump).endsWith("postgres-larasan-1700000300.sql") && pgRestoreCall.args.confirmed === true,
    JSON.stringify(pgRestoreCall && pgRestoreCall.args));
  pgRestoreFrame.remove();

  // Perintah gagal: pesan tampil apa adanya, tombol hidup lagi.
  const portFailFrame = await frame("norun=1&portfail=1");
  const portFailDoc = portFailFrame.contentWindow.document;
  portFailDoc.getElementById("btn-preferences").click();
  await wait(350);
  const portFailButton = [...portFailDoc.querySelectorAll("#panel-body .link-btn")].find((b) => b.textContent === "Choose other ports");
  portFailButton.click();
  await wait(500);
  ok("galat pilih port tampil apa adanya dan tombol hidup lagi",
    portFailDoc.getElementById("banner").className.includes("banner--error") &&
      portFailDoc.getElementById("banner").textContent.includes("could not read the list of listening ports") &&
      portFailDoc.getElementById("ports-status").textContent.includes("could not be checked") &&
      portFailButton.disabled === false,
    portFailDoc.getElementById("banner").textContent);
  portFailFrame.remove();

  // ---- B-26: tombol Restore di panel Database
  await openPath(document, ["Tools", "Database..."]);
  await wait(450);
  const dbSelect = document.querySelector("#panel-body select");
  // Dua entri: satu berkasnya ada, satu berkasnya sudah dihapus (byte_size 0).
  // Berkas 0 byte TIDAK ditawarkan: memulihkannya selesai tanpa galat dan
  // tidak mengubah apa pun, jadi pemakai akan mengira datanya kembali.
  ok("Database: daftar backup dari manifest hanya menawarkan berkas berukuran",
    !!dbSelect && dbSelect.options.length === 1 &&
      dbSelect.options[0]?.value === "mysql-blog-1700000100.sql",
    dbSelect ? [...dbSelect.options].map((option) => option.value).join(",") : "tidak ada select");
  const dbTarget = document.querySelector("#panel-body .setup-state")?.textContent ?? "";
  ok("Database: nama database tujuan ditampilkan", dbTarget === "target database: blog (MariaDB)", dbTarget);
  const restoreBtn = [...document.querySelectorAll("#panel-body .link-btn")].find((b) => b.textContent === "Restore...");
  ok("Database: tombol Restore ada", !!restoreBtn);
  if (restoreBtn) {
    restoreBtn.click();
    await wait(250);
    window.__DEBUG_RESTORE__ = { ada: !!restoreBtn, buka: document.getElementById("dialog").open, judul: document.getElementById("dialog-title").textContent };
    const dialogText = document.getElementById("dialog-body").textContent;
    ok("Database: konfirmasi menyebut data saat ini akan ditimpa",
      dialogText.includes("overwrites the current contents of database blog") && dialogText.includes("cannot be undone"),
      dialogText.slice(0, 140));
    const confirmField = document.querySelector("#dialog-body input");
    type(confirmField, "blok");
    document.getElementById("dialog-form").requestSubmit();
    await wait(220);
    const stillOpen = document.getElementById("dialog").open;
    const calledTooSoon = window.__CALLS__.some((c) => c.cmd === "restore_database");
    ok("Database: nama database yang salah menahan restore", stillOpen && !calledTooSoon,
      "dialog terbuka: " + stillOpen + ", restore_database dipanggil: " + calledTooSoon + " / galat " + JSON.stringify(window.__PAGE_ERRORS__ || []) + " / " +
        document.getElementById("dialog-body").textContent.slice(0, 90));
    type(confirmField, "blog");
    document.getElementById("dialog-form").requestSubmit();
    await wait(600);
    const restoreCall = window.__CALLS__.filter((c) => c.cmd === "restore_database").pop();
    ok("Database: restore_database menerima engine, database, berkas, dan konfirmasi",
      restoreCall && restoreCall.args.engine === "mysql" && restoreCall.args.database === "blog" &&
        String(restoreCall.args.dump).endsWith("mysql-blog-1700000100.sql") && restoreCall.args.confirmed === true,
      JSON.stringify(restoreCall && restoreCall.args));
    const restoreBanner = document.getElementById("banner").textContent;
    ok("Database: hasil restore menyebut cadangan pengaman",
      restoreBanner.includes("Restored blog from mysql-blog-1700000100.sql.") && restoreBanner.includes("saved in"),
      restoreBanner);
  }
  // Ukuran backup: berkas kecil dan kosong harus terbaca apa adanya.
  // ngrok: jalan masuk untuk token dan URL publik, dari baris layanannya.
  // Tanpa token, backend tidak membuat spec ngrok, jadi tidak ada baris -
  // dan karena tombol "Set token..." hanya ada di baris itu, token tidak bisa
  // disimpan dari UI sama sekali. Keadaan ini diukur apa adanya.
  const ngrokKosongFrame = await frame("");
  await wait(500);
  const ngrokKosongDoc = ngrokKosongFrame.contentWindow.document;
  const barisNgrokKosong = [...ngrokKosongDoc.querySelectorAll("#service-list .svc")]
    .find((baris) => baris.textContent.includes("ngrok"));
  const tokenKosong = barisNgrokKosong
    ? [...barisNgrokKosong.querySelectorAll("button")].find((b) => b.textContent === "Set token...")
    : null;
  ok("ngrok: tanpa token barisnya tetap ada dengan tombol Set token",
    !!barisNgrokKosong && !!tokenKosong,
    barisNgrokKosong ? barisNgrokKosong.textContent.slice(0, 60) : "tidak ada baris");
  ngrokKosongFrame.remove();

  const ngrokFrame = await frame("ngroktoken=1&ngrokup=1");
  const ngrokDoc = ngrokFrame.contentWindow.document;
  await wait(700);
  const ngrokRow = [...ngrokDoc.querySelectorAll("#panel-body .svc, .svc")]
    .find((baris) => baris.textContent.includes("ngrok"));
  const tombolToken = ngrokRow
    ? [...ngrokRow.querySelectorAll("button")].find((b) => b.textContent === "Set token...")
    : null;
  const keadaanToken = ngrokRow
    ? [...ngrokRow.querySelectorAll(".svc-state")].map((n) => n.textContent).join(" ")
    : "";
  ok("ngrok: dengan token tersimpan barisnya muncul dan keadaan token terbaca",
    !!ngrokRow && !!tombolToken && keadaanToken.includes("token set"),
    String(!!tombolToken) + " " + keadaanToken);
  if (tombolToken) {
    tombolToken.click();
    await wait(250);
    const kolomToken = ngrokDoc.querySelector("#dialog-body input");
    const jenis = kolomToken ? kolomToken.type : "";
    kolomToken.value = "2abcDEF0123456789_ngrok_token";
    kolomToken.dispatchEvent(new Event("input", { bubbles: true }));
    await wait(80);
    ngrokDoc.getElementById("dialog-form").requestSubmit();
    await wait(600);
    const setCall = ngrokDoc.defaultView.__CALLS__.filter((c) => c.cmd === "ngrok_set_token").pop();
    const bannerToken = ngrokDoc.getElementById("banner").textContent;
    const tokenTampil = ngrokDoc.body.textContent.includes("2abcDEF0123456789_ngrok_token");
    ok("ngrok: token dikirim sebagai kolom rahasia dan tidak ditampilkan lagi",
      jenis === "password" && !!setCall && setCall.args.token === "2abcDEF0123456789_ngrok_token" &&
        !tokenTampil && bannerToken.includes("ngrok token saved"),
      jenis + " " + JSON.stringify(setCall && setCall.args) + " " + tokenTampil + " " + bannerToken.slice(0, 60));
    await wait(400);
    const setelahSimpan = [...ngrokDoc.querySelectorAll(".svc-state")].map((n) => n.textContent).join(" ");
    ok("ngrok: penanda token berubah jadi token set sesudah disimpan",
      setelahSimpan.includes("token set"), setelahSimpan);
  }
  const tombolUrl = [...ngrokDoc.querySelectorAll("button")].find((b) => b.textContent === "Show URL");
  if (tombolUrl) {
    tombolUrl.click();
    await wait(500);
  }
  const bannerUrl = ngrokDoc.getElementById("banner").textContent;
  ok("ngrok: URL publik tampil saat tunnel menyala",
    !!tombolUrl && bannerUrl.includes("https://contoh-tunnel.ngrok-free.app"),
    String(!!tombolUrl) + " " + bannerUrl.slice(0, 80));
  ngrokFrame.remove();

  // Pratinjau hosts dari Preferences.
  const hostsFrame = await frame("");
  const hostsDoc = hostsFrame.contentWindow.document;
  hostsDoc.getElementById("btn-preferences").click();
  await wait(350);
  const tombolHosts = [...hostsDoc.querySelectorAll("#panel-body .link-btn")]
    .find((b) => b.textContent === "Preview hosts");
  if (tombolHosts) {
    tombolHosts.click();
    await wait(500);
  }
  const judulPanel = hostsDoc.getElementById("panel-title").textContent;
  const isiHosts = hostsDoc.querySelector("#panel-body pre")
    ? hostsDoc.querySelector("#panel-body pre").textContent
    : "";
  ok("hosts: pratinjau hosts bisa dibuka dari Preferences",
    !!tombolHosts && judulPanel === "Hosts preview" && isiHosts.includes("laravel-app.test"),
    judulPanel + " | " + isiHosts.slice(0, 80));
  hostsFrame.remove();

  const ukuranFrame = await frame("banyak=1");
  const ukuranDoc = ukuranFrame.contentWindow.document;
  await openPath(ukuranDoc, ["Tools", "Database..."]);
  await wait(500);
  const backupSelect = ukuranDoc.querySelector("#panel-body select");
  const opsi = backupSelect ? [...backupSelect.options].map((o) => o.textContent) : [];
  const kecil = opsi.find((teks) => teks.includes("mysql-kecil-1700000150.sql")) || "";
  const kosong = opsi.find((teks) => teks.includes("mysql-kosong-1700000050.sql")) || "";
  const besar = opsi.find((teks) => teks.includes("mysql-blog-1700000100.sql")) || "";
  ok("Database: ukuran backup kecil tampil dalam byte, bukan 0.0 MB",
    kecil.includes("512 bytes") && !kecil.includes("0.0 MB"), kecil);
  ok("Database: backup besar tetap tampil dalam MB", besar.includes("2.0 MB"), besar);
  // Berkas 0 byte tidak ditawarkan sama sekali, dan sebabnya dikatakan.
  ok("Database: backup kosong tidak ditawarkan untuk dipulihkan",
    kosong === "", kosong || "(tidak ada di daftar)");
  if (backupSelect) {
    const catatan = [...ukuranDoc.querySelectorAll("#panel-body .panel-note")]
      .map((n) => n.textContent).join(" | ");
    ok("Database: berkas kosong disebut di catatan panel",
      /empty or missing/i.test(catatan) && catatan.includes("mysql-kosong-1700000050.sql"),
      catatan.slice(0, 200));
  }
  ukuranFrame.remove();

  const restoreFailFrame = await frame("restorefail=1");
  const rfDoc = restoreFailFrame.contentWindow.document;
  await openPath(rfDoc, ["Tools", "Database..."]);
  await wait(500);
  [...rfDoc.querySelectorAll("#panel-body .link-btn")].find((b) => b.textContent === "Restore...").click();
  await wait(250);
  type(rfDoc.querySelector("#dialog-body input"), "blog");
  rfDoc.getElementById("dialog-form").requestSubmit();
  await wait(600);
  const rfBanner = rfDoc.getElementById("banner");
  ok("Database: restore yang gagal karena cadangan pengaman tampil apa adanya",
    rfBanner.className.includes("banner--error") && rfBanner.textContent.includes("could not be saved first"),
    rfBanner.textContent);
  restoreFailFrame.remove();

  const noListFrame = await frame("nolist=1");
  const nlDoc = noListFrame.contentWindow.document;
  await openPath(nlDoc, ["Tools", "Database..."]);
  await wait(500);
  const nlText = [...nlDoc.querySelectorAll("#panel-body .panel-note")].map((n) => n.textContent).join(" | ");
  const nlButton = [...nlDoc.querySelectorAll("#panel-body .link-btn")].some((b) => b.textContent === "Restore...");
  ok("Database: tanpa daftar backup tidak ada tombol setengah jadi",
    nlText.includes("could not read the list of backups") && !nlButton, nlText.slice(0, 160));
  ok("Database: galat daftar backup menyebut langkah berikutnya",
    nlText.includes("Check that the folder exists and can be read") &&
      nlText.includes("make a new backup from MySQL"),
    nlText.slice(-140));
  noListFrame.remove();

  const emptyFrame = await frame("nobackups=1");
  const emptyDoc = emptyFrame.contentWindow.document;
  await openPath(emptyDoc, ["Tools", "Database..."]);
  await wait(500);
  const emptyText = [...emptyDoc.querySelectorAll("#panel-body .panel-note")].map((n) => n.textContent).join(" | ");
  const emptyButton = [...emptyDoc.querySelectorAll("#panel-body .link-btn")].some((b) => b.textContent === "Restore...");
  ok("Database: manifest kosong menyebut cara membuat backup",
    emptyText.includes("There are no backups in data/backups yet") && !emptyButton, emptyText.slice(0, 160));
  emptyFrame.remove();

  // B-20: manifest rusak tidak boleh berhenti di "belum ada backup". Berkasnya
  // utuh, dan pemulihan paksa menuntut nama database tujuan SEBELUM berjalan.
  const rusakFrame = await frame("manifestrusak=1");
  const rusakDoc = rusakFrame.contentWindow.document;
  await openPath(rusakDoc, ["Tools", "Database..."]);
  await wait(500);
  const rusakStatus = [...rusakDoc.querySelectorAll("#panel-body .panel-note")]
    .map((n) => n.textContent).join(" | ");
  const paksaTombol = [...rusakDoc.querySelectorAll("#panel-body .link-btn")]
    .find((b) => b.textContent === "Restore anyway...");
  const paksaBaris = [...rusakDoc.querySelectorAll("#panel-body .setup-state")]
    .map((n) => n.textContent).join(" | ");
  ok("Database: manifest rusak menawarkan pemulihan paksa dan menyebut berkasnya",
    !!paksaTombol && rusakStatus.includes("cannot read the backup manifest") &&
      rusakStatus.includes("intact") && paksaBaris.includes("mysql-blog-1700000300.sql"),
    (paksaTombol ? "tombol ada" : "tombol tidak ada") + " / " + paksaBaris.slice(0, 90));
  let paksaHint = "";
  let paksaTanpaNama = -1;
  let paksaArgs = null;
  if (paksaTombol) {
    paksaTombol.click();
    await wait(350);
    const dialog = rusakDoc.getElementById("dialog");
    const hint = rusakDoc.querySelector("#dialog-body .panel-note");
    paksaHint = dialog && dialog.open && hint ? hint.textContent : "";
    // Menekan tombol dialog tanpa nama database tidak boleh menjalankan apa pun.
    rusakDoc.getElementById("dialog-form").requestSubmit();
    await wait(300);
    paksaTanpaNama = rusakFrame.contentWindow.__CALLS__
      .filter((panggilan) => panggilan.cmd === "restore_database_paksa").length;
    const input = rusakDoc.querySelector("#dialog-body input");
    if (input) {
      input.value = "blog";
      input.dispatchEvent(new Event("input", { bubbles: true }));
    }
    rusakDoc.getElementById("dialog-form").requestSubmit();
    await wait(600);
    const panggilan = rusakFrame.contentWindow.__CALLS__
      .filter((item) => item.cmd === "restore_database_paksa").pop();
    paksaArgs = panggilan ? panggilan.args : null;
  }
  ok("Database: pemulihan paksa menyebut berkas dan database tujuan sebelum berjalan",
    paksaHint.includes("mysql-blog-1700000300.sql") && paksaHint.includes("database you name here") &&
      paksaTanpaNama === 0 && paksaArgs !== null && paksaArgs.database === "blog" &&
      paksaArgs.confirmed === true && String(paksaArgs.dump).endsWith("mysql-blog-1700000300.sql"),
    paksaHint.slice(0, 100) + " / tanpa nama: " + String(paksaTanpaNama) + " / " + JSON.stringify(paksaArgs));
  rusakFrame.remove();

  const noneFrame = await frame("cleannone=1");
  const noneDoc = noneFrame.contentWindow.document;
  noneDoc.getElementById("btn-preferences").click();
  await wait(320);
  const noneButton = [...noneDoc.querySelectorAll("#panel-body .link-btn")]
    .find((button) => button.textContent === "Remove PostgreSQL leftovers");
  if (noneButton) {
    noneButton.click();
    await wait(450);
  }
  const noneStatus = [...noneDoc.querySelectorAll("#panel-body .setup-state")]
    .map((node) => node.textContent).join(" | ");
  ok("Preferences: tanpa sisa, pesannya jelas",
    noneStatus.includes("No PostgreSQL leftovers"), noneStatus);
  noneFrame.remove();

  const failFrame = await frame("cleanfail=1");
  const failDoc = failFrame.contentWindow.document;
  failDoc.getElementById("btn-preferences").click();
  await wait(320);
  const failButton = [...failDoc.querySelectorAll("#panel-body .link-btn")]
    .find((button) => button.textContent === "Remove PostgreSQL leftovers");
  if (failButton) {
    failButton.click();
    await wait(450);
  }
  const failText = failDoc.getElementById("banner").textContent;
  ok("Preferences: pembersihan yang gagal ditampilkan apa adanya",
    failText.includes("access is denied"), failText);
  failFrame.remove();

  // ---- B-38: menu profil
  document.body.click();
  await wait(100);
  document.getElementById("menu-button").click();
  await wait(170);
  hoverLabel(document, "Tools");
  await wait(120);
  hoverLabel(document, "Profiles");
  await wait(150);
  const profileLabels = [...document.querySelectorAll("#menu .menu-item .label")].map((n) => n.textContent);
  ok("menu profil menawarkan lima profil bawaan",
    ["Web klasik", "Web modern", "Node", "Python", "Minimal"].every((name) => profileLabels.includes(name)),
    profileLabels.join(","));
  document.body.click();
  await wait(120);

  await openPath(document, ["Tools", "Profiles", "Web klasik"]);
  const startCall = window.__CALLS__.filter((c) => c.cmd === "start_profile").pop();
  ok("klik profil memanggil start_profile", startCall && startCall.args.name === "Web klasik",
    JSON.stringify(startCall && startCall.args));
  ok("banner profil menyebut hasilnya apa adanya",
    document.getElementById("banner").textContent.startsWith("Profile Web klasik:"),
    document.getElementById("banner").textContent);

  await openPath(document, ["Tools", "Profiles", "Profile details..."]);
  const noMatch = document.querySelector("#panel-body .panel-status")?.textContent ?? "";
  ok("panel profil jujur saat tidak ada profil yang cocok",
    noMatch === "No profile matches the services that are running now.", noMatch);
  document.getElementById("panel-close").click();
  await wait(150);

  const activeFrame = await frame("mysql=1");
  const activeDoc = activeFrame.contentWindow.document;
  await openPath(activeDoc, ["Tools", "Profiles", "Profile details..."]);
  const activeStatus = activeDoc.querySelector("#panel-body .panel-status")?.textContent ?? "";
  ok("panel profil menampilkan profil yang sedang aktif", activeStatus === "Active profile: Web klasik.", activeStatus);
  activeFrame.remove();

  const profileFailFrame = await frame("profilefail=1");
  const pfDoc = profileFailFrame.contentWindow.document;
  await openPath(pfDoc, ["Tools", "Profiles", "Node"]);
  const pfBanner = pfDoc.getElementById("banner");
  ok("profil yang gagal dilaporkan sebagai galat",
    pfBanner.className.includes("banner--error") && pfBanner.textContent.includes("failed"),
    pfBanner.textContent);
  profileFailFrame.remove();

  // Stop profile: hanya di baris profil yang layanannya menyala.
  const stopProfileFrame = await frame("mysql=1");
  const spDoc = stopProfileFrame.contentWindow.document;
  await openPath(spDoc, ["Tools", "Profiles", "Profile details..."]);
  const spRow = [...spDoc.querySelectorAll("#panel-body .setup-row")]
    .find((row) => row.textContent.includes("Web klasik"));
  const spStop = [...(spRow?.querySelectorAll(".link-btn") ?? [])]
    .find((b) => b.textContent === "Stop profile");
  ok("profil: tombol Stop profile muncul di profil yang sedang berjalan",
    !!spStop, spRow ? [...spRow.querySelectorAll(".link-btn")].map((b) => b.textContent).join(",") : "baris tidak ada");
  if (spStop) {
    spStop.click();
    await wait(400);
  }
  const spDialog = spDoc.getElementById("dialog");
  const spTitle = spDoc.getElementById("dialog-title").textContent;
  const spHint = spDoc.querySelector("#dialog-body .panel-note")?.textContent ?? "";
  const spCallsBefore = stopProfileFrame.contentWindow.__CALLS__
    .filter((call) => call.cmd === "stop_profile").length;
  ok("profil: Stop profile minta konfirmasi dulu, menyebut profil dan layanannya",
    spDialog.open === true && spTitle === "Stop profile Web klasik" &&
      spHint.includes("Stopping Web klasik stops: apache, php, mysql") &&
      spCallsBefore === 0,
    spTitle + " / " + spHint.slice(0, 80) + " / panggilan=" + spCallsBefore);
  const spInput = spDoc.querySelector("#dialog-body input");
  if (spInput) {
    spInput.value = "Web klasik";
    spInput.dispatchEvent(new Event("input", { bubbles: true }));
    await wait(150);
    spDoc.getElementById("dialog-form").requestSubmit();
    await wait(500);
  }
  const stopProfileCall = stopProfileFrame.contentWindow.__CALLS__.filter((call) => call.cmd === "stop_profile").pop();
  ok("profil: sesudah dikonfirmasi, stop_profile dipanggil dengan nama profilnya",
    !!stopProfileCall && stopProfileCall.args.name === "Web klasik",
    JSON.stringify(stopProfileCall && stopProfileCall.args));
  stopProfileFrame.remove();

  // Layanan yang dipakai bersama profil lain yang sedang berjalan disebut di
  // konfirmasi, karena stop_profile akan menghentikannya juga.
  const shareFrame = await frame("mysql=1");
  const shDoc = shareFrame.contentWindow.document;
  await openPath(shDoc, ["Tools", "Profiles", "Profile details..."]);
  const shRow = [...shDoc.querySelectorAll("#panel-body .setup-row")]
    .find((row) => row.textContent.includes("Minimal"));
  const shStop = [...(shRow?.querySelectorAll(".link-btn") ?? [])]
    .find((b) => b.textContent === "Stop profile");
  if (shStop) {
    shStop.click();
    await wait(400);
  }
  const shHint = shDoc.querySelector("#dialog-body .panel-note")?.textContent ?? "";
  ok("profil: konfirmasi menyebut layanan yang dipakai profil lain yang berjalan",
    shHint.includes("Stopping Minimal stops: mysql") &&
      shHint.includes("also used by Web klasik") && shHint.includes("will stop too"),
    shHint.slice(0, 140));
  shareFrame.remove();

  const noStopFrame = await frame("norun=1");
  const nsDoc = noStopFrame.contentWindow.document;
  await openPath(nsDoc, ["Tools", "Profiles", "Profile details..."]);
  ok("profil: profil yang tidak berjalan tidak menawarkan Stop profile",
    ![...nsDoc.querySelectorAll("#panel-body .link-btn")].some((b) => b.textContent === "Stop profile"),
    [...nsDoc.querySelectorAll("#panel-body .link-btn")].map((b) => b.textContent).join(",").slice(0, 80));
  noStopFrame.remove();

  // ---- B-27: SSL satu klik di panel Sites
  const sslFrame = await frame("scene=sites");
  const sslDoc = sslFrame.contentWindow.document;
  await openPath(sslDoc, ["www", "Sites..."]);
  const httpsBtn = [...sslDoc.querySelectorAll("#panel-body .link-btn")].find((b) => b.textContent === "Enable HTTPS");
  ok("Sites: tombol Enable HTTPS ada untuk situs tanpa sertifikat", !!httpsBtn);
  if (httpsBtn) {
    httpsBtn.click();
    await wait(900);
    const certCall = sslFrame.contentWindow.__CALLS__.filter((c) => c.cmd === "make_cert").pop();
    ok("Enable HTTPS memanggil make_cert untuk situs itu", certCall && certCall.args.name === "laravel-app",
      JSON.stringify(certCall && certCall.args));
    const sslBanner = sslDoc.getElementById("banner").textContent;
    ok("banner menyebut HTTPS aktif dan hasil sync-nya",
      sslBanner.startsWith("HTTPS enabled for laravel-app.") && sslBanner.includes("vhost files written"), sslBanner);
    const sslState = [...sslDoc.querySelectorAll("#panel-body .setup-state")].map((n) => n.textContent).join(" ");
    ok("panel Sites menampilkan URL https setelah sertifikat dibuat",
      sslState.includes("https://laravel-app.test"), sslState);
  }
  sslFrame.remove();

  // ---- Perombakan UI tahap 1: header, baris service, bagian Preferences ----
  // Header: tidak ada ikon yang tidak bisa ditebak. Help dan About memakai
  // teks; ikon lain punya tooltip dan aria-label yang menyebut aksinya.
  const labelOf = (id) => {
    const node = document.getElementById(id);
    return { text: node.textContent.trim(), title: node.getAttribute("title") || "", aria: node.getAttribute("aria-label") || "" };
  };
  const help = labelOf("btn-help");
  const about = labelOf("btn-question");
  const prefsBtn = labelOf("btn-preferences");
  const updBtn = labelOf("btn-update");
  ok("header: Help dan About berupa teks, bukan ikon tunggal",
    help.text === "Help" && about.text === "About",
    help.text + " / " + about.text);
  ok("header: setiap tombol punya tooltip dan aria-label yang menyebut aksinya",
    [help, about, prefsBtn, updBtn].every((b) => b.title.length > 3 && b.aria.length > 3) &&
      /help/i.test(help.aria) && /about/i.test(about.aria) &&
      /preferences/i.test(prefsBtn.aria) && /update/i.test(updBtn.aria),
    [help, about, prefsBtn, updBtn].map((b) => b.aria + "|" + b.title.slice(0, 22)).join(" ; "));

  // Baris service: titik keadaan, alamat yang bisa diklik, dan tautan log.
  const rows = [...document.querySelectorAll("#service-list .svc")];
  const runningRow = rows.find((r) => r.dataset.state === "running");
  const stoppedRow = rows.find((r) => r.dataset.state === "stopped");
  const dotOf = (row) => (row ? getComputedStyle(row.querySelector(".svc-dot")).backgroundColor : "");
  ok("service: titik keadaan menyala dan berhenti berbeda warna",
    !!runningRow && !!stoppedRow && rows.every((r) => r.querySelector(".svc-dot")) &&
      dotOf(runningRow) !== dotOf(stoppedRow),
    dotOf(runningRow) + " vs " + dotOf(stoppedRow));
  const apacheRow = rows.find((r) => r.textContent.includes("Apache"));
  const addr = apacheRow ? apacheRow.querySelector(".svc-address") : null;
  ok("service: Apache punya alamat yang bisa diklik",
    !!addr && addr.textContent === "localhost" && !addr.disabled,
    addr ? addr.textContent : "tidak ada alamat");
  if (addr) {
    addr.click();
    await wait(200);
  }
  const opened = window.__CALLS__.filter((c) => c.cmd === "open_url").pop();
  ok("service: klik alamat membuka peramban", !!opened && opened.args.url === "http://localhost",
    JSON.stringify(opened && opened.args));

  const logLink = apacheRow ? [...apacheRow.querySelectorAll(".link-btn")].find((b) => b.textContent === "View log") : null;
  if (logLink) {
    logLink.click();
    await wait(450);
  }
  const tailCall = window.__CALLS__.filter((c) => c.cmd === "tail_log").pop();
  ok("service: tautan View log membuka log service itu, 200 baris, dengan tombol muat ulang",
    !!logLink && document.getElementById("panel-title").textContent === "Log" &&
      !!document.querySelector("#panel-body pre") && !!tailCall &&
      tailCall.args.service === "apache" && tailCall.args.lines === 200 &&
      [...document.querySelectorAll("#panel-body .link-btn")].some((b) => b.textContent === "Refresh"),
    tailCall ? JSON.stringify(tailCall.args) : "tidak ada panggilan tail_log");
  document.getElementById("panel-close").click();
  await wait(150);

  // Service yang gagal menyala: barisnya sendiri yang menjelaskan, lengkap
  // dengan tiga baris log terakhir, bukan hanya banner di bawah jendela.
  const s1Frame = await frame("startfail=1&norun=1");
  const s1Doc = s1Frame.contentWindow.document;
  const s1Toggle = [...s1Doc.querySelectorAll("#service-list .svc")]
    .find((r) => r.textContent.includes("Apache"))
    .querySelector(".toggle");
  s1Toggle.click();
  await wait(900);
  const s1Box = s1Doc.querySelector("#service-list .svc-failure");
  const s1Lines = s1Box
    ? s1Box.querySelector(".svc-failure-log").textContent.trim().split("\n").filter(Boolean)
    : [];
  const s1Row = [...s1Doc.querySelectorAll("#service-list .svc")].find((r) => r.textContent.includes("Apache"));
  ok("service: yang gagal menyala ditandai gagal dan menjelaskan dirinya di barisnya",
    !!s1Box && s1Row.dataset.state === "failed" &&
      s1Box.textContent.includes("did not start") && s1Lines.length >= 1 && s1Lines.length <= 3,
    s1Box ? s1Lines.length + " baris log: " + s1Box.textContent.slice(0, 90) : "tidak ada kotak galat");
  ok("service: baris gagal menyediakan jalan ke log penuh",
    !!s1Box && [...s1Box.querySelectorAll(".link-btn")].some((b) => b.textContent === "Show full log"),
    s1Box ? s1Box.querySelector(".link-btn").textContent : "tidak ada");
  s1Frame.remove();

  // Preferences: bagian bernama, penjelasan satu baris, dan aksi per bagian.
  click("btn-preferences");
  await wait(320);
  const titles = [...document.querySelectorAll("#panel-body .settings-title")].map((n) => n.textContent);
  ok("Preferences: bagian bernama, bukan satu daftar datar",
    ["Web server", "PHP", "Database", "Ports", "Backups", "Updates", "Appearance", "Maintenance"]
      .every((t) => titles.includes(t)),
    titles.join(", "));
  const hintFor = (label) => {
    const field = [...document.querySelectorAll("#panel-body .field")]
      .find((n) => (n.querySelector("label")?.textContent || "").startsWith(label));
    const hint = field ? field.querySelector(".field-hint") : null;
    return hint ? hint.textContent : "";
  };
  ok("Preferences: TLD, Port PHP FastCGI dan Keep backups punya penjelasan satu baris",
    hintFor("TLD").length > 10 && hintFor("Port PHP FastCGI").length > 10 && hintFor("Keep backups").length > 10,
    [hintFor("TLD"), hintFor("Port PHP FastCGI"), hintFor("Keep backups")].map((t) => t.slice(0, 26)).join(" | "));
  const sections = [...document.querySelectorAll("#panel-body .settings-section")].map((s) => [
    s.querySelector(".settings-title").textContent,
    [...s.querySelectorAll(".settings-actions .link-btn")].map((b) => b.textContent).join("+"),
  ]);
  const hasAction = (title, label) => sections.some(([t, a]) => t === title && a.includes(label));
  ok("Preferences: tiap bagian yang punya aksi menampilkan tombolnya sendiri",
    hasAction("Web server", "Sync sites") && hasAction("PHP", "php.ini") && hasAction("PHP", "Extensions") &&
      hasAction("Database", "Open Database") && hasAction("Backups", "Open data folder") &&
      hasAction("Updates", "Check for updates"),
    sections.map(([t, a]) => t + ":" + (a || "-")).join(" | "));
  const footer = [...document.querySelectorAll("#panel-body .settings-footer .link-btn")].map((b) => b.textContent);
  ok("Preferences: Save dan Cancel tetap di kaki panel", footer.join(",") === "Save,Cancel", footer.join(","));

  const checkUpdates = [...document.querySelectorAll("#panel-body .settings-section")]
    .find((s) => s.querySelector(".settings-title").textContent === "Updates")
    .querySelector(".settings-actions .link-btn");
  checkUpdates.click();
  await wait(350);
  ok("Preferences: Check for updates membuka popover pembaruan",
    !document.getElementById("update-popover").classList.contains("hidden"),
    document.getElementById("update-popover").className);
  // Nomor versi di spanduk harus versi aplikasi yang sebenarnya. Spanduk yang
  // menyebut angka lain adalah kebohongan kecil yang dilihat pengguna setiap
  // kali ada pembaruan.
  {
    await wait(400);
    const versiBar = (/v(\d+\.\d+\.\d+)/.exec(document.getElementById("window-title")?.textContent ?? "") || [])[1] ?? "";
    // Angka yang dipakai spanduk datang dari check_update. Yang diuji di sini
    // adalah sumbernya: versi "sekarang" harus versi aplikasi, bukan angka
    // karangan, dan versi "baru" harus di atasnya.
    const info = await window.__TAURI_INTERNALS__.invoke("check_update", {});
    const naik = (() => {
      const a = String(info.current_version ?? "").split(".").map(Number);
      const b = String(info.version ?? "").split(".").map(Number);
      if (a.length !== 3 || b.length !== 3 || a.some(Number.isNaN) || b.some(Number.isNaN)) {
        return false;
      }
      return b[0] > a[0] || (b[0] === a[0] && (b[1] > a[1] || (b[1] === a[1] && b[2] > a[2])));
    })();
    ok("pembaruan: versi sekarang di spanduk adalah versi aplikasi, versi barunya di atasnya",
      versiBar.length > 0 && info.current_version === versiBar && naik,
      "bilah judul " + versiBar + ", check_update " + JSON.stringify(info.current_version) +
        " -> " + JSON.stringify(info.version));
  }
  document.getElementById("update-popover").classList.add("hidden");
  document.getElementById("panel-close").click();
  await wait(120);

  // ---- Tahap 2: daftar situs, dialog Situs baru, panduan pertama kali ----
  const s2Rows = [...document.querySelectorAll("#site-list .site-row")];
  ok("situs: satu baris per situs dengan nama, alamat, folder, PHP dan HTTPS",
    s2Rows.length === 2 && s2Rows.every((row) =>
      row.querySelector(".site-name") && row.querySelector(".site-address") &&
      row.querySelector(".site-folder") && row.querySelector(".site-php") && row.querySelector(".site-https")),
    s2Rows.length + " baris");
  ok("situs: ringkasan menyebut jumlah situs dan layanan yang berjalan",
    /^2 sites · \d+ of \d+ services running/.test(document.getElementById("page-summary").textContent),
    document.getElementById("page-summary").textContent);
  ok("situs: tiap baris punya tombol peramban dan folder",
    s2Rows.every((row) => row.querySelectorAll(".site-actions .site-icon").length === 2),
    s2Rows.map((row) => row.querySelectorAll(".site-actions .site-icon").length).join(","));

  const s2Address = s2Rows[0].querySelector(".site-address");
  const s2OpenBefore = window.__CALLS__.filter((c) => c.cmd === "open_url").length;
  s2Address.click();
  await wait(220);
  const s2Opened = window.__CALLS__.filter((c) => c.cmd === "open_url").pop();
  ok("situs: alamat membuka peramban",
    window.__CALLS__.filter((c) => c.cmd === "open_url").length === s2OpenBefore + 1 &&
      !!s2Opened && s2Opened.args.url === "http://laravel-app.test",
    JSON.stringify(s2Opened && s2Opened.args));
  ok("situs: situs yang dijeda tidak bisa dibuka",
    s2Rows[1].querySelector(".site-address").disabled === true &&
      s2Rows[1].querySelectorAll(".site-actions .site-icon")[0].disabled === true,
    s2Rows[1].querySelector(".site-address").title);

  const s2Search = document.getElementById("site-search");
  s2Search.value = "blog";
  s2Search.dispatchEvent(new Event("input", { bubbles: true }));
  await wait(150);
  ok("situs: pencarian menyaring daftar", document.querySelectorAll("#site-list .site-row").length === 1,
    document.querySelectorAll("#site-list .site-row").length + " baris");
  s2Search.value = "zzz";
  s2Search.dispatchEvent(new Event("input", { bubbles: true }));
  await wait(150);
  const s2NoMatch = document.getElementById("sites-empty");
  ok("situs: pencarian tanpa hasil menyebut cara membersihkannya",
    !s2NoMatch.classList.contains("hidden") && s2NoMatch.textContent.includes("No site matches") &&
      !!s2NoMatch.querySelector(".link-btn"),
    s2NoMatch.textContent.slice(0, 60));
  const s2Clear = s2NoMatch.querySelector(".link-btn");
  if (s2Clear) {
    s2Clear.click();
    await wait(200);
  }
  ok("situs: Clear search mengembalikan daftar", document.querySelectorAll("#site-list .site-row").length === 2,
    document.querySelectorAll("#site-list .site-row").length + " baris");

  // Lencana HTTPS: gembok dan teks, bukan warna saja.
  const tlsFrame = await frame("tls=laravel-app");
  const tlsDoc = tlsFrame.contentWindow.document;
  const s2TlsRow = [...tlsDoc.querySelectorAll("#site-list .site-row")].find((row) => row.textContent.includes("laravel-app"));
  const s2Badge = s2TlsRow ? s2TlsRow.querySelector(".badge") : null;
  const s2OffRow = [...tlsDoc.querySelectorAll("#site-list .site-row")].find((row) => row.textContent.includes("blog"));
  ok("situs: HTTPS menyala tampil sebagai lencana bergembok dan berteks",
    !!s2Badge && s2Badge.textContent.trim() === "On" && !!s2Badge.querySelector("svg"),
    s2Badge ? s2Badge.textContent.trim() : "tidak ada lencana");
  ok("situs: HTTPS mati ditulis apa adanya",
    !!s2OffRow && s2OffRow.querySelector(".site-off")?.textContent === "Off",
    s2OffRow && s2OffRow.querySelector(".site-https") ? s2OffRow.querySelector(".site-https").textContent : "tidak ada");
  tlsFrame.remove();

  // Chip port membuka keadaan port.
  // Node dan Python: daftar versi dari indeks vendor mengisi kolom versi,
  // supaya pengguna tidak mengetik nomor versi dari ingatan.
  await openPath(document, ["Tools", "Components..."]);
  await wait(400);
  const nodeCompRow = [...document.querySelectorAll("#panel-body .setup-name")]
    .find((name) => name.textContent.includes("Node.js"))
    ?.closest(".setup-row") ?? null;
  const daftarTombol = nodeCompRow
    ? [...nodeCompRow.querySelectorAll(".link-btn")].find((b) => b.textContent === "Available versions")
    : null;
  if (daftarTombol) {
    daftarTombol.click();
    await wait(400);
  }
  const versiTombol = [...document.querySelectorAll("#panel-body .runtime-version")];
  ok("komponen: daftar versi Node.js dibaca dari indeks vendor",
    !!daftarTombol && versiTombol.length === 2 &&
      versiTombol.map((b) => b.textContent).join(",") === "22.11.0,20.18.1",
    versiTombol.map((b) => b.textContent).join(",") || "tidak ada daftar");
  if (versiTombol[0]) {
    versiTombol[0].click();
    await wait(200);
  }
  const nodeVersionInput = nodeCompRow ? nodeCompRow.querySelector("input") : null;
  ok("komponen: memilih versi mengisi kolom versi, bukan langsung memasang",
    !!nodeVersionInput && nodeVersionInput.value === "22.11.0" &&
      !window.__CALLS__.some((call) => call.cmd === "install_component" && call.args.id === "node"),
    nodeVersionInput ? nodeVersionInput.value : "tidak ada kolom");

  // Composer: daftar versinya dari getcomposer.org, stable di atas preview.
  const composerRow = [...document.querySelectorAll("#panel-body .setup-name")]
    .find((name) => name.textContent.includes("Composer"))
    ?.closest(".setup-row") ?? null;
  const composerDaftar = composerRow
    ? [...composerRow.querySelectorAll(".link-btn")].find((b) => b.textContent === "Available versions")
    : null;
  if (composerDaftar) {
    composerDaftar.click();
    await wait(400);
  }
  // Daftar Node di atas masih ada di DOM, jadi daftar Composer dicari di
  // barisnya sendiri.
  const composerVersiTombol = [...(composerRow?.querySelectorAll(".runtime-version") ?? [])];
  ok("komponen: daftar versi Composer dibaca dari getcomposer.org",
    !!composerDaftar &&
      composerVersiTombol.map((b) => b.textContent).join(",") === "2.8.4,2.7.9,2.9.0-RC1",
    composerVersiTombol.map((b) => b.textContent).join(",") || "tidak ada daftar");
  const composerPreview = composerVersiTombol[2] ?? null;
  if (composerPreview) {
    composerPreview.click();
    await wait(200);
  }
  const composerVersionInput = composerRow ? composerRow.querySelector("input") : null;
  const composerStatusText = document.querySelector("#panel-body .panel-status")?.textContent ?? "";
  ok("komponen: versi preview Composer disebut preview dan checksum tidak perlu diketik",
    !!composerPreview && !!composerVersionInput &&
      composerVersionInput.value === "2.9.0-RC1" &&
      composerStatusText.includes("Preview channel") &&
      composerStatusText.includes("leave the checksum field empty"),
    (composerVersionInput ? composerVersionInput.value : "tidak ada kolom") + " / " +
      composerStatusText.slice(0, 120));

  // phpMyAdmin: rilis dari phpmyadmin.net, 4.x tidak ditawarkan, prarilis
  // disebut apa adanya.
  const pmaRow = [...document.querySelectorAll("#panel-body .setup-name")]
    .find((name) => name.textContent.includes("phpMyAdmin"))
    ?.closest(".setup-row") ?? null;
  const pmaDaftar = pmaRow
    ? [...pmaRow.querySelectorAll(".link-btn")].find((b) => b.textContent === "Available versions")
    : null;
  if (pmaDaftar) {
    pmaDaftar.click();
    await wait(400);
  }
  const pmaTombol = [...(pmaRow?.querySelectorAll(".runtime-version") ?? [])];
  ok("komponen: daftar versi phpMyAdmin dibaca dari phpmyadmin.net",
    !!pmaDaftar && pmaTombol.map((b) => b.textContent).join(",") === "5.2.3,5.2.2,5.2.0-rc1",
    pmaTombol.map((b) => b.textContent).join(",") || "tidak ada daftar");
  if (pmaTombol[0]) {
    pmaTombol[0].click();
    await wait(200);
  }
  const pmaStatus = document.querySelector("#panel-body .panel-status")?.textContent ?? "";
  const pmaVersionInput = pmaRow ? pmaRow.querySelector("input") : null;
  ok("komponen: memilih phpMyAdmin mengisi versi dan menyebut checksum diambil dari vendornya",
    !!pmaVersionInput && pmaVersionInput.value === "5.2.3" &&
      pmaStatus.includes("leave the checksum field empty") &&
      pmaStatus.includes("Database panel"),
    (pmaVersionInput ? pmaVersionInput.value : "tidak ada kolom") + " / " + pmaStatus.slice(0, 140));
  document.getElementById("panel-close").click();
  await wait(150);

  // Panel Database: PostgreSQL punya baris sendiri, tombol SQLsan, dan tombol
  // membuat database contoh selama database itu belum ada.
  click("btn-preferences");
  await wait(400);
  const openDb = [...document.querySelectorAll("#panel-body button")]
    .find((b) => b.textContent === "Open Database");
  if (openDb) {
    openDb.click();
    await wait(400);
  }
  const dbText = document.getElementById("panel-body")?.textContent ?? "";
  // Tombol PostgreSQL harus berada di blok PostgreSQL itu sendiri, bukan di
  // baris aksi tersendiri sesudah kedua keterangan database.
  const pgRowPanel = [...document.querySelectorAll("#panel-body .db-block")]
    .find((row) => row.dataset.engine === "postgres");
  const pgSqlsan = pgRowPanel
    ? [...pgRowPanel.querySelectorAll(".panel-btn")].find((b) => b.textContent.startsWith("Open in SQLsan"))
    : null;
  const pgCreate = pgRowPanel
    ? [...pgRowPanel.querySelectorAll(".panel-btn")].find((b) => b.textContent === "Create sample database")
    : null;
  ok("Database: PostgreSQL disebut dengan port konfigurasinya dan tombol SQLsan",
    dbText.includes("PostgreSQL: stopped, port 5433") &&
      !!pgSqlsan && !!pgCreate &&
      (pgSqlsan.disabled === false || /Start PostgreSQL/i.test(pgSqlsan.title)),
    (dbText.match(/PostgreSQL[^\n]*/) || ["tidak ada baris PostgreSQL"])[0] +
      " | sqlsan=" + String(!!pgSqlsan) + " create=" + String(!!pgCreate));
  if (pgCreate) {
    pgCreate.click();
    await wait(300);
  }
  const pgCall = window.__CALLS__.filter((c) => c.cmd === "create_postgres_database").pop();
  ok("Database: tombol buat database contoh memanggil perintahnya",
    !!pgCall, JSON.stringify(pgCall && pgCall.cmd));
  document.getElementById("panel-close").click();
  await wait(150);

  // PostgreSQL: chip portnya angka dari postgresql.conf, dan "unknown"
  // beserta berkasnya kalau konfigurasinya tidak terbaca.
  const pgFrame = await frame("pgport=unknown");
  const pgDoc = pgFrame.contentWindow.document;
  const pgRow = [...pgDoc.querySelectorAll("#service-list .svc")]
    .find((row) => row.textContent.includes("PostgreSQL"));
  const pgChip = pgRow ? pgRow.querySelector(".svc-ports .svc-port-unknown") : null;
  ok("layanan: port PostgreSQL yang tidak terbaca ditulis unknown beserta berkasnya",
    !!pgChip && pgChip.textContent === "unknown" &&
      pgChip.title.includes("postgresql.conf"),
    pgChip ? pgChip.textContent + " / " + pgChip.title : "tidak ada chip");
  pgFrame.remove();
  const pgOkRow = [...document.querySelectorAll("#service-list .svc")]
    .find((row) => row.textContent.includes("PostgreSQL"));
  const pgOkChip = pgOkRow ? pgOkRow.querySelector(".port-chip") : null;
  ok("layanan: port PostgreSQL tampil sebagai chip dari konfigurasinya",
    !!pgOkChip && pgOkChip.textContent === "5433",
    pgOkChip ? pgOkChip.textContent : "tidak ada chip");

  const s2Chip = document.querySelector("#service-list .port-chip");
  if (s2Chip) {
    s2Chip.click();
    await wait(350);
  }
  ok("layanan: chip port membuka keadaan port",
    !!s2Chip && document.getElementById("panel-title").textContent === "Ports" &&
      document.querySelectorAll("#panel-body .port-row").length >= 4 &&
      !!document.querySelector("#panel-body .port-row.current"),
    document.getElementById("panel-title").textContent);
  document.getElementById("panel-close").click();
  await wait(150);

  // Dialog Situs baru: satu dialog, langkah berurutan, hasil akhirnya terlihat.
  document.getElementById("btn-new-site").click();
  await wait(250);
  const s2Dialog = document.getElementById("dialog");
  const s2Name = s2Dialog.querySelector("#dialog-body input[name=name]");
  const s2Tld = s2Dialog.querySelector("#dialog-body input[name=tld]");
  const s2Https = s2Dialog.querySelector("#dialog-body input[name=https]");
  ok("situs baru: satu dialog dengan nama, TLD dan HTTPS",
    s2Dialog.open === true && !!s2Name && !!s2Tld && !!s2Https &&
      s2Dialog.querySelector("#dialog-body").textContent.includes("www/"),
    s2Dialog.querySelector("#dialog-title").textContent);
  s2Name.value = "Bad Name";
  s2Name.dispatchEvent(new Event("input", { bubbles: true }));
  await wait(80);
  // C09: tombol memang tidak dinonaktifkan. Yang menahan pembuatan situs adalah
  // validasi aplikasi saat tombol ditekan, dan pesannya tampil di kolomnya.
  const s2CallsSebelumNamaSalah = window.__CALLS__.length;
  document.getElementById("dialog-form").requestSubmit();
  await wait(120);
  ok("situs baru: nama tidak sah ditolak validasi aplikasi",
    document.getElementById("dialog-ok").disabled === false &&
      window.__CALLS__.length === s2CallsSebelumNamaSalah &&
      s2Dialog.open === true,
    s2Name.closest(".dialog-row").querySelector(".field-error")?.textContent ?? "");
  s2Name.value = "laravel-app";
  s2Name.dispatchEvent(new Event("input", { bubbles: true }));
  await wait(80);
  ok("situs baru: nama yang sudah dipakai ditolak",
    (s2Name.closest(".dialog-row").querySelector(".field-error")?.textContent ?? "").includes("already exists"),
    s2Name.closest(".dialog-row").querySelector(".field-error")?.textContent ?? "");
  s2Name.value = "toko-online";
  s2Name.dispatchEvent(new Event("input", { bubbles: true }));
  await wait(80);
  ok("situs baru: nama sah membuka tombol Create site", document.getElementById("dialog-ok").disabled === false);
  const s2CallsBefore = window.__CALLS__.length;
  document.getElementById("dialog-form").requestSubmit();
  await wait(1500);
  const s2Calls = window.__CALLS__.slice(s2CallsBefore).map((call) => call.cmd);
  const s2App = window.__CALLS__.slice(s2CallsBefore).filter((call) => call.cmd === "quick_app").pop();
  const s2Open = window.__CALLS__.slice(s2CallsBefore).filter((call) => call.cmd === "open_url").pop();
  ok("situs baru: folder, vhost, hosts lalu peramban dijalankan berurutan",
    s2Calls.includes("quick_app") && s2Calls.includes("sync_sites") && s2Calls.includes("open_url") &&
      s2Calls.indexOf("quick_app") < s2Calls.indexOf("sync_sites") &&
      s2Calls.indexOf("sync_sites") < s2Calls.indexOf("open_url") &&
      !!s2App && s2App.args.name === "toko-online" && s2App.args.kind === "blank" &&
      !!s2Open && s2Open.args.url === "http://toko-online.test",
    s2Calls.join(" -> "));
  const s2Steps = [...document.querySelectorAll("#dialog-body .steps li")].map((node) => node.dataset.state);
  ok("situs baru: setiap langkah selesai atau dilewati dengan alasannya",
    s2Steps.length === 5 && s2Steps.every((state) => state === "done" || state === "skipped"),
    s2Steps.join(","));
  ok("situs baru: hasil akhirnya disebut di banner",
    document.getElementById("banner").textContent.includes("toko-online is ready at http://toko-online.test"),
    document.getElementById("banner").textContent.slice(0, 70));
  ok("situs baru: dialog tertutup setelah selesai", document.getElementById("dialog").open === false);

  // Panduan pertama kali: www kosong.
  // Penanda merek dan jendela: ikon aplikasi harus benar-benar termuat di
  // layar sambutan, judul jendela harus bisa dipakai menggeser, dan tepi
  // jendela harus memanggil start_resize_dragging.
  // Pemasangan ulang Apache: banner yang menjelaskan kenapa aplikasinya
  // berubah sendiri, dan tombol Repair di panel Components.
  // Kegagalan start harus punya jalan terakhir: buka folder Apache-nya.
  const folderFrame = await frame("startfail=1&norun=1");
  const folderDoc = folderFrame.contentWindow.document;
  const tombolFolder = folderDoc.querySelector("#service-list .svc .toggle");
  if (tombolFolder) {
    tombolFolder.click();
    await wait(700);
  }
  const bukaFolder = [...folderDoc.querySelectorAll(".svc-failure button")]
    .find((node) => node.textContent === "Open Apache folder");
  if (bukaFolder) {
    bukaFolder.click();
    await wait(200);
  }
  const bukaCall = (folderFrame.contentWindow.__CALLS__ || [])
    .filter((c) => c && c.cmd === "open_path")
    .pop();
  ok("kegagalan start Apache menawarkan buka folder Apache",
    !!bukaFolder && !!bukaCall && bukaCall.args && bukaCall.args.kind === "apache-bin",
    bukaFolder ? "tombol ada" : "tombol tidak ada");
  folderFrame.remove();

  const repairFrame = await frame("repair=1&norun=1");
  const repairDoc = repairFrame.contentWindow.document;
  const tombolMulai = repairDoc.querySelector("#service-list .svc .toggle");
  if (tombolMulai) {
    tombolMulai.click();
    await wait(700);
  }
  const repairBanner = repairDoc.getElementById("banner");
  ok("pemasangan ulang Apache dijelaskan di banner",
    !!repairBanner && !repairBanner.hidden &&
      repairBanner.textContent.indexOf("was reinstalled") >= 0 &&
      repairBanner.textContent.indexOf("2.4.72-261209") >= 0,
    repairBanner ? repairBanner.textContent.slice(0, 120) : "tidak ada banner");
  repairFrame.remove();

  // Tata letak lebar: kolom Services harus memuat sakelar per service, dan
  // dashboard tidak boleh bisa digeser mendatar.
  // Repair dari panel Components: versi aktif terisi lebih dulu, dan checksum
  // yang dibiarkan kosong dikirim sebagai null (bukan string kosong yang
  // membuat backend membandingkan dengan hash kosong).
  const repairPanel = await frame("");
  const rpDoc = repairPanel.contentWindow.document;
  const rpMenu = rpDoc.getElementById("menu-button");
  if (rpMenu) {
    rpMenu.click();
    await wait(200);
    const tools = [...rpDoc.querySelectorAll("#menu .menu-item")]
      .find((node) => node.querySelector(".label") && node.querySelector(".label").textContent === "Tools");
    if (tools) tools.dispatchEvent(new MouseEvent("mouseenter", { bubbles: false }));
    await wait(200);
    const comp = [...rpDoc.querySelectorAll("#menu .menu-item")]
      .find((node) => node.querySelector(".label") && node.querySelector(".label").textContent === "Components...");
    if (comp) comp.click();
    await wait(500);
  }
  const rpTombol = [...rpDoc.querySelectorAll("#panel button")].find((node) => node.textContent === "Repair");
  const rpInput = rpDoc.querySelector("#panel input[aria-label^='Version for']");
  if (rpTombol) {
    rpTombol.click();
    await wait(400);
  }
  const rpCall = (repairPanel.contentWindow.__CALLS__ || [])
    .filter((c) => c && c.cmd === "repair_component")
    .pop();
  ok("Repair mengirim checksum null dan versi yang terisi",
    !!rpCall && rpCall.args && rpCall.args.checksum === null && !!rpCall.args.version,
    rpCall ? "checksum=" + String(rpCall.args.checksum) + " versi=" + rpCall.args.version : "tidak ada panggilan");
  ok("kolom versi di panel Components terisi versi aktif",
    !!rpInput && rpInput.value !== "",
    rpInput ? rpInput.value : "tidak ada kolom");
  // Checksum untuk versi terpasang diisi dari nilai yang ditanam di aplikasi:
  // Repair tidak boleh menuntut pengguna menyalin hash dari halaman vendor.
  const rpBarisPhp = [...rpDoc.querySelectorAll("#panel .setup-row")]
    .find((row) => (row.textContent || "").includes("PHP"));
  const rpChecksumPhp = rpBarisPhp
    ? rpBarisPhp.querySelector("input[aria-label^='SHA256 for']")
    : null;
  ok("kolom checksum terisi checksum bawaan untuk versi terpasang",
    !!rpChecksumPhp && rpChecksumPhp.value.length === 64,
    rpChecksumPhp ? rpChecksumPhp.value.slice(0, 12) + "..." : "tidak ada kolom");
  repairPanel.remove();

  // Blok hosts hanya-baca ada di panel Preferences. Pada jendela minimum dan
  // pada 150 persen, blok itu harus benar-benar dirender dan bisa diklik.
  for (const [lebar, tinggi, label] of [[860, 560, "860x560"], [577, 373, "150 persen (573x373)"]]) {
    const f = document.createElement("iframe");
    f.width = lebar;
    f.height = tinggi;
    f.src = location.pathname + "?mysql=1";
    document.body.appendChild(f);
    await new Promise((resolve) => { f.onload = resolve; });
    await wait(700);
    const w = f.contentWindow;
    const d = w.document;
    const tombolPref = d.getElementById("btn-preferences");
    if (tombolPref) {
      tombolPref.click();
      await wait(500);
    }
    const blok = d.querySelector("#panel-body .hosts-keadaan");
    const kotak = blok ? blok.getBoundingClientRect() : null;
    const diTengah = kotak
      ? d.elementFromPoint(kotak.left + kotak.width / 2, kotak.top + kotak.height / 2)
      : null;
    const bisaKlik = !!blok && !!diTengah && (diTengah === blok || blok.contains(diTengah));
    ok("blok hosts hanya-baca dirender dan bisa diklik pada " + label,
      !!blok && bisaKlik && kotak.width > 0 && kotak.right <= w.innerWidth + 0.5,
      blok
        ? "lebar " + Math.round(kotak.width) + ", kanan " + Math.round(kotak.right) +
          "/" + w.innerWidth + ", klik " + (bisaKlik ? "ya" : "TIDAK")
        : "blok tidak ada");
    f.remove();
  }

  // Kontras lencana "not loaded" di tema gelap.
  {
    const f = await frame("theme=dark&mysql=1");
    const w = f.contentWindow;
    const d = w.document;
    const baris = d.createElement("div");
    baris.className = "ext-row";
    const lencana = d.createElement("span");
    lencana.className = "ext-state-bad";
    lencana.textContent = "not loaded";
    baris.appendChild(lencana);
    d.body.appendChild(baris);
    await wait(80);
    const kanal = (c) => {
      const v = c / 255;
      return v <= 0.03928 ? v / 12.92 : Math.pow((v + 0.055) / 1.055, 2.4);
    };
    const angka = (teks) => (teks.match(/[\d.]+/g) || []).slice(0, 3).map(Number);
    const lum = (teks) => {
      const [r, g, b] = angka(teks).map(kanal);
      return 0.2126 * r + 0.7152 * g + 0.0722 * b;
    };
    const gaya = w.getComputedStyle(lencana);
    const a = lum(gaya.color);
    const b = lum(gaya.backgroundColor);
    const kontras = (Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05);
    ok("lencana ekstensi 'not loaded' terbaca di tema gelap",
      kontras >= 4.5,
      "kontras " + kontras.toFixed(2) + ":1, teks " + gaya.color + ", latar " + gaya.backgroundColor);
    f.remove();
  }

  // T19: dengan salinan lain berjalan, kartu harus tampil saat jendela
  // dibuka, tanpa satu pun tindakan pengguna, dan kepala tabel situs tidak
  // boleh menggantung di bawahnya.
  {
    const f = await frame("konflik=1");
    const w = f.contentWindow;
    const d = w.document;
    const kartu = d.getElementById("dashboard-error");
    const kotakKartu = kartu.getBoundingClientRect();
    const terlihat = !kartu.classList.contains("hidden") &&
      kartu.textContent.includes("Larasan is already running") &&
      kotakKartu.width > 0 && kotakKartu.height > 0 &&
      w.getComputedStyle(kartu).display !== "none";
    const kepala = d.getElementById("site-head");
    // Kepala tabel disembunyikan lewat kelas atau CSS body.konflik-instance.
    const kepalaTersembunyi = kepala.classList.contains("hidden") ||
      w.getComputedStyle(kepala).display === "none";
    const panggilan = w.__CALLS__.filter((c) => c.cmd === "instance_conflict").length;
    ok("kartu salinan lain berjalan tampil saat jendela dibuka tanpa tindakan pengguna",
      terlihat && kepalaTersembunyi && panggilan === 1,
      "kartu " + (terlihat ? "tampil" : "TIDAK") +
        " (" + Math.round(kotakKartu.width) + "x" + Math.round(kotakKartu.height) + ")" +
        ", kepala tabel " + (kepalaTersembunyi ? "tersembunyi" : "TERLIHAT") +
        ", instance_conflict " + panggilan + " kali" +
        ", body '" + d.body.className + "'" +
        ", display " + w.getComputedStyle(kepala).display);
    // C23: pendengar fokus tidak boleh menyegarkan di layar konflik. Refresh
    // yang gagal di sana mengganti kartu konflik dengan kartu galat lain, dan
    // tombol yang baru diklik pengguna ikut hilang.
    const sebelumFokus = kartu.textContent;
    const tombolTutup = [...kartu.querySelectorAll("button")]
      .find((node) => /Close this window/i.test(node.textContent));
    w.dispatchEvent(new w.Event("focus"));
    await wait(600);
    const sesudahFokus = kartu.textContent;
    const tombolMasihAda = [...kartu.querySelectorAll("button")]
      .some((node) => /Close this window/i.test(node.textContent));
    const kartuMasihTampil = !kartu.classList.contains("hidden") &&
      w.getComputedStyle(kartu).display !== "none";
    ok("kartu salinan lain berjalan tetap utuh sesudah jendela kembali fokus",
      !!tombolTutup && sebelumFokus === sesudahFokus && tombolMasihAda && kartuMasihTampil &&
        sesudahFokus.includes("Larasan is already running"),
      "berubah: " + String(sebelumFokus !== sesudahFokus) +
        " / tombol tutup " + (tombolMasihAda ? "ada" : "HILANG") +
        " / " + sesudahFokus.slice(0, 60));
    f.remove();
  }

  // Kartu kegagalan pemindahan pada jendela minimum 860x560: kartu harus muat
  // dan semua tombolnya terlihat tanpa menggulir, karena inilah layar pertama
  // yang dilihat pemilik kalau pemindahan folder data gagal.
  {
    const f = document.createElement("iframe");
    f.width = 860 + 4;
    f.height = 560;
    f.src = location.pathname + "?migrasigagal=1";
    document.body.appendChild(f);
    await new Promise((resolve) => { f.onload = resolve; });
    await wait(900);
    const d = f.contentWindow.document;
    const tinggi = f.contentWindow.innerHeight;
    const kartu = d.getElementById("dashboard-error");
    const kotakKartu = kartu.getBoundingClientRect();
    const tombol = [...kartu.querySelectorAll(".keadaan-actions button")];
    const bawahTombol = tombol.length
      ? Math.max(...tombol.map((b) => b.getBoundingClientRect().bottom))
      : kotakKartu.bottom;
    const semuaTerlihat = tombol.length >= 2 && tombol.every((b) => {
      const k = b.getBoundingClientRect();
      return k.bottom <= tinggi + 0.5 && k.top >= 0 && k.width > 0;
    });
    // Badan kartu tidak boleh terpotong: teks terakhir harus berada di dalam
    // kartu, bukan terpotong di tengah kalimat.
    const teks = [...kartu.querySelectorAll("p")];
    const terpotong = teks.filter((p) => p.scrollHeight > p.clientHeight + 1).length;
    ok("kartu kegagalan pemindahan muat di 860x560 dan tombolnya terlihat",
      semuaTerlihat && terpotong === 0 && kotakKartu.bottom <= tinggi + 0.5,
      "tinggi " + tinggi + ", kartu bawah " + Math.round(kotakKartu.bottom) +
        ", tombol terakhir bawah " + Math.round(bawahTombol) +
        ", tombol " + tombol.length + ", teks terpotong " + terpotong);
    f.remove();
  }

  // Zoom 150 persen di jendela minimum 860x560: viewport tata letak menyusut
  // menjadi 573x373 px (860/1.5 x 560/1.5), sama seperti pembesaran halaman di
  // webview. Seluruh isi harus bisa dijangkau dengan menggulir, dan bilah judul
  // harus tetap di tepi atas supaya tombolnya bisa diklik sesudah digulir.
  {
    const f = document.createElement("iframe");
    f.width = 573 + 4;
    f.height = 373;
    f.src = location.pathname + "?mysql=1&sites=12";
    document.body.appendChild(f);
    await new Promise((resolve) => { f.onload = resolve; });
    await wait(700);
    const d = f.contentWindow.document;
    const app = d.querySelector(".app");
    const baris = [...d.querySelectorAll("#site-list .site-row")];
    const terakhir = baris[baris.length - 1];
    // Wadah yang benar-benar menggulir dicari dari isi ke atas: di tata letak
    // sekarang .dashboard yang menggulir, bukan .app.
    let penggeser = terakhir ? terakhir.parentElement : null;
    while (penggeser && penggeser !== app && !(() => {
      const st = f.contentWindow.getComputedStyle(penggeser);
      return penggeser.scrollHeight > penggeser.clientHeight &&
        (st.overflowY === "auto" || st.overflowY === "scroll");
    })()) {
      penggeser = penggeser.parentElement;
    }
    const geserY = !!penggeser && penggeser.scrollHeight > penggeser.clientHeight;
    const geserX = !!penggeser && penggeser.scrollWidth > penggeser.clientWidth;
    // Gulir mendatar punya wadahnya sendiri (daftar situs), jadi wadah itu
    // dicari terpisah lalu digulir sampai ujung.
    const bisaDigeserX = (n) => {
      const st = f.contentWindow.getComputedStyle(n);
      return n.scrollWidth > n.clientWidth &&
        (st.overflowX === "auto" || st.overflowX === "scroll");
    };
    let xPenggeser = terakhir ? terakhir.parentElement : null;
    while (xPenggeser && xPenggeser !== app && !bisaDigeserX(xPenggeser)) {
      xPenggeser = xPenggeser.parentElement;
    }
    if (penggeser) {
      penggeser.scrollTop = penggeser.scrollHeight;
    }
    if (xPenggeser) {
      xPenggeser.scrollLeft = xPenggeser.scrollWidth;
    }
    await wait(150);
    const kotakApp = app.getBoundingClientRect();
    const kotakGeser = penggeser ? penggeser.getBoundingClientRect() : kotakApp;
    const kotakX = xPenggeser ? xPenggeser.getBoundingClientRect() : kotakGeser;
    const bawah = terakhir ? terakhir.getBoundingClientRect() : null;
    const ujungBawah = !bawah || bawah.bottom <= kotakGeser.bottom + 1;
    const ujungKanan = !terakhir || terakhir.getBoundingClientRect().right <= kotakX.right + 1;
    const judul = d.querySelector(".titlebar").getBoundingClientRect();
    const judulTetap = Math.abs(judul.top - kotakApp.top) <= 1;
    const bisaKlik = (node) => {
      if (!node) {
        return false;
      }
      const k = node.getBoundingClientRect();
      const atas = d.elementFromPoint(k.left + k.width / 2, k.top + k.height / 2);
      return !!atas && (atas === node || node.contains(atas));
    };
    const minBisa = bisaKlik(d.getElementById("win-min"));
    const menuBisa = bisaKlik(d.getElementById("menu-button"));
    const hosts = d.querySelector(".hosts-keadaan");
    // Blok hosts hanya-baca tidak selalu ada di perlengkapan uji ini; kalau
    // tidak ada, keadaan ketiga katalog sudah diuji di berkas uji tersendiri.
    const hostsBisa = hosts ? bisaKlik(hosts) : true;
    ok("zoom 150 persen di 860x560: seluruh isi terjangkau dan tombol judul, menu, blok hosts tetap bisa diklik",
      ujungBawah && ujungKanan && judulTetap && minBisa && menuBisa && hostsBisa,
      "viewport 573x373, geser " + (geserX ? "x" : "-") + (geserY ? "y" : "-") +
        " di " + (penggeser ? penggeser.className : "tidak ada") +
        ", bawah " + (ujungBawah ? "ya" : "TIDAK") +
        ", kanan " + (ujungKanan ? "ya" : "TIDAK") +
        ", judul tetap " + (judulTetap ? "ya" : "TIDAK") +
        ", klik min/menu " + (minBisa ? "y" : "n") + (menuBisa ? "y" : "n") +
        ", blok hosts " + (hosts ? (hostsBisa ? "bisa" : "TIDAK") : "tidak ada di perlengkapan") +
        ", geser mendatar di " + (xPenggeser ? xPenggeser.className : "tidak ada"));
    f.remove();
  }

  // Spanduk Administrator menutupi baris situs: diukur pada tiga ukuran yang
  // dilaporkan penguji. Setelah digulir penuh, baris terakhir harus berada di
  // atas spanduk, bukan di bawahnya.
  {
    const ukuran = [
      { nama: "860x528 (100%)", w: 860, h: 528 },
      { nama: "853x480 (150%)", w: 569, h: 320 },
      { nama: "640x360 (200%)", w: 320, h: 180 },
    ];
    const hasil = [];
    for (const ukuranIni of ukuran) {
      const f = document.createElement("iframe");
      f.width = ukuranIni.w;
      f.height = ukuranIni.h;
      f.src = location.pathname + "?sites=12";
      document.body.appendChild(f);
      await new Promise((resolve) => { f.onload = resolve; });
      await wait(700);
      const d = f.contentWindow.document;
      const app = d.querySelector(".app");
      const baris = [...d.querySelectorAll("#site-list .site-row")];
      const terakhir = baris[baris.length - 1];
      let penggeser = terakhir ? terakhir.parentElement : null;
      while (penggeser && penggeser !== app && !(() => {
        const st = f.contentWindow.getComputedStyle(penggeser);
        return penggeser.scrollHeight > penggeser.clientHeight &&
          (st.overflowY === "auto" || st.overflowY === "scroll");
      })()) {
        penggeser = penggeser.parentElement;
      }
      if (penggeser) {
        penggeser.scrollTop = penggeser.scrollHeight;
      }
      await wait(150);
      const spanduk = d.getElementById("banner");
      const kotakSpanduk = spanduk && !spanduk.hidden ? spanduk.getBoundingClientRect() : null;
      const kotakBaris = terakhir ? terakhir.getBoundingClientRect() : null;
      const tumpang = kotakSpanduk && kotakBaris
        ? Math.max(0, Math.round(kotakBaris.bottom - kotakSpanduk.top))
        : 0;
      const gaya = penggeser ? f.contentWindow.getComputedStyle(penggeser) : null;
      hasil.push({
        nama: ukuranIni.nama,
        tumpang,
        spasi: f.contentWindow.getComputedStyle(d.documentElement).getPropertyValue("--banner-space").trim(),
        wadah: penggeser ? penggeser.className : "tidak ada",
        pad: gaya ? gaya.paddingBottom : "-",
        tinggiSpanduk: kotakSpanduk ? Math.round(kotakSpanduk.height) : 0,
      });
      f.remove();
    }
    ok("spanduk Administrator tidak menutupi baris situs pada tiga ukuran",
      hasil.every((item) => item.tumpang <= 0),
      hasil
        .map((item) => item.nama + ": " + item.tumpang + "px, spasi " + item.spasi +
          ", wadah " + item.wadah + ", pad " + item.pad + ", spanduk " + item.tinggiSpanduk)
        .join(" | "));
  }

  // Tombol maximize harus berubah menjadi Restore saat jendela maximize, juga
  // saat maximize datang dari luar tombol ini (klik ganda bilah judul atau
  // tombol restore bawaan Windows).
  {
    const f = await frame("mysql=1");
    const w = f.contentWindow;
    const d = w.document;
    await wait(500);
    const asli = w.__TAURI_INTERNALS__.invoke;
    let maxSim = false;
    w.__TAURI_INTERNALS__.invoke = async (cmd, args) => {
      if (cmd === "window_state") {
        return maxSim;
      }
      if (cmd === "window_action" && args && args.action === "maximize") {
        maxSim = !maxSim;
        w.dispatchEvent(new w.Event("resize"));
        return null;
      }
      return asli(cmd, args);
    };
    const tombol = d.getElementById("win-max");
    tombol.click();
    await wait(400);
    const sesudahMaximize = tombol.textContent === "\u2750" && tombol.title === "Restore" &&
      tombol.getAttribute("aria-label") === "Restore";
    tombol.click();
    await wait(400);
    const sesudahNormal = tombol.textContent === "\u25A1" && tombol.title === "Maximize";
    maxSim = true;
    w.dispatchEvent(new w.Event("resize"));
    await wait(250);
    const sesudahLuar = tombol.title === "Restore" && tombol.textContent === "\u2750";
    ok("tombol maximize berubah menjadi Restore saat maximize dan kembali saat normal",
      sesudahMaximize && sesudahNormal && sesudahLuar,
      "maximize " + (sesudahMaximize ? "ya" : "TIDAK") + ", normal " +
        (sesudahNormal ? "ya" : "TIDAK") + ", dari luar " + (sesudahLuar ? "ya" : "TIDAK"));
    w.__TAURI_INTERNALS__.invoke = asli;
    f.remove();
  }

  // Permukaan kerangka (bilah judul dan bilah status) memakai token yang sama
  // dengan SQLsan dan Pentest-san: terang #ffffff, gelap #1c1f24. Dulu Larasan
  // satu langkah lebih abu-abu, sehingga berdampingan terlihat abu-abu lawan
  // hitam.
  {
    const ukur = async (tema) => {
      const f = await frame("theme=" + tema + "&mysql=1");
      const d = f.contentDocument;
      const w = f.contentWindow;
      const ambil = (sel) => {
        const node = d.querySelector(sel);
        return node ? w.getComputedStyle(node).backgroundColor : "(tidak ada)";
      };
      const hasil = { judul: ambil(".titlebar"), status: ambil(".bottombar") };
      f.remove();
      return hasil;
    };
    const terang = await ukur("light");
    const gelap = await ukur("dark");
    const rgb = (hex) => {
      const n = parseInt(hex.slice(1), 16);
      return "rgb(" + ((n >> 16) & 255) + ", " + ((n >> 8) & 255) + ", " + (n & 255) + ")";
    };
    // Bilah status pada tema terang sengaja transparan (menampilkan latar
    // halaman), jadi yang dibandingkan adalah bilah judul di kedua tema.
    ok("permukaan kerangka memakai token yang sama dengan dua aplikasi lain",
      terang.judul === rgb("#ffffff") && gelap.judul === rgb("#1c1f24"),
      "terang " + terang.judul + ", gelap " + gelap.judul +
        ", bilah status " + terang.status + " / " + gelap.status);
  }

  // Bilah judul harus bisa dipakai menggeser jendela, dan tombolnya tidak ikut
  // menyeret. Pemilik melaporkan jendela tidak bisa dipindahkan di Windows,
  // jadi geser diminta eksplisit ke backend, bukan hanya lewat penanda
  // data-tauri-drag-region.
  {
    const f = await frame("mysql=1");
    const w = f.contentWindow;
    const d = w.document;
    await wait(400);
    const seret = () => w.__CALLS__.filter((c) => c.cmd === "window_action" && c.args.action === "drag").length;
    const judul = d.getElementById("window-title");
    w.__CALLS__.length = 0;
    judul.dispatchEvent(new w.PointerEvent("pointerdown", { bubbles: true, button: 0 }));
    await wait(80);
    const seretDariJudul = seret();
    w.__CALLS__.length = 0;
    d.getElementById("win-min").dispatchEvent(new w.PointerEvent("pointerdown", { bubbles: true, button: 0 }));
    await wait(80);
    const seretDariTombol = seret();
    w.__CALLS__.length = 0;
    judul.dispatchEvent(new w.MouseEvent("dblclick", { bubbles: true }));
    await wait(120);
    const klikGanda = w.__CALLS__.some((c) => c.cmd === "window_action" && c.args.action === "maximize");
    ok("bilah judul menggeser jendela dan tombolnya tidak ikut menyeret",
      seretDariJudul === 1 && seretDariTombol === 0 && klikGanda,
      "seret dari judul " + seretDariJudul + ", dari tombol " + seretDariTombol +
        ", klik ganda maximize " + (klikGanda ? "ya" : "TIDAK"));
    f.remove();
  }

  const lebarFrame = document.createElement("iframe");
  lebarFrame.width = 1440;
  lebarFrame.height = 900;
  lebarFrame.src = location.pathname + "?mysql=1&sites=12";
  document.body.appendChild(lebarFrame);
  await new Promise((resolve) => { lebarFrame.onload = resolve; });
  await wait(1100);
  const lebarDoc = lebarFrame.contentWindow.document;
  const lebarDe = lebarDoc.documentElement;
  const sakelar = [...lebarDoc.querySelectorAll("#service-list .toggle")];
  const semuaDiDalam = sakelar.length > 0 && sakelar.every((node) => {
    const kotak = node.getBoundingClientRect();
    return kotak.right <= lebarFrame.contentWindow.innerWidth && kotak.width > 0;
  });
  ok("tata letak lebar: tidak ada gulir mendatar dan semua sakelar service terlihat",
    lebarDe.scrollWidth === lebarDe.clientWidth && semuaDiDalam,
    "scroll " + lebarDe.scrollWidth + "/" + lebarDe.clientWidth + ", sakelar " + sakelar.length);
  lebarFrame.remove();

  // Jendela minimum 860x560: kolom tindakan baris ngrok ("Install ngrok...
  // Set token... no token") harus utuh, bisa diklik, dan tidak bertumpuk dengan
  // kolom sakelar. Baris itu yang paling lebar, jadi ia yang menentukan.
  {
    const sempitFrame = document.createElement("iframe");
    sempitFrame.width = 860 + 4;
    sempitFrame.height = 560 + 4;
    sempitFrame.src = location.pathname + "?web=nginx";
    document.body.appendChild(sempitFrame);
    await new Promise((resolve) => { sempitFrame.onload = resolve; });
    await wait(1100);
    const sempitDoc = sempitFrame.contentWindow.document;
    const sempitWin = sempitFrame.contentWindow;
    const barisNgrok = [...sempitDoc.querySelectorAll("#service-list .svc")]
      .find((row) => row.textContent.includes("ngrok"));
    const aksi = barisNgrok ? barisNgrok.querySelector(".svc-actions") : null;
    const penanda = barisNgrok ? barisNgrok.querySelector(".toggle-none, .toggle") : null;
    const kotakAksi = aksi ? aksi.getBoundingClientRect() : null;
    const kotakPenanda = penanda ? penanda.getBoundingClientRect() : null;
    const tombolAksi = aksi ? [...aksi.querySelectorAll("button")] : [];
    const tombolUtuh = tombolAksi.length >= 2 && tombolAksi.every((node) => {
      const kotak = node.getBoundingClientRect();
      return kotak.width > 0 && kotak.right <= sempitWin.innerWidth && kotak.height > 0;
    });
    ok("tata letak 860: tindakan baris ngrok utuh dan tidak bertumpuk dengan kolom sakelar",
      !!kotakAksi && !!kotakPenanda && tombolUtuh && kotakAksi.right <= kotakPenanda.left,
      (kotakAksi ? "aksi " + Math.round(kotakAksi.left) + "-" + Math.round(kotakAksi.right) : "tidak ada aksi") +
        ", penanda mulai " + (kotakPenanda ? Math.round(kotakPenanda.left) : "?") +
        ", tombol " + tombolAksi.length + ", utuh " + tombolUtuh);
    sempitFrame.remove();
  }

  // Lebar menengah: dua kolom hanya boleh dipakai kalau kedua kolom benar-benar
  // muat. Dulu media query mulai 1200 px, padahal baris situs minimal 578 px
  // dan kolom kanan 700 px, jadi di 1200-1365 px kolom situs melimpah ke kanan
  // dan menimpa kartu Services (klik di kartu bisa mengenai ikon situs).
  for (const lebarUji of [1200, 1280, 1366, 1400, 1440, 1600]) {
    const f = document.createElement("iframe");
    // Bingkai iframe memakan 4 px, jadi lebarnya dilebihkan supaya viewport
    // isinya benar-benar selebar yang diuji (media query memakai viewport).
    f.width = lebarUji + 4;
    f.height = 900;
    f.src = location.pathname + "?mysql=1&sites=12";
    document.body.appendChild(f);
    await new Promise((resolve) => { f.onload = resolve; });
    await wait(700);
    const d = f.contentWindow.document;
    const de = d.documentElement;
    const lebarIsi = f.contentWindow.innerWidth;
    const kartu = d.querySelector(".services-block");
    const kotakKartu = kartu ? kartu.getBoundingClientRect() : null;
    const barisSitus = [...d.querySelectorAll("#site-list .site-row")];
    // Tumpang tindih harus pada kedua sumbu: baris situs di atas kartu Services
    // (satu kolom) bukan tumpang tindih, sedangkan baris yang melimpah ke kanan
    // sampai masuk kartu itu memang tumpang tindih.
    const tumpang = barisSitus.filter((row) => {
      const k = row.getBoundingClientRect();
      return !!kotakKartu && k.width > 0 &&
        k.right > kotakKartu.left + 0.5 && k.left < kotakKartu.right - 0.5 &&
        k.bottom > kotakKartu.top + 0.5 && k.top < kotakKartu.bottom - 0.5;
    }).length;
    const keluar = [...barisSitus, d.querySelector(".sites-block"), kartu, d.querySelector(".dashboard")]
      .filter((node) => {
        if (!node) return false;
        const k = node.getBoundingClientRect();
        return k.width > 0 && (k.right > lebarIsi + 0.5 || k.left < -0.5);
      }).length;
    // Titik yang dulu bertabrakan: di dalam judul kartu Services, klik harus
    // mengenai elemen Services, bukan baris situs di lapisan atas.
    const judul = d.querySelector(".services-block .section-title, .services-block h2");
    let titik = "tidak ada judul";
    if (judul) {
      const k = judul.getBoundingClientRect();
      const el = d.elementFromPoint(Math.round(k.left + 8), Math.round(k.top + k.height / 2));
      titik = el ? (el.closest(".services-block") ? "services" : (el.className || el.tagName)) : "null";
    }
    const geser = de.scrollWidth !== de.clientWidth;
    // Kelonggaran baris situs: kebutuhan minimum = 104 + 126 + 104 + 52 + 68 +
    // 60 (kolom) + lima celah 12 + padding 8 = 582 px. Angka ini berasal dari
    // grid-template-columns di styles.css, bukan ditebak.
    const kebutuhanBaris = 582;
    const blokSitus = d.querySelector(".sites-block");
    const tersedia = blokSitus ? Math.round(blokSitus.getBoundingClientRect().width) : 0;
    const kelonggaran = tersedia - kebutuhanBaris;
    // Angka pendukung supaya hitungannya bisa diperiksa ulang: lebar kolom
    // Services, celah antarkolom, dan padding dashboard.
    const blokService = d.querySelector(".services-block");
    const lebarService = blokService ? Math.round(blokService.getBoundingClientRect().width) : 0;
    const gayaDashboard = d.defaultView.getComputedStyle(d.querySelector(".dashboard"));
    const celah = Math.round(parseFloat(gayaDashboard.columnGap || "0"));
    const paddingKiri = Math.round(parseFloat(gayaDashboard.paddingLeft || "0"));
    const paddingKanan = Math.round(parseFloat(gayaDashboard.paddingRight || "0"));
    ok("lebar " + lebarUji + " px: tidak ada tumpang tindih dan tidak ada gulir mendatar",
      tumpang === 0 && keluar === 0 && !geser && titik === "services" &&
        Math.abs(lebarIsi - lebarUji) <= 1 &&
        (lebarUji < 1400 || kelonggaran >= 40),
      "viewport " + lebarIsi + ", tumpang " + tumpang + ", keluar " + keluar +
        ", gulir " + de.scrollWidth + "/" + de.clientWidth + ", titik " + titik +
        ", kolom situs " + tersedia + " px, kolom services " + lebarService +
        " px, celah " + celah + " px, padding " + (paddingKiri + paddingKanan) +
        " px, kebutuhan " + kebutuhanBaris + " px, kelonggaran " + kelonggaran + " px");
    f.remove();
  }

  // Papan ketik: menu terbuka tidak boleh membiarkan Tab membuang fokus ke body
  // atau ke tombol jendela di bawah menu yang masih tergambar.
  const kbFrame = await frame("");
  const kbDoc = kbFrame.contentWindow.document;
  const kbMenuBtn = kbDoc.getElementById("menu-button");
  const tekan = (doc, win, key, opsi) => {
    const ev = new win.KeyboardEvent("keydown", Object.assign({ key, bubbles: true, cancelable: true }, opsi || {}));
    (doc.activeElement || doc.body).dispatchEvent(ev);
    return ev;
  };
  kbMenuBtn.focus();
  kbMenuBtn.click();
  await wait(250);
  const kbMenu = kbDoc.getElementById("menu");
  const menuTergambar = !kbMenu.classList.contains("hidden") && !kbMenu.hidden;
  tekan(kbDoc, kbFrame.contentWindow, "Tab");
  await wait(150);
  const menuSesudahTab = !kbMenu.classList.contains("hidden") && !kbMenu.hidden;
  const fokusSesudahTab = kbDoc.activeElement;
  const fokusDiBody = !fokusSesudahTab || fokusSesudahTab === kbDoc.body;
  const fokusDiTombolJendela = !!fokusSesudahTab &&
    /minimize|maximize|restore|close-window|window-close/i.test(fokusSesudahTab.id || "") ||
    !!fokusSesudahTab && fokusSesudahTab.closest && !!fokusSesudahTab.closest(".window-controls");
  ok("menu: Tab menutup menu dan tidak berhenti di body atau tombol jendela",
    menuTergambar && !menuSesudahTab && !fokusDiBody && !fokusDiTombolJendela,
    "menu tergambar " + menuTergambar + ", sesudah Tab " + menuSesudahTab +
      ", fokus " + (fokusSesudahTab ? (fokusSesudahTab.id || fokusSesudahTab.tagName) : "null"));
  // Escape menutup menu yang masih tergambar walaupun fokus sudah keluar.
  kbMenuBtn.click();
  await wait(200);
  kbDoc.body.focus();
  tekan(kbDoc, kbFrame.contentWindow, "Escape");
  await wait(150);
  ok("menu: Escape menutup menu walau fokus sudah di luar menu",
    kbMenu.classList.contains("hidden") || kbMenu.hidden,
    "kelas " + kbMenu.className);
  kbFrame.remove();

  // Papan ketik: 40 Tab di dialog New site tidak boleh keluar ke body.
  const dlgFrame = await frame("");
  const dlgDoc = dlgFrame.contentWindow.document;
  dlgDoc.getElementById("btn-new-site").click();
  await wait(400);
  let keluar = 0;
  let urutan = [];
  for (let i = 0; i < 40; i += 1) {
    tekan(dlgDoc, dlgFrame.contentWindow, "Tab");
    await wait(10);
    const aktif = dlgDoc.activeElement;
    const nama = aktif ? (aktif.id || aktif.getAttribute("aria-label") || aktif.tagName) : "null";
    urutan.push(nama);
    if (!aktif || aktif === dlgDoc.body) {
      keluar += 1;
    }
  }
  const dialogTerbuka = dlgDoc.getElementById("dialog").open;
  ok("dialog New site: 40 Tab tidak pernah keluar ke body",
    dialogTerbuka && keluar === 0,
    "keluar " + keluar + " kali, urutan awal " + urutan.slice(0, 6).join(" > "));
  ok("dialog punya nama aksesibel",
    dlgDoc.getElementById("dialog").getAttribute("aria-labelledby") === "dialog-title",
    "aria-labelledby=" + dlgDoc.getElementById("dialog").getAttribute("aria-labelledby"));
  tekan(dlgDoc, dlgFrame.contentWindow, "Escape");
  await wait(200);
  dlgFrame.remove();

  // Panel non-modal: punya nama, menerima fokus, dan Escape menutupnya.
  const pnlFrame = await frame("");
  const pnlDoc = pnlFrame.contentWindow.document;
  pnlDoc.getElementById("menu-button").click();
  await wait(200);
  const pnlTools = [...pnlDoc.querySelectorAll("#menu .menu-item")]
    .find((node) => node.querySelector(".label") && node.querySelector(".label").textContent === "Tools");
  if (pnlTools) pnlTools.dispatchEvent(new MouseEvent("mouseenter", { bubbles: false }));
  await wait(200);
  const pnlComp = [...pnlDoc.querySelectorAll("#menu .menu-item")]
    .find((node) => node.querySelector(".label") && node.querySelector(".label").textContent === "Components...");
  if (pnlComp) pnlComp.click();
  await wait(400);
  const pnl = pnlDoc.getElementById("panel");
  const pnlFokus = pnlDoc.activeElement === pnl;
  const pnlNama = pnl.getAttribute("role") === "dialog" && pnl.getAttribute("aria-labelledby") === "panel-title";
  tekan(pnlDoc, pnlFrame.contentWindow, "Escape");
  await wait(200);
  const pnlTertutup = pnl.classList.contains("hidden");
  ok("panel: punya nama, menerima fokus, dan Escape menutupnya",
    pnlNama && pnlFokus && pnlTertutup,
    "nama " + pnlNama + ", fokus " + pnlFokus + ", tertutup " + pnlTertutup);
  pnlFrame.remove();

  // Popover pembaruan: peringatan "aplikasi akan ditutup" harus terlihat tanpa
  // interaksi, bukan hanya di tooltip tombol.
  const upFrame = await frame("");
  const upDoc = upFrame.contentWindow.document;
  const upBtn = upDoc.getElementById("update-button") || upDoc.getElementById("btn-update");
  let upCatatan = null;
  if (upBtn) {
    upBtn.click();
    await wait(300);
    upCatatan = upDoc.getElementById("update-note");
  }
  const upTeks = upCatatan ? (upCatatan.textContent || "").trim() : "";
  const upTerlihat = !!upCatatan && !upCatatan.hidden && upCatatan.getBoundingClientRect().height > 0;
  ok("pembaruan: peringatan aplikasi akan ditutup terlihat tanpa interaksi",
    upTerlihat && /closes Larasan/i.test(upTeks),
    upCatatan ? "terlihat " + upTerlihat + ", teks " + upTeks.slice(0, 60) : "tidak ada #update-note");
  upFrame.remove();

  // Pemasangan berjalan sendiri: tidak ada tombol pasang, dan keadaan "siap"
  // menjelaskan bahwa pembaruan dipasang tanpa ditekan.
  const upReadyFrame = await frame("updateready=1");
  const upReadyDoc = upReadyFrame.contentWindow.document;
  const upReadyBtn = upReadyDoc.getElementById("update-button") || upReadyDoc.getElementById("btn-update");
  let upPasang = null;
  let upReadyTeks = "";
  if (upReadyBtn) {
    upReadyBtn.click();
    await wait(400);
    upPasang = [...upReadyDoc.querySelectorAll("#update-popover button")].find(
      (b) => /^install now$/i.test((b.textContent || "").trim()) && !b.hidden,
    );
    const status = upReadyDoc.getElementById("update-status");
    upReadyTeks = status ? (status.textContent || "").trim() : "";
  }
  ok("pembaruan: tidak ada tombol Install now di popover",
    !upPasang,
    upPasang ? upPasang.textContent : "tidak ada");
  ok("pembaruan: keadaan siap menjelaskan pemasangan otomatis",
    /installs automatically|installs when you close/i.test(upReadyTeks),
    upReadyTeks.slice(0, 80));
  upReadyFrame.remove();

  // Zoom: naik sampai batas lalu Ctrl+0 mengembalikan ke 100 persen. Nilai
  // dikirim ke backend (set_ui_zoom), jadi bisa diperiksa dari panggilannya.
  const zoomFrame = await frame("");
  const zoomWin = zoomFrame.contentWindow;
  const zoomDoc = zoomFrame.contentWindow.document;
  const tekanZoom = (key) => {
    const ev = new zoomWin.KeyboardEvent("keydown", {
      key,
      ctrlKey: true,
      bubbles: true,
      cancelable: true,
    });
    (zoomDoc.activeElement || zoomDoc.body).dispatchEvent(ev);
  };
  for (let i = 0; i < 12; i += 1) {
    tekanZoom("+");
    await wait(15);
  }
  const panggilanZoom = () =>
    (zoomWin.__CALLS__ || []).filter((c) => c && c.cmd === "set_ui_zoom");
  const tertinggi = panggilanZoom().reduce(
    (maks, c) => Math.max(maks, Number(c.args && c.args.scale)),
    0,
  );
  ok("zoom: perbesaran berhenti di batas dan tidak melewatinya",
    tertinggi > 1 && tertinggi <= 1.5,
    "skala tertinggi " + tertinggi);
  tekanZoom("0");
  await wait(30);
  const terakhir = panggilanZoom().pop();
  ok("zoom: Ctrl+0 mengembalikan ke 100 persen",
    !!terakhir && Number(terakhir.args && terakhir.args.scale) === 1,
    terakhir ? "skala " + terakhir.args.scale : "tidak ada panggilan");
  // Menu menyediakan reset satu tindakan.
  const zoomMenuBtn = zoomDoc.getElementById("menu-button");
  zoomMenuBtn.click();
  await wait(200);
  const resetItem = [...zoomDoc.querySelectorAll("#menu .menu-item")].find(
    (node) => node.querySelector(".label") &&
      /Reset zoom/i.test(node.querySelector(".label").textContent || ""),
  );
  ok("zoom: menu punya tombol reset ke 100 persen",
    !!resetItem,
    resetItem ? resetItem.querySelector(".label").textContent : "tidak ada item");
  zoomFrame.remove();

  // Banner tidak boleh menggeser isi: ia melayang, bukan mengambil ruang alur.
  const bsFrame = await frame("");
  const bsDoc = bsFrame.contentWindow.document;
  const bsJudul = bsDoc.querySelector(".page-title");
  const bsDashboard = bsDoc.querySelector(".dashboard");
  const ySebelum = bsJudul.getBoundingClientRect().top;
  const tinggiSebelum = bsDashboard.getBoundingClientRect().height;
  const bsBanner = bsDoc.getElementById("banner");
  bsBanner.hidden = false;
  bsDoc.getElementById("banner-text").textContent =
    "Uji: banner yang muncul tidak boleh menggeser isi halaman.";
  await wait(80);
  const ySesudah = bsJudul.getBoundingClientRect().top;
  const tinggiSesudah = bsDashboard.getBoundingClientRect().height;
  ok("banner tidak menggeser isi halaman",
    Math.abs(ySesudah - ySebelum) < 1 && Math.abs(tinggiSesudah - tinggiSebelum) < 1,
    "judul " + ySebelum + " -> " + ySesudah + ", dashboard " + Math.round(tinggiSebelum) +
      " -> " + Math.round(tinggiSesudah));
  bsFrame.remove();

  const merekFrame = await frame("nosites=1");
  const merekDoc = merekFrame.contentWindow.document;
  const merekLogo = merekDoc.querySelector(".first-logo");
  ok("layar sambutan menampilkan ikon aplikasi",
    !!merekLogo &&
      (merekLogo.getAttribute("src") || "").endsWith("icon.png") &&
      merekLogo.naturalWidth > 0,
    merekLogo ? merekLogo.getAttribute("src") + " " + merekLogo.naturalWidth + "px" : "tidak ada .first-logo");
  const merekMenu = merekDoc.querySelector(".mark");
  const latarMenu = merekMenu ? merekDoc.defaultView.getComputedStyle(merekMenu).backgroundImage : "";
  ok("penanda merek memakai berkas ikon resmi",
    latarMenu.indexOf("icon.png") >= 0 && latarMenu.indexOf("data:image/svg") < 0,
    latarMenu.slice(0, 90));
  const chipJudul = merekDoc.querySelector(".title-icon");
  const latarChip = chipJudul ? merekDoc.defaultView.getComputedStyle(chipJudul).backgroundImage : "";
  ok("chip judul jendela memakai ikon yang sama, bukan kotak warna",
    latarChip.indexOf("icon.png") >= 0,
    latarChip.slice(0, 90));
  const judulGeser = merekDoc.getElementById("window-title");
  const barGeser = merekDoc.querySelector(".titlebar");
  ok("judul jendela adalah daerah geser",
    !!barGeser && barGeser.hasAttribute("data-tauri-drag-region") &&
      !!judulGeser && judulGeser.hasAttribute("data-tauri-drag-region"),
    barGeser && judulGeser
      ? "bar=" + barGeser.hasAttribute("data-tauri-drag-region") + " judul=" + judulGeser.hasAttribute("data-tauri-drag-region")
      : "elemen tidak ada");
  const tepiTimur = merekDoc.querySelector(".resize-edge.e");
  if (tepiTimur) {
    tepiTimur.dispatchEvent(new merekFrame.contentWindow.PointerEvent("pointerdown", { bubbles: true, button: 0 }));
    await wait(150);
  }
  const geserCall = (merekFrame.contentWindow.__CALLS__ || [])
    .filter((c) => c && c.cmd === "plugin:window|start_resize_dragging")
    .pop();
  ok("tepi jendela memanggil start_resize_dragging",
    !!geserCall && geserCall.args && geserCall.args.value === "East",
    geserCall ? "value=" + (geserCall.args && geserCall.args.value) : "tidak ada panggilan");
  merekFrame.remove();

  const s2EmptyFrame = await frame("nosites=1");
  const s2EmptyDoc = s2EmptyFrame.contentWindow.document;
  const s2First = [...s2EmptyDoc.querySelectorAll(".first-step")];
  ok("pertama kali: tiga langkah panduan, bukan daftar kosong",
    s2First.length === 3 && s2EmptyDoc.getElementById("site-head").classList.contains("hidden") &&
      s2EmptyDoc.querySelectorAll("#site-list .site-row").length === 0,
    s2First.length + " langkah");
  // Panduan harus berada SEBELUM blok Services, bukan di dalam blok situs di
  // bawahnya: di jendela minimum 860x560 blok Services mendorong panduan ke
  // bawah lipatan (diukur di bagian tata letak 860x560).
  const s2Panduan = s2EmptyDoc.querySelector(".first-run");
  const s2Services = s2EmptyDoc.querySelector(".services-block");
  ok("pertama kali: panduan berdiri sebelum blok Services",
    !!s2Panduan && !!s2Services && s2Panduan.parentElement === s2EmptyDoc.getElementById("dashboard") &&
      !!(s2Panduan.compareDocumentPosition(s2Services) & Node.DOCUMENT_POSITION_FOLLOWING),
    s2Panduan && s2Services
      ? "induk " + s2Panduan.parentElement.className + ", sesudah panduan: " + s2Services.className
      : "tidak ada panduan atau blok Services");
  ok("pertama kali: langkahnya web server, PHP, lalu situs pertama",
    s2First[0].textContent.includes("web server") && s2First[1].textContent.includes("PHP") &&
      s2First[2].textContent.includes("first site") &&
      !!s2EmptyDoc.querySelector(".first-step .link-btn"),
    s2First.map((node) => node.querySelector("strong").textContent).join(" | "));
  s2EmptyFrame.remove();

  // Backup dari panel Database: tombol Back up now memakai database yang
  // dilaporkan engine, bukan nama yang diketik ulang.
  await openPath(document, ["Tools", "Database..."]);
  const backupButton = [...document.querySelectorAll("#panel-body .link-btn")].find((node) => node.textContent === "Back up MariaDB now");
  const backupBefore = window.__CALLS__.filter((call) => call.cmd === "backup_now").length;
  if (backupButton) {
    backupButton.click();
    await wait(400);
  }
  const backupCall = window.__CALLS__.filter((call) => call.cmd === "backup_now").pop();
  ok("Database: tombol Back up MariaDB now membuat backup database yang dipakai",
    !!backupButton && backupCall && backupCall.args.engine === "mysql" && backupCall.args.database === "larasan" &&
      window.__CALLS__.filter((call) => call.cmd === "backup_now").length === backupBefore + 1,
    JSON.stringify(backupCall && backupCall.args));
  ok("Database: hasil backup disebut di banner",
    document.getElementById("banner").textContent.includes("Backup written"),
    document.getElementById("banner").textContent.slice(0, 60));
  // PostgreSQL punya tombol backup sendiri. Tanpa database contohnya, tombolnya
  // mati dan panel mengatakan sebabnya - bukan tombol hidup yang tidak
  // melakukan apa pun.
  const pgTombol = [...document.querySelectorAll("#panel-body .link-btn")]
    .find((node) => node.textContent === "Back up PostgreSQL now");
  ok("Database: tombol backup PostgreSQL ada dan mati saat database contohnya belum dibuat",
    !!pgTombol && pgTombol.disabled === true &&
      document.getElementById("panel-body").textContent.includes("PostgreSQL sample database has not been created yet"),
    pgTombol ? "disabled=" + pgTombol.disabled : "tombol tidak ada");

  // Dengan database contoh PostgreSQL siap, tombolnya hidup dan benar-benar
  // meminta dump PostgreSQL - bukan dump MariaDB dengan nama lain.
  {
    const pgFrame = await frame("pgready=1");
    const pgDoc = pgFrame.contentWindow.document;
    await openPath(pgDoc, ["Tools", "Database..."]);
    await wait(450);
    const tombolPg = [...pgDoc.querySelectorAll("#panel-body .link-btn")]
      .find((node) => node.textContent === "Back up PostgreSQL now");
    const sebelum = pgFrame.contentWindow.__CALLS__.filter((call) => call.cmd === "backup_now").length;
    if (tombolPg && !tombolPg.disabled) {
      tombolPg.click();
      await wait(400);
    }
    const panggilan = pgFrame.contentWindow.__CALLS__.filter((call) => call.cmd === "backup_now").pop();
    ok("Database: tombol backup PostgreSQL meminta dump engine postgres",
      !!tombolPg && tombolPg.disabled === false && !!panggilan &&
        panggilan.args.engine === "postgres" && panggilan.args.database === "larasan" &&
        pgFrame.contentWindow.__CALLS__.filter((call) => call.cmd === "backup_now").length === sebelum + 1,
      panggilan ? JSON.stringify(panggilan.args) : "tidak ada panggilan");
    ok("Database: hasil backup PostgreSQL disebut dengan namanya",
      pgDoc.getElementById("banner").textContent.includes("PostgreSQL backup written"),
      pgDoc.getElementById("banner").textContent.slice(0, 70));

    // Nama mesin tidak boleh tercetak mentah, dan penjelasan pg_dump harus
    // tetap ada sesudah backup berhasil.
    // Kalimat "backup dari mesin lain" menyebut nama mesin lewat engineLabel:
    // sebelum diperbaiki ia tercetak "postgres" huruf kecil, sesudahnya
    // "PostgreSQL".
    // Sesudah pemulihan PostgreSQL didukung, entri itu muncul di daftar; nama
    // mesinnya tetap harus tertulis "PostgreSQL", bukan "postgres".
    const opsiMesin = [...pgDoc.querySelectorAll("#panel-body select option")].map((node) => node.textContent);
    ok("Database: nama mesin ditulis sebagai PostgreSQL, bukan postgres huruf kecil",
      opsiMesin.some((teks) => teks.includes("PostgreSQL")) &&
        !opsiMesin.some((teks) => teks.includes("· postgres ·")),
      opsiMesin.join(" | "));
    const pgStatus = [...pgDoc.querySelectorAll("#panel-body .panel-note")]
      .map((node) => node.textContent)
      .find((text) => text.includes("PostgreSQL backup written")) ?? "";
    ok("Database: penjelasan pg_dump tetap ada sesudah backup berhasil",
      pgStatus.includes("pg_dump") && pgStatus.includes("PostgreSQL backup written"),
      pgStatus.slice(0, 110));

    // Dulu daftar ini TIDAK menawarkan dump PostgreSQL karena pemulihannya
    // belum ada. Sekarang pemulihan PostgreSQL didukung, jadi entri itu harus
    // benar-benar muncul di daftar - bukan hanya dibaca dari kode.
    ok("Database: dump PostgreSQL ditawarkan untuk dipulihkan",
      opsiMesin.some((teks) => teks.includes("postgres-2026-12-18.sql") && teks.includes("PostgreSQL")),
      opsiMesin.join(" | "));
    pgFrame.remove();
  }

  document.getElementById("panel-close").click();
  await wait(150);

  // Bar bawah hilang; aksinya pindah ke menu.
  ok("bar bawah diganti ringkasan halaman",
    !document.getElementById("btn-web") && !document.getElementById("btn-terminal") &&
      !document.getElementById("btn-root") && !document.getElementById("btn-database"),
    "tombol bar bawah: " + ["btn-web", "btn-terminal", "btn-root", "btn-database"].filter((id) => !!document.getElementById(id)).join(","));
  click("menu-button");
  await wait(200);
  const s2ToolLabels = [...document.querySelectorAll("#menu .menu-item .label")].map((node) => node.textContent);
  ok("menu memuat aksi yang dulu di bar bawah",
    s2ToolLabels.includes("Terminal") && s2ToolLabels.includes("Root folder") && s2ToolLabels.includes("Database..."),
    s2ToolLabels.join(","));
  document.body.click();
  await wait(150);

  // ---- Startup, SQLsan, halaman detail situs ----
  click("btn-preferences");
  await wait(400);
  const startupTitle = [...document.querySelectorAll("#panel-body .settings-title")].find((n) => n.textContent === "Startup");
  const startupBoxes = startupTitle
    ? [...startupTitle.closest(".settings-section").querySelectorAll("input[type=checkbox]")]
    : [];
  await wait(300);
  ok("Startup: dua centang terpisah dan yang pertama dibaca dari autostart()",
    !!startupTitle && startupBoxes.length === 2 && startupBoxes[0].checked === true &&
      window.__CALLS__.some((call) => call.cmd === "autostart"),
    startupBoxes.map((box) => box.id + "=" + box.checked).join(","));
  const beforeAuto = window.__CALLS__.filter((call) => call.cmd === "set_autostart").length;
  if (startupBoxes[0]) {
    startupBoxes[0].checked = false;
    startupBoxes[0].dispatchEvent(new Event("change", { bubbles: true }));
    await wait(350);
  }
  const autoCall = window.__CALLS__.filter((call) => call.cmd === "set_autostart").pop();
  ok("Startup: mengubah centang memanggil set_autostart dengan nilai barunya",
    window.__CALLS__.filter((call) => call.cmd === "set_autostart").length === beforeAuto + 1 &&
      !!autoCall && autoCall.args.enabled === false,
    JSON.stringify(autoCall && autoCall.args));
  const matrixCurrent = [...document.querySelectorAll("#panel-body .startup-matrix td.current")].map((n) => n.textContent);
  ok("Startup: tabel penjelasan menyorot satu kemungkinan yang berlaku",
    matrixCurrent.length === 1, matrixCurrent.join(" | "));
  document.getElementById("panel-close").click();
  await wait(150);

  // Halaman detail situs dibuka dari nama situs.
  const firstName = document.querySelector("#site-list .site-name");
  if (firstName) {
    firstName.click();
    await wait(400);
  }
  // C23: panel situs menyebut kapan keadaannya diperiksa, dan menyegarkan diri
  // saat jendela kembali fokus. Dua cap waktu yang berbeda membuktikan panel
  // benar-benar dibangun ulang, bukan hanya sekali saat dibuka.
  const jamDiperiksa = () =>
    (document.querySelector("#panel-body .site-detail-checked")?.textContent ?? "");
  const jamPertama = jamDiperiksa();
  await wait(1100);
  window.dispatchEvent(new Event("focus"));
  await wait(200);
  const jamKedua = jamDiperiksa();
  // C23: penyegaran harus menampilkan KEADAAN BARU, bukan hanya cap waktu baru.
  // Panel dibuka saat PHP hidup, PHP dimatikan di belakangnya, lalu jendela
  // kembali fokus. Teks panel tanpa baris cap waktu harus berubah dan memuat
  // tanda bahwa layanannya mati.
  const panelMatiFrame = await frame("phpmaticheck=1");
  const panelMatiDoc = panelMatiFrame.contentWindow.document;
  const namaSitusMati = panelMatiDoc.querySelector("#site-list .site-name");
  if (namaSitusMati) {
    namaSitusMati.click();
    await wait(500);
  }
  const isiPanelTanpaCap = () => {
    const isi = panelMatiDoc.querySelector("#panel-body");
    if (!isi) {
      return "";
    }
    const salinan = isi.cloneNode(true);
    salinan.querySelectorAll(".site-detail-checked").forEach((node) => node.remove());
    return salinan.textContent;
  };
  const teksPanelSebelum = isiPanelTanpaCap();
  // PHP dimatikan lewat tombol Stop aplikasi, dengan panel situs terbuka dan
  // TANPA memindahkan fokus jendela. Ini jalur yang dipakai penguji.
  panelMatiDoc.defaultView.__MATIKAN_PHP__ = true;
  const togglePhp = [...panelMatiDoc.querySelectorAll("#service-list .toggle")]
    .find((node) => node.getAttribute("aria-label") === "PHP service");
  if (togglePhp) {
    togglePhp.click();
  }
  await wait(1400);
  const teksPanelSesudah = isiPanelTanpaCap();
  ok("detail situs: penyegaran menampilkan keadaan baru, bukan hanya cap waktu",
    teksPanelSebelum.length > 0 && teksPanelSebelum !== teksPanelSesudah &&
      /PHP is stopped/i.test(teksPanelSesudah) && !/PHP is stopped/i.test(teksPanelSebelum),
    "berubah: " + String(teksPanelSebelum !== teksPanelSesudah) + " / sesudah: " +
      (teksPanelSesudah.match(/PHP is stopped[^.]*/) || ["tidak ada tanda mati"])[0].slice(0, 70));
  panelMatiFrame.remove();

  ok("detail situs: menyebut waktu pemeriksaan dan menyegarkan diri saat jendela fokus",
    jamPertama.startsWith("Checked at ") && jamKedua.startsWith("Checked at ") && jamPertama !== jamKedua,
    jamPertama + " -> " + jamKedua);

  const detailTitle = document.getElementById("panel-title").textContent;
  const detailActions = [...document.querySelectorAll("#panel-body .site-detail-actions .panel-btn")].map((n) => n.textContent);
  const detailCards = [...document.querySelectorAll("#panel-body .site-cards .site-card-label")].map((n) => n.textContent);
  // Tujuh kartu sejak kartu "Port", "PHP FastCGI port" (dari main) dan
  // "Public link" (dari cabang postgres-01) semuanya ada. Daftarnya ditulis
  // lengkap dan berurutan seperti yang digambar halaman, bukan dihitung: kartu
  // yang hilang harus terlihat sebagai nama yang hilang.
  ok("detail situs: dibuka dari nama situs dengan tiga aksi dan tujuh kartu",
    detailTitle === "Sites / laravel-app" && detailActions.length === 3 &&
      detailCards.join(",") === "Folder,Document root,Port,PHP FastCGI port,PHP,Public link,HTTPS",
    detailTitle + " | " + detailActions.join(",") + " | " + detailCards.join(","));

  // Nomor 7: port situs dibaca dari berkas vhost-nya, bukan dari pengaturan.
  const portCard = [...document.querySelectorAll("#panel-body .site-cards .site-card")]
    .find((box) => box.querySelector(".site-card-label")?.textContent === "Port");
  const portValue = portCard?.querySelector(".site-card-value")?.textContent ?? "";
  const portHint = portCard?.querySelector(".site-card-hint")?.textContent ?? "";
  ok("detail situs: kartu Port menyebut port dan berkas vhostnya",
    portValue === "80" && portHint.includes("apache-laravel-app.conf"),
    portValue + " | " + portHint);

  // Port layanan: angka yang tertulis di konfigurasi, bukan angka pengaturan.
  const bedaFrame = await frame("portaktif=beda");
  const bedaDoc = bedaFrame.contentWindow.document;
  const bedaRow = [...bedaDoc.querySelectorAll("#service-list .svc")]
    .find((row) => row.textContent.includes("Apache"));
  const bedaChips = bedaRow ? [...bedaRow.querySelectorAll(".port-chip")].map((chip) => chip.textContent) : [];
  const bedaNote = bedaDoc.querySelector("#service-list .svc-port-beda")?.textContent ?? "";
  ok("layanan: chip port memakai port konfigurasi, bukan port pengaturan",
    bedaChips.join("/") === "8081/443" && /Preferences ask for port 80/.test(bedaNote) &&
      bedaNote.includes("8081"),
    bedaChips.join("/") + " | " + bedaNote);
  const bedaSiteName = bedaDoc.querySelector("#site-list .site-name");
  if (bedaSiteName) {
    bedaSiteName.click();
    await wait(500);
  }
  const bedaSiteWarning = bedaDoc.querySelector("#panel-body .site-detail-warning")?.textContent ?? "";
  ok("detail situs: port yang berbeda dari pengaturan ditandai jelas",
    /Preferences ask for port 80/.test(bedaSiteWarning) && bedaSiteWarning.includes("8081"),
    bedaSiteWarning);
  bedaFrame.remove();

  const unknownFrame = await frame("portaktif=unknown");
  const unknownDoc = unknownFrame.contentWindow.document;
  const unknownRow = [...unknownDoc.querySelectorAll("#service-list .svc")]
    .find((row) => row.textContent.includes("Apache"));
  const unknownChip = unknownRow ? unknownRow.querySelector(".svc-ports .svc-port-unknown") : null;
  const unknownNote = unknownDoc.querySelector("#service-list .svc-port-beda")?.textContent ?? "";
  ok("layanan: port yang tidak terbaca ditulis unknown beserta berkas yang dicoba",
    !!unknownChip && unknownChip.textContent === "unknown" &&
      unknownChip.title.includes("httpd.conf") && unknownNote.includes("httpd.conf") &&
      !unknownNote.includes("port 80"),
    (unknownChip ? unknownChip.textContent + " / " + unknownChip.title : "tidak ada chip") + " | " + unknownNote);
  const unknownSiteName = unknownDoc.querySelector("#site-list .site-name");
  if (unknownSiteName) {
    unknownSiteName.click();
    await wait(500);
  }
  const unknownPortCard = [...unknownDoc.querySelectorAll("#panel-body .site-cards .site-card")]
    .find((box) => box.querySelector(".site-card-label")?.textContent === "Port");
  const unknownPortValue = unknownPortCard?.querySelector(".site-card-value")?.textContent ?? "";
  const unknownPortHint = unknownPortCard?.querySelector(".site-card-hint")?.textContent ?? "";
  ok("detail situs: port yang tidak terbaca ditulis unknown, bukan angka pengaturan",
    unknownPortValue === "unknown" && unknownPortHint.includes("apache-laravel-app.conf"),
    unknownPortValue + " | " + unknownPortHint);
  unknownFrame.remove();
  // Kalimat kartu PHP harus tetap benar sebelum dan sesudah versi per situs
  // ada: tidak boleh mengklaim versi per situs belum tersedia.
  const phpCard = [...document.querySelectorAll("#panel-body .site-cards .site-card")]
    .find((box) => box.querySelector(".site-card-label")?.textContent === "PHP");
  const phpHint = phpCard?.querySelector(".site-card-hint")?.textContent ?? "";
  ok("detail situs: keterangan PHP tidak mengklaim ketersediaan versi per situs",
    phpHint === "PHP version for this site.",
    phpHint);
  // Dulu kartu PHP hanya teks baca-saja. Sekarang pengalih versi per situs
  // ada, dan daftar versinya harus berasal dari backend (komponen PHP yang
  // terpasang), bukan dikarang di UI.
  const phpPicker = document.querySelector("#panel-body .site-cards .site-php-picker select");
  const phpPickerOptions = phpPicker ? [...phpPicker.options].map((o) => o.value) : [];
  ok("detail situs: PHP punya pengalih versi dengan daftar dari backend",
    !!phpPicker && phpPickerOptions.length > 0 &&
      phpPickerOptions.every((versi) => /^\d+\.\d+/.test(versi)),
    phpPickerOptions.join(","));
  if (phpPicker && phpPickerOptions.length > 1) {
    // Pilih versi yang BERBEDA dari yang tertulis di kepala kartu sekarang.
    // Tanpa ini, mengganti ke versi yang kebetulan sama pendeknya dengan versi
    // global membuat pemeriksaan lolos walau kepalanya memakai versi global.
    const kepalaAwal = phpPicker.closest(".site-card")?.querySelector(".site-card-value")?.textContent ?? "";
    const pendek = (versi) => versi.split(".").slice(0, 2).join(".");
    const versiLain = phpPickerOptions.find((versi) => pendek(versi) !== kepalaAwal) ?? phpPickerOptions[0];
    phpPicker.value = versiLain;
    phpPicker.dispatchEvent(new Event("change", { bubbles: true }));
    await wait(500);
    const panggilanPhp = window.__CALLS__.filter((c) => c.cmd === "set_site_php").pop();
    ok("detail situs: mengganti PHP memanggil set_site_php dengan versi yang dipilih",
      !!panggilanPhp && panggilanPhp.args.version === versiLain && !!panggilanPhp.args.name,
      JSON.stringify(panggilanPhp && panggilanPhp.args));
    // Kepala kartu dan select harus menyebut versi yang sama. Dulu kepala kartu
    // memakai versi global, jadi satu kartu bisa menyebut 8.3 di atas dan
    // 8.2.27 di bawah.
    const kartuPhp = phpPicker.closest(".site-card");
    const kepalaKartu = kartuPhp?.querySelector(".site-card-value")?.textContent ?? "";
    const statusKartu = kartuPhp?.querySelector(".php-picker-status")?.textContent ?? "";
    const versiPendekBaru = versiLain.split(".").slice(0, 2).join(".");
    const versiLama = phpPickerOptions.find((versi) => versi !== versiLain) ?? "";
    const versiPendekLama = versiLama.split(".").slice(0, 2).join(".");
    // Kepala kartu dan keterangannya tidak boleh lagi menyebut versi lama.
    // Daftar pilihan di select memang memuat semua versi terpasang, jadi
    // select-nya tidak ikut diperiksa.
    ok("detail situs: kepala kartu PHP memakai versi situs sesudah ganti",
      kepalaKartu === versiPendekBaru &&
        statusKartu.includes(versiLain) &&
        !statusKartu.includes(versiPendekLama),
      kepalaKartu + " / select " + phpPicker.value + " / status " + statusKartu);
  }
  // Jalur tanpa pembangunan ulang: sesudah change, kepala kartu harus sudah
  // menyebut versi baru SEBELUM panel dibangun ulang dari laporan sinkronisasi.
  // Di sini snapshot berikutnya sengaja gagal, jadi yang terlihat hanya hasil
  // pengendali perubahan.
  const tanpaRefreshFrame = await frame("snapshotsetelahphp=1");
  const trDoc = tanpaRefreshFrame.contentWindow.document;
  const trNama = trDoc.querySelector("#site-list .site-name");
  if (trNama) {
    trNama.click();
    await wait(900);
  }
  const trPicker = trDoc.querySelector("#panel-body .site-php-picker select");
  if (trPicker && trPicker.options.length > 1) {
    const trKartu = trPicker.closest(".site-card");
    const trKepalaAwal = trKartu?.querySelector(".site-card-value")?.textContent ?? "";
    const trPendek = (versi) => versi.split(".").slice(0, 2).join(".");
    const trLain = [...trPicker.options].map((o) => o.value).find((v) => trPendek(v) !== trKepalaAwal);
    trPicker.value = trLain;
    trPicker.dispatchEvent(new Event("change", { bubbles: true }));
    await wait(900);
    const trKepala = trKartu?.querySelector(".site-card-value")?.textContent ?? "";
    ok("detail situs: kepala kartu PHP berubah tanpa menunggu pembangunan ulang panel",
      trKepala === trPendek(trLain) && trKepala !== trKepalaAwal,
      trKepalaAwal + " -> " + trKepala + " (pilihan " + trLain + ")");
  }
  tanpaRefreshFrame.remove();

  const detailOpenBefore = window.__CALLS__.filter((call) => call.cmd === "open_url").length;
  const openBrowserBtn = [...document.querySelectorAll("#panel-body .site-detail-actions .panel-btn")]
    .find((b) => b.textContent === "Open in browser");
  if (openBrowserBtn) {
    openBrowserBtn.click();
    await wait(250);
  }
  ok("detail situs: Open in browser membuka alamat situs",
    window.__CALLS__.filter((call) => call.cmd === "open_url").length === detailOpenBefore + 1,
    window.__CALLS__.filter((call) => call.cmd === "open_url").pop()?.args.url ?? "");
  ok("detail situs: SQLsan mati dengan alasan saat MariaDB berhenti",
    (() => {
      const sqlsan = [...document.querySelectorAll("#panel-body .site-detail-actions .panel-btn")]
        .find((b) => b.textContent.startsWith("Open in SQLsan"));
      return !!sqlsan && sqlsan.disabled === true && sqlsan.title.includes("Start MariaDB");
    })(),
    "");
  // Berkas: satu tingkat, urut nama, folder dibedakan, ukuran dan waktu ubah.
  const fileRows = [...document.querySelectorAll("#panel-body .site-files .site-file")];
  const fileNames = fileRows.map((row) => row.querySelector(".site-file-name").textContent);
  const folderRow = fileRows.find((row) => row.classList.contains("is-folder"));
  const bigRow = fileRows.find((row) => row.querySelector(".site-file-name").textContent === "README.md");
  ok("Berkas: daftar satu tingkat dari list_site_files, urut seperti dikirim backend",
    fileNames.join(",") === "app/,public/,.larasan-notes.txt,index.php,README.md",
    fileNames.join(","));
  ok("Berkas: folder dibedakan dari berkas dan ukurannya terbaca",
    !!folderRow && folderRow.querySelector(".site-file-size").textContent === "folder" &&
      !!bigRow && bigRow.querySelector(".site-file-size").textContent === "2.0 MB" &&
      document.querySelector("#panel-body .site-files .site-file-name").getAttribute("title").includes("folder"),
    (folderRow ? folderRow.querySelector(".site-file-size").textContent : "tidak ada folder") + " / " +
      (bigRow ? bigRow.querySelector(".site-file-size").textContent : "tidak ada README"));
  ok("Berkas: waktu ubah tampil dan entri tanpa waktu dibiarkan kosong",
    !!bigRow && bigRow.querySelector(".site-file-time").textContent.length > 0,
    bigRow ? bigRow.querySelector(".site-file-time").textContent : "");

  // Catatan: dibaca saat halaman dibuka, disimpan lewat tombol, lalu bertanda.
  const notesInput = document.querySelector("#panel-body .site-notes");
  const notesSave = [...document.querySelectorAll("#panel-body .site-notes-actions .panel-btn")]
    .find((b) => b.textContent === "Save notes");
  const notesCalls = window.__CALLS__.filter((call) => call.cmd === "read_site_notes");
  ok("Catatan: berkas yang belum ada dibaca sebagai catatan kosong, bukan galat",
    !!notesInput && notesInput.value === "" && notesSave && notesSave.disabled === false &&
      notesCalls.length === 1 && notesCalls[0].args.name === "laravel-app",
    notesInput ? JSON.stringify(notesInput.value) : "tidak ada kotak catatan");
  if (notesInput && notesSave) {
    notesInput.value = "Deploy lewat git pull. Jangan hapus folder public.";
    notesSave.click();
    await wait(400);
  }
  const writeCall = window.__CALLS__.filter((call) => call.cmd === "write_site_notes").pop();
  const notesStatus = document.querySelector("#panel-body .site-notes-status");
  ok("Catatan: Save mengirim isi kotak catatan dan menandai waktu tersimpan",
    !!writeCall && writeCall.args.name === "laravel-app" &&
      writeCall.args.text === "Deploy lewat git pull. Jangan hapus folder public." &&
      !!notesStatus && /^Saved \d\d:\d\d$/.test(notesStatus.textContent),
    (writeCall ? writeCall.args.text.slice(0, 20) : "tidak ada write") + " / " +
      (notesStatus ? notesStatus.textContent : ""));

  // C23: penyegaran panel tidak boleh menghapus ketikan yang belum disimpan,
  // dan berkas catatan tidak dibaca ulang setiap panel dibangun ulang.
  const notesBeforeRefresh = document.querySelector("#panel-body .site-notes");
  if (notesBeforeRefresh) {
    notesBeforeRefresh.value = "Draf yang belum disimpan";
    window.dispatchEvent(new Event("focus"));
    await wait(200);
  }
  const notesAfterRefresh = document.querySelector("#panel-body .site-notes");
  const bacaCatatan = window.__CALLS__.filter((call) => call.cmd === "read_site_notes").length;
  ok("Catatan: penyegaran panel mempertahankan ketikan dan tidak membaca ulang berkasnya",
    !!notesAfterRefresh && notesAfterRefresh.value === "Draf yang belum disimpan" && bacaCatatan === 1,
    (notesAfterRefresh ? JSON.stringify(notesAfterRefresh.value) : "tidak ada kotak catatan") +
      " / baca " + String(bacaCatatan));

  // Deploy: cek Linux dan paket hosting. Kartu ini hanya memanggil perintah
  // dan menampilkan hasilnya, jadi yang diperiksa adalah panggilan yang
  // dikirim dan teks yang muncul.
  {
    const cekTombol = [...document.querySelectorAll("#panel-body .site-deploy-actions .panel-btn")]
      .find((b) => b.textContent === "Check for Linux");
    const paketTombol = [...document.querySelectorAll("#panel-body .site-deploy-actions .panel-btn")]
      .find((b) => b.textContent === "Build package");
    const alamat = document.querySelector("#panel-body .site-deploy-input");
    const statusDeploy = document.querySelector("#panel-body .site-deploy-status");
    ok("Deploy: panel situs punya tombol Check for Linux dan Build package",
      !!cekTombol && !!paketTombol && !!alamat && !!statusDeploy,
      [cekTombol ? "cek" : "tanpa cek", paketTombol ? "paket" : "tanpa paket"].join(" / "));
    ok("Deploy: Build package mati selama alamat hosting kosong",
      !!paketTombol && paketTombol.disabled === true, paketTombol ? String(paketTombol.disabled) : "");
    if (alamat) {
      alamat.value = "https://toko.example.com";
      alamat.dispatchEvent(new Event("input", { bubbles: true }));
      await wait(150);
    }
    ok("Deploy: Build package hidup sesudah alamat hosting diisi",
      !!paketTombol && paketTombol.disabled === false, paketTombol ? String(paketTombol.disabled) : "");
    if (cekTombol) {
      cekTombol.click();
      await wait(450);
    }
    const cekPanggilan = window.__CALLS__.filter((c) => c.cmd === "cek_linux").pop();
    const barisTemuan = [...document.querySelectorAll("#panel-body .site-deploy-list .site-file")];
    ok("Deploy: Check for Linux memanggil cek_linux dan menyebut jumlah berkas",
      !!cekPanggilan && cekPanggilan.args.name === "laravel-app" && !!statusDeploy &&
        statusDeploy.textContent.includes("9 file(s)"),
      (cekPanggilan ? cekPanggilan.args.name : "tidak ada panggilan") + " / " +
        (statusDeploy ? statusDeploy.textContent : ""));
    ok("Deploy: temuan tampil dengan berkas, baris, dan ejaan disk",
      barisTemuan.length === 2 &&
        barisTemuan[0].textContent.includes("app/Http/Controller.php:14") &&
        barisTemuan[0].textContent.includes("app/http/controller.php -> App/Http/Controller.php"),
      barisTemuan.map((r) => r.textContent).join(" | "));
    if (paketTombol) {
      paketTombol.click();
      await wait(550);
    }
    const paketPanggilan = window.__CALLS__.filter((c) => c.cmd === "paket_hosting").pop();
    ok("Deploy: Build package mengirim alamat hosting dan menampilkan zip hasilnya",
      !!paketPanggilan && paketPanggilan.args.name === "laravel-app" &&
        paketPanggilan.args.urlLive === "https://toko.example.com" &&
        !!statusDeploy && statusDeploy.textContent.includes("larasan-app-hosting-"),
      (paketPanggilan ? JSON.stringify(paketPanggilan.args) : "tidak ada panggilan") + " / " +
        (statusDeploy ? statusDeploy.textContent : ""));
  }

  // F3 diukur pada kontrak backend yang sebenarnya: baris hanya ada untuk
  // layanan yang punya program, jadi layanan yang tidak terpasang tidak punya
  // baris - bukan baris "not installed".
  {
    const f3Frame = await frame("");
    const f3Doc = f3Frame.contentWindow.document;
    await wait(700);
    const f3Rows = [...f3Doc.querySelectorAll("#service-list .svc")];
    const f3Nama = f3Rows.map((row) => row.querySelector(".svc-name")?.textContent ?? "").join(" | ");
    ok("layanan: keadaan bawaan memuat empat layanan terpasang dan baris ngrok yang belum terpasang",
      f3Rows.length === 5 && f3Nama.includes("Apache") && f3Nama.includes("PHP") &&
        f3Nama.includes("MariaDB") && f3Nama.includes("PostgreSQL") &&
        f3Nama.includes("ngrok") && !f3Nama.includes("Nginx"),
      f3Rows.length + " baris: " + f3Nama);
    const f3Sakelar = f3Doc.querySelectorAll("#service-list .toggle").length;
    const f3Diam = f3Doc.querySelectorAll("#service-list .toggle-none").length;
    const barisNgrokBawaan = f3Rows.find((row) => row.textContent.includes("ngrok"));
    const keteranganNgrok = barisNgrokBawaan ? barisNgrokBawaan.nextElementSibling : null;
    ok("layanan: yang tidak terpasang memakai penanda diam, bukan sakelar, dan keterangannya tidak diulang",
      f3Sakelar === 4 && f3Diam === 1 &&
        !!barisNgrokBawaan && barisNgrokBawaan.dataset.state === "not installed" &&
        (!keteranganNgrok || keteranganNgrok.className !== "svc-detail"),
      "sakelar " + f3Sakelar + ", penanda diam " + f3Diam + ", keadaan " +
        (barisNgrokBawaan ? barisNgrokBawaan.dataset.state : "?"));
    f3Frame.remove();

    // Web server yang dipilih tetapi belum terpasang: backend tidak membuat
    // spec, jadi tidak ada baris sama sekali. Ini keadaan yang harus diperbaiki.
    const nginxFrame = await frame("web=nginx");
    const nginxDoc = nginxFrame.contentWindow.document;
    await wait(700);
    const nginxRows = [...nginxDoc.querySelectorAll("#service-list .svc")];
    const nginxNama = nginxRows.map((row) => row.querySelector(".svc-name")?.textContent ?? "").join(" | ");
    const barisNginx = nginxRows.find((row) => row.textContent.includes("Nginx"));
    const pasangNginx = barisNginx
      ? [...barisNginx.querySelectorAll("button")].find((b) => b.textContent.startsWith("Install "))
      : null;
    const sakelarNginx = barisNginx ? barisNginx.querySelector(".toggle") : null;
    const diamNginx = barisNginx ? barisNginx.querySelector(".toggle-none") : null;
    ok("layanan: web server terpilih yang tidak terpasang punya baris dengan tombol pasang",
      !!barisNginx && barisNginx.dataset.state === "not installed" &&
        !!pasangNginx && pasangNginx.textContent === "Install Nginx..." &&
        !sakelarNginx && !!diamNginx,
      nginxRows.length + " baris: " + nginxNama + " / tombol " +
        (pasangNginx ? pasangNginx.textContent : "tidak ada") +
        " / sakelar " + String(!!sakelarNginx) + " / penanda " + String(!!diamNginx));
    nginxFrame.remove();
  }

  // Kartu HTTPS tidak boleh menulis "trusted" saat backend melaporkan masalah
  // sertifikat: kalimat itu salah dan pengguna mempercayainya.
  {
    const tlsFrame = await frame("tlsmasalah=1");
    const tlsDoc = tlsFrame.contentWindow.document;
    const namaTls = [...tlsDoc.querySelectorAll("#site-list .site-name")]
      .find((node) => node.textContent.includes("laravel-app"));
    if (namaTls) {
      namaTls.click();
      await wait(700);
    }
    const kartuTls = [...tlsDoc.querySelectorAll("#panel-body .site-cards .site-card")]
      .find((box) => box.querySelector(".site-card-label")?.textContent === "HTTPS");
    const nilaiTls = kartuTls ? kartuTls.querySelector(".site-card-value") : null;
    const hintTls = kartuTls ? kartuTls.querySelector(".site-card-hint") : null;
    ok("detail situs: kartu HTTPS dimulai dengan masalahnya, bukan kata On",
      !!nilaiTls && nilaiTls.textContent.includes("certificate") &&
        nilaiTls.textContent.includes("missing") &&
        nilaiTls.textContent !== "On" &&
        !nilaiTls.textContent.startsWith("On") &&
        !(kartuTls.textContent.includes("trusted by Windows")) &&
        nilaiTls.getAttribute("role") === "alert",
      (nilaiTls ? nilaiTls.textContent.slice(0, 80) : "tidak ada nilai") +
        " | hint " + (hintTls ? JSON.stringify(hintTls.textContent.slice(0, 40)) : "?"));
    tlsFrame.remove();
  }

  // F5: catatan yang belum disimpan harus terbaca sebagai belum tersimpan, dan
  // bertahan saat panel dibangun ulang (jendela kembali fokus, status layanan
  // diperbarui). Tanpa ini ketikan hilang tanpa peringatan.
  const drafF5 = document.querySelector("#panel-body .site-notes");
  const statusF5 = document.querySelector("#panel-body .site-notes-status");
  if (drafF5) {
    drafF5.value = "Klien minta salinan staging di port 8081 sebelum Jumat.";
    drafF5.dispatchEvent(new Event("input", { bubbles: true }));
    await wait(120);
  }
  ok("catatan: isi yang berbeda dari teks tersimpan ditandai Unsaved changes",
    !!statusF5 && statusF5.textContent === "Unsaved changes",
    statusF5 ? statusF5.textContent : "tidak ada status");
  window.dispatchEvent(new Event("focus"));
  await wait(250);
  const drafF5b = document.querySelector("#panel-body .site-notes");
  const statusF5b = document.querySelector("#panel-body .site-notes-status");
  ok("catatan: draf bertahan dan tetap bertanda sesudah panel dibangun ulang",
    !!drafF5b && drafF5b.value === "Klien minta salinan staging di port 8081 sebelum Jumat." &&
      !!statusF5b && statusF5b.textContent === "Unsaved changes",
    (drafF5b ? drafF5b.value.slice(0, 24) : "tidak ada kotak") + " / " +
      (statusF5b ? statusF5b.textContent : ""));

  // F5 inti: ketikan harus bertahan melewati Close lalu buka lagi. Penyegaran
  // panel sudah menyalin isi kotak, tetapi Close tidak: tanpa draf yang
  // diperbarui saat mengetik, teks kembali ke versi berkas dan hilang tanpa
  // peringatan.
  const drafSebelumTutup = document.querySelector("#panel-body .site-notes");
  if (drafSebelumTutup) {
    drafSebelumTutup.value = "Draf yang harus bertahan sesudah Close.";
    drafSebelumTutup.dispatchEvent(new Event("input", { bubbles: true }));
    await wait(80);
  }
  document.getElementById("panel-close").click();
  await wait(200);
  const namaSitusF5 = [...document.querySelectorAll("#site-list .site-name")]
    .find((node) => node.textContent.includes("laravel-app"));
  if (namaSitusF5) {
    namaSitusF5.click();
    await wait(400);
  }
  const drafSesudahBuka = document.querySelector("#panel-body .site-notes");
  const statusSesudahBuka = document.querySelector("#panel-body .site-notes-status");
  ok("catatan: ketikan bertahan sesudah Close lalu situs dibuka lagi",
    !!drafSesudahBuka && drafSesudahBuka.value === "Draf yang harus bertahan sesudah Close." &&
      !!statusSesudahBuka && statusSesudahBuka.textContent === "Unsaved changes",
    (drafSesudahBuka ? JSON.stringify(drafSesudahBuka.value) : "tidak ada kotak") + " / " +
      (statusSesudahBuka ? statusSesudahBuka.textContent : ""));

  // F8: remah "Sites" terbaca seperti jalan kembali, jadi ia harus tombol.
  const remahF8 = document.querySelector("#panel-body .site-crumb");
  const gayaRemah = remahF8 ? window.getComputedStyle(remahF8) : null;
  ok("panel situs: remah Sites adalah tombol kembali, bukan teks mati",
    !!remahF8 && remahF8.tagName === "BUTTON" &&
      remahF8.getAttribute("aria-label") === "Back to all sites" &&
      remahF8.title === "Back to all sites" &&
      !!gayaRemah && gayaRemah.cursor === "pointer" && gayaRemah.opacity === "1",
    remahF8 ? remahF8.tagName + " / " + remahF8.getAttribute("aria-label") + " / " +
      (gayaRemah ? gayaRemah.cursor + " " + gayaRemah.opacity : "?") : "tidak ada remah");

  // ---- tautan publik per situs ----
  // Tanpa tunnel: kartu mengatakannya, dan Copy link menyalin pesan bahwa
  // tidak ada tautan - bukan tautan lama.
  const ngrokStatus = document.querySelector("#panel-body .ngrok-site-status");
  const ngrokLink = document.querySelector("#panel-body .ngrok-site-link");
  const ngrokCopy = [...document.querySelectorAll("#panel-body .ngrok-site .link-btn")]
    .find((node) => node.textContent === "Copy link");
  ok("ngrok: kartu situs menyebut belum ada tunnel dan tidak menampilkan tautan",
    !!ngrokStatus && ngrokStatus.textContent.includes("Not exposed") &&
      !!ngrokLink && ngrokLink.classList.contains("hidden"),
    ngrokStatus ? ngrokStatus.textContent : "tidak ada status");
  const salinSebelum = (window.__COPIED__ || []).length;
  if (ngrokCopy) {
    ngrokCopy.click();
    await wait(250);
  }
  const salinan = (window.__COPIED__ || []).slice(salinSebelum);
  ok("ngrok: Copy link saat tunnel mati menyalin pesan, bukan tautan lama",
    salinan.length === 1 && salinan[0].includes("has no public link to share") &&
      !salinan[0].startsWith("http"),
    salinan.length ? salinan[0] : "tidak ada yang disalin");

  // ---- composer di kartu PHP ----
  const composerBox = document.querySelector("#panel-body .composer-actions");
  const composerButtons = [...(composerBox?.querySelectorAll(".link-btn") ?? [])];
  ok("composer: dua tombol di kartu PHP, bukan aksi utama",
    composerButtons.length === 2 &&
      composerButtons[0].textContent === "Composer install" &&
      composerButtons[1].textContent === "Composer update" &&
      composerButtons.every((b) => !b.classList.contains("primary")) &&
      !!document.querySelector("#panel-body .site-cards .site-card .composer-actions"),
    composerButtons.map((b) => b.textContent).join(","));
  // Versi Composer yang dipakai dibaca dari backend, bukan dari urutan daftar
  // komponen di UI: yang dilaporkan adalah composer.phar yang benar-benar ada.
  const composerVersiLine = document.querySelector("#panel-body .composer-version");
  ok("composer: versi terpasang disebut dari backend, bukan ditebak UI",
    !!composerVersiLine &&
      composerVersiLine.textContent.includes("Composer 2.8.4 is installed") &&
      window.__CALLS__.some((call) => call.cmd === "composer_terpasang"),
    composerVersiLine ? composerVersiLine.textContent : "tidak ada keterangan versi");
  if (composerButtons[0]) {
    composerButtons[0].click();
    await wait(500);
  }
  const composerCall = window.__CALLS__.filter((call) => call.cmd === "composer_run").pop();
  const composerStatus = document.querySelector("#panel-body .composer-status");
  const logsButton = composerStatus?.querySelector(".composer-log");
  ok("composer: install mengirim aksi install dan menyebut berkas lognya",
    !!composerCall && composerCall.args.name === "laravel-app" && composerCall.args.action === "install" &&
      !!composerStatus && composerStatus.textContent.includes("Composer install finished") &&
      composerStatus.textContent.includes("laravel-app.log") && !!logsButton,
    composerStatus ? composerStatus.textContent.slice(0, 90) : "tidak ada status");
  ok("composer: hasil yang berhasil menyebut skrip proyek dilewati",
    !!composerStatus &&
      composerStatus.textContent.includes("post-install-cmd") &&
      composerStatus.textContent.includes("post-update-cmd") &&
      composerStatus.textContent.includes("the log says why (the note at the start of this run)"),
    composerStatus ? composerStatus.textContent.slice(0, 150) : "tidak ada status");
  const openPathBefore = window.__CALLS__.filter((call) => call.cmd === "open_path").length;
  if (logsButton) {
    logsButton.click();
    await wait(250);
  }
  const logsCall = window.__CALLS__.filter((call) => call.cmd === "open_path").pop();
  ok("composer: jalan ke log membuka folder logs",
    window.__CALLS__.filter((call) => call.cmd === "open_path").length === openPathBefore + 1 &&
      logsCall.args.kind === "logs",
    JSON.stringify(logsCall && logsCall.args));

  // Situs tanpa Procfile: bagian Processes tidak muncul sama sekali.
  const noProcFrame = await frame("noprocfile=1");
  const npDoc = noProcFrame.contentWindow.document;
  const npName = npDoc.querySelector("#site-list .site-name");
  if (npName) {
    npName.click();
    await wait(600);
  }
  const npSection = npDoc.querySelector("#panel-body .site-processes");
  ok("proses: situs tanpa Procfile tidak menampilkan bagian Processes",
    !!npSection && npSection.classList.contains("hidden") &&
      npDoc.querySelectorAll("#panel-body .site-process").length === 0,
    npSection ? npSection.className : "tidak ada bagian");
  noProcFrame.remove();

  // Composer yang ditolak backend: pesannya apa adanya, statusnya jujur.
  const composerFailFrame = await frame("composerfail=1");
  const cfDoc = composerFailFrame.contentWindow.document;
  const cfName = cfDoc.querySelector("#site-list .site-name");
  if (cfName) {
    cfName.click();
    await wait(600);
  }
  const cfButton = [...cfDoc.querySelectorAll("#panel-body .composer-actions .link-btn")]
    .find((b) => b.textContent === "Composer install");
  if (cfButton) {
    cfButton.click();
    await wait(500);
  }
  const cfBanner = cfDoc.getElementById("banner").textContent;
  const cfStatus = cfDoc.querySelector("#panel-body .composer-status")?.textContent ?? "";
  ok("composer: penolakan backend tampil apa adanya dan statusnya jujur",
    cfBanner.includes("Composer is not installed. Install it from Tools > Components... first.") &&
      cfStatus === "Composer install was not run.",
    cfBanner.slice(0, 90) + " / " + cfStatus);
  composerFailFrame.remove();

  // Composer yang selesai dengan kode keluar bukan nol.
  const composerBadFrame = await frame("composerbad=1");
  const cbDoc = composerBadFrame.contentWindow.document;
  const cbName = cbDoc.querySelector("#site-list .site-name");
  if (cbName) {
    cbName.click();
    await wait(600);
  }
  const cbButton = [...cbDoc.querySelectorAll("#panel-body .composer-actions .link-btn")]
    .find((b) => b.textContent === "Composer update");
  if (cbButton) {
    cbButton.click();
    await wait(500);
  }
  const cbStatus = cbDoc.querySelector("#panel-body .composer-status")?.textContent ?? "";
  const cbBanner = cbDoc.getElementById("banner");
  ok("composer: keluaran gagal menyebut kode keluar dan berkas lognya",
    cbStatus.includes("Composer update failed (exit code 2)") &&
      cbStatus.includes("laravel-app.log") &&
      cbBanner.className.includes("banner--error"),
    cbStatus.slice(0, 100));
  composerBadFrame.remove();

  // ---- Processes dari Procfile ----
  const processSection = document.querySelector("#panel-body .site-processes");
  const processRows = [...document.querySelectorAll("#panel-body .site-process")];
  const commandCell = processRows[1]?.querySelector(".site-process-command");
  ok("proses: bagian Processes tampil dari list_site_services",
    !!processSection && !processSection.classList.contains("hidden") && processRows.length === 2 &&
      processRows[0].querySelector(".site-process-name").textContent === "web" &&
      processRows[1].querySelector(".site-process-name").textContent === "worker",
    processRows.map((r) => r.querySelector(".site-process-name").textContent).join(","));
  ok("proses: keadaan berjalan atau berhenti terbaca, perintah dipotong dengan tooltip lengkap",
    processRows[0]?.classList.contains("is-running") === true &&
      processRows[0].querySelector(".site-process-state").textContent === "running" &&
      processRows[1].querySelector(".site-process-state").textContent === "stopped" &&
      getComputedStyle(commandCell).textOverflow === "ellipsis" &&
      getComputedStyle(commandCell).whiteSpace === "nowrap" &&
      getComputedStyle(commandCell).overflow === "hidden" &&
      commandCell.title.startsWith("php artisan queue:work") &&
      Math.round(processRows[1].getBoundingClientRect().height) <= 26,
    (commandCell ? getComputedStyle(commandCell).textOverflow + " " + getComputedStyle(commandCell).whiteSpace : "tidak ada perintah") + " / tinggi " +
      Math.round(processRows[1]?.getBoundingClientRect().height ?? 0));
  // Tombol aksi dicari dari namanya, bukan dari urutannya: baris yang sama
  // juga punya tombol Log.
  const tombolDi = (row, teks) =>
    row ? [...row.querySelectorAll(".link-btn")].find((b) => b.textContent === teks) : null;
  const stopAction = tombolDi(processRows[0], "Stop");
  const workerAction = tombolDi(processRows[1], "Start");
  ok("proses: entri berhenti menawarkan Start, entri menyala menawarkan Stop",
    !!stopAction && !!workerAction &&
      !tombolDi(processRows[1], "Stop"),
    (stopAction?.textContent ?? "") + "/" + (workerAction?.textContent ?? ""));

  // Log proses: backend yang tahu berkasnya (proses Procfile menulis ke log
  // situs), jadi UI hanya mengirim id layanannya.
  const logAction = tombolDi(processRows[0], "Log");
  if (logAction) {
    logAction.click();
    await wait(300);
  }
  const logCall = window.__CALLS__.filter((call) => call.cmd === "tail_log").pop();
  const logPre = processRows[0]?.parentElement?.querySelector(".site-process-log");
  ok("proses: tombol Log menampilkan baris terakhir proses itu",
    !!logAction && !!logCall && logCall.args.service === "laravel-app:web" &&
      !!logPre && !logPre.classList.contains("hidden") &&
      logPre.textContent.includes("Larasan dev server listening"),
    (logCall ? String(logCall.args.service) : "tidak ada panggilan") + " / " +
      (logPre ? logPre.textContent.slice(0, 60) : "tidak ada log"));
  if (workerAction) {
    workerAction.click();
    await wait(600);
  }
  const startServiceCall = window.__CALLS__.filter((call) => call.cmd === "start_site_service").pop();
  const workerRowAfter = [...document.querySelectorAll("#panel-body .site-process")][1];
  ok("proses: Start mengirim nama situs dan nama entri, lalu keadaan diperbarui",
    !!startServiceCall && startServiceCall.args.name === "laravel-app" && startServiceCall.args.service === "worker" &&
      workerRowAfter?.classList.contains("is-running") === true &&
      !!tombolDi(workerRowAfter, "Stop") &&
      !tombolDi(workerRowAfter, "Start"),
    JSON.stringify(startServiceCall && startServiceCall.args) + " / " +
      (workerRowAfter?.querySelector(".site-process-state")?.textContent ?? ""));
  document.getElementById("panel-close").click();
  await wait(150);

  // Catatan yang ditolak backend (lebih dari 1 MB) tampil apa adanya.
  const notesFailFrame = await frame("notesfail=1");
  const nfDoc = notesFailFrame.contentWindow.document;
  await openPath(nfDoc, ["www", "Sites"]);
  const nfName = nfDoc.querySelector("#site-list .site-name");
  if (nfName) {
    nfName.click();
    await wait(500);
  }
  const nfInput = nfDoc.querySelector("#panel-body .site-notes");
  const nfSave = [...nfDoc.querySelectorAll("#panel-body .site-notes-actions .panel-btn")]
    .find((b) => b.textContent === "Save notes");
  if (nfInput && nfSave) {
    nfInput.value = "x".repeat(64);
    nfSave.click();
    await wait(500);
  }
  const nfBanner = nfDoc.getElementById("banner").textContent;
  const nfStatus = nfDoc.querySelector("#panel-body .site-notes-status");
  ok("Catatan: penolakan karena lebih dari 1 MB ditampilkan apa adanya",
    nfBanner.includes("more than the 1048576 byte limit") &&
      !!nfStatus && nfStatus.textContent === "Not saved.",
    nfBanner.slice(0, 120) + " / " + (nfStatus ? nfStatus.textContent : ""));
  notesFailFrame.remove();

  // Folder kosong: dikatakan kosong, bukan daftar kosong tanpa keterangan.
  const kosongFrame = await frame("emptyfiles=1");
  const efDoc = kosongFrame.contentWindow.document;
  await openPath(efDoc, ["www", "Sites"]);
  const efName = efDoc.querySelector("#site-list .site-name");
  if (efName) {
    efName.click();
    await wait(500);
  }
  ok("Berkas: folder kosong dikatakan kosong",
    efDoc.querySelector("#panel-body .site-files").textContent === "This folder is empty.",
    efDoc.querySelector("#panel-body .site-files").textContent.slice(0, 60));
  kosongFrame.remove();

  // Backend yang menyalakan layanan saat aplikasi dibuka (src-tauri/src/state.rs),
  // bukan UI. UI tidak boleh memanggil start_all sendiri, kalau tidak layanan
  // dicoba dinyalakan dua kali.
  const autoFrame = await frame("autolaunch=1");
  await wait(900);
  const autoCalls = autoFrame.contentWindow.__CALLS__;
  const autoStarted = autoCalls.filter((call) => call.cmd === "start_all").length;
  ok("Startup: layanan tidak dinyalakan dua kali dari UI saat autostart_on_launch menyala",
    autoCalls.some((call) => call.cmd === "snapshot") && autoStarted === 0,
    "start_all dipanggil " + autoStarted + " kali dari UI");
  autoFrame.remove();

  // Di jendela lebar, isi halaman berhenti di batas maksimum, dan panel yang
  // dibuka di atasnya memakai batas yang sama supaya sejajar.
  const dashWidth = document.querySelector("#dashboard").getBoundingClientRect().width;
  ok("lebar: isi halaman berbatas, tidak melar mengikuti jendela",
    dashWidth <= 1801, Math.round(dashWidth) + " px");
  const panelMax = getComputedStyle(document.getElementById("panel")).maxWidth;
  const dashMax = getComputedStyle(document.getElementById("dashboard")).maxWidth;
  ok("lebar: panel memakai batas lebar yang sama dengan halaman",
    panelMax === dashMax && panelMax === "1800px", panelMax + " / " + dashMax);

  // ---- Tata letak di ukuran jendela minimum aplikasi (860x560) ----
  // tauri.conf.json membatasi jendela sampai 860x560, jadi UI harus muat di
  // ukuran itu. Seluruh rangkaian pemeriksaan dijalankan pada 1024x700; di sini
  // hanya tata letak yang diperiksa, karena menjalankan semuanya dua kali
  // menggandakan waktu harness tanpa menambah bukti tentang tata letak.
  const kecilFrame = document.createElement("iframe");
  kecilFrame.width = "860";
  kecilFrame.height = "560";
  kecilFrame.src = location.pathname;
  document.body.appendChild(kecilFrame);
  await new Promise((resolve) => { kecilFrame.onload = resolve; });
  await wait(950);
  const kDoc = kecilFrame.contentWindow.document;
  const lebarHalaman = kDoc.documentElement.scrollWidth;
  ok("tata letak 860x560: halaman tidak melebar melewati jendela",
    lebarHalaman <= 860, lebarHalaman + " px");
  const daftarSitusKecil = kDoc.getElementById("site-list");
  ok("tata letak 860x560: daftar situs tidak terpotong",
    !!daftarSitusKecil && daftarSitusKecil.scrollWidth <= daftarSitusKecil.clientWidth + 1,
    daftarSitusKecil
      ? daftarSitusKecil.scrollWidth + " vs " + daftarSitusKecil.clientWidth
      : "tidak ada daftar");
  const tombolKanan = kDoc.getElementById("btn-preferences");
  const kotakTombol = tombolKanan ? tombolKanan.getBoundingClientRect() : null;
  ok("tata letak 860x560: tombol kanan atas masih di dalam jendela",
    !!kotakTombol && kotakTombol.width > 0 && kotakTombol.right <= 860,
    kotakTombol ? Math.round(kotakTombol.right) + " px" : "tidak ada tombol");
  kecilFrame.remove();

  // Panduan pertama kali (belum ada situs) diukur di jendela minimum yang
  // sama. Dulu panduan berada di dalam blok situs, sedangkan blok Services
  // berdiri lebih dulu di halaman, sehingga ketiga langkah beserta tombolnya
  // berada di bawah lipatan pada 860x560.
  const panduanFrame = document.createElement("iframe");
  panduanFrame.width = "860";
  panduanFrame.height = "560";
  panduanFrame.src = location.pathname + "?nosites=1";
  document.body.appendChild(panduanFrame);
  await new Promise((resolve) => { panduanFrame.onload = resolve; });
  await wait(950);
  const pDoc = panduanFrame.contentWindow.document;
  const pDash = pDoc.getElementById("dashboard");
  const pBingkai = pDash.getBoundingClientRect();
  const pPanduan = pDoc.querySelector(".first-run");
  const pPanduanKotak = pPanduan ? pPanduan.getBoundingClientRect() : null;
  const pBatas = pBingkai.top + pDash.clientHeight;
  const pTombol = [...pDoc.querySelectorAll(".first-step .link-btn")].map((node) => node.getBoundingClientRect());
  const pTerakhir = pTombol.length > 0 ? pTombol[pTombol.length - 1] : null;
  ok("tata letak 860x560: panduan pertama kali muat tanpa menggulir",
    !!pPanduanKotak && pPanduanKotak.top >= pBingkai.top - 1 && pPanduanKotak.bottom <= pBatas + 1,
    pPanduanKotak
      ? "panduan " + Math.round(pPanduanKotak.top) + "-" + Math.round(pPanduanKotak.bottom) +
        " px, batas " + Math.round(pBatas) + " px"
      : "tidak ada panduan");
  ok("tata letak 860x560: ketiga tombol panduan terlihat penuh di dalam jendela",
    pTombol.length === 3 &&
      pTombol.every((kotak) => kotak.width > 0 && kotak.top >= pBingkai.top - 1 && kotak.bottom <= pBatas + 1) &&
      !!pTerakhir && pTerakhir.bottom <= 560,
    pTombol.length + " tombol, terakhir di " + (pTerakhir ? Math.round(pTerakhir.bottom) : "?") + " px");
  panduanFrame.remove();

  // Layar galat juga harus muat di jendela minimum, termasuk tiga tombol dan
  // baris alasan yang muncul setelah percobaan kedua gagal.
  const kecilGalat = document.createElement("iframe");
  kecilGalat.width = "860";
  kecilGalat.height = "560";
  kecilGalat.src = location.pathname + "?fail=1&defaults=1";
  document.body.appendChild(kecilGalat);
  await new Promise((resolve) => { kecilGalat.onload = resolve; });
  await wait(950);
  const kgDoc = kecilGalat.contentWindow.document;
  const kgTombol = [...kgDoc.querySelectorAll("#dashboard-error .dash-error-actions button")]
    .find((node) => node.textContent === "Try again");
  if (kgTombol) {
    kgTombol.click();
    await wait(800);
  }
  const kgKotak = kgDoc.getElementById("dashboard-error").getBoundingClientRect();
  const kgAlasan = kgDoc.querySelector("#dashboard-error .dash-error-reason");
  ok("tata letak 860x560: layar galat dan baris alasannya muat di jendela",
    kgKotak.right <= 860 &&
      kgDoc.documentElement.scrollWidth <= 860 &&
      !!kgAlasan && !kgAlasan.hidden &&
      kgAlasan.getBoundingClientRect().right <= kgKotak.right,
    "kotak kanan " + Math.round(kgKotak.right) + ", halaman " +
      kgDoc.documentElement.scrollWidth + ", alasan " +
      (kgAlasan && !kgAlasan.hidden ? Math.round(kgAlasan.getBoundingClientRect().right) : "tidak ada"));
  kecilGalat.remove();

  // Layar galat yang dipicu langsung dari snapshot: pesan dan tombol aksinya
  // harus ada, bukan dasbor kosong.
  const snapFailFrame = await frame("snapshotfail=1");
  await wait(900);
  const sfDoc = snapFailFrame.contentWindow.document;
  const sfPanel = sfDoc.getElementById("dashboard-error");
  const sfTombol = [...(sfPanel?.querySelectorAll(".dash-error-actions button") ?? [])].map((n) => n.textContent);
  ok("layar galat: snapshotfail menampilkan panel galat dengan pesan dan tombol",
    !!sfPanel && !sfPanel.classList.contains("hidden") &&
      (sfPanel.textContent ?? "").trim().length > 20 && sfTombol.length >= 2,
    (sfPanel ? sfPanel.textContent.slice(0, 80) : "tidak ada panel") + " | " + sfTombol.join(","));
  snapFailFrame.remove();

  // SQLsan dari panel Database saat MariaDB menyala.
  const sqlFrame = await frame("mysql=1");
  const sqlDoc = sqlFrame.contentWindow.document;
  await openPath(sqlDoc, ["Tools", "Database..."]);
  const sqlBtn = [...sqlDoc.querySelectorAll("#panel-body .panel-btn")].find((b) => b.textContent.startsWith("Open in SQLsan (MariaDB)"));
  ok("Database: tombol Open in SQLsan hidup saat MariaDB menyala",
    !!sqlBtn && sqlBtn.disabled === false, sqlBtn ? sqlBtn.title : "tidak ada tombol");
  if (sqlBtn) {
    sqlBtn.click();
    await wait(400);
  }
  const sqlCall = sqlFrame.contentWindow.__CALLS__.filter((call) => call.cmd === "open_sqlsan").pop();
  ok("Database: Open in SQLsan mengirim host, port, user dan database",
    !!sqlCall && sqlCall.args.host === "127.0.0.1" && sqlCall.args.port === 3306 &&
      sqlCall.args.user === "larasan" && sqlCall.args.database === "larasan",
    JSON.stringify(sqlCall && sqlCall.args));
  // Backup yang berkasnya sudah hilang: tetap terdaftar, tidak bisa dipulihkan.
  const backupOptions = [...sqlDoc.querySelectorAll("#panel-body select option")].map((o) => o.textContent);
  const missingOption = backupOptions.find((text) => text.includes("mysql-blog-1699990000.sql"));
  ok("backup: entri yang berkasnya hilang tidak ditawarkan untuk dipulihkan",
    !missingOption && backupOptions.some((text) => text.includes("2.0 MB")),
    backupOptions.join(" | "));
  const backupPick = sqlDoc.querySelector("#panel-body select");
  const backupRestore = [...sqlDoc.querySelectorAll("#panel-body .setup-actions button")]
    .find((b) => b.textContent === "Restore...");
  if (backupPick && missingOption) {
    backupPick.value = "mysql-blog-1699990000.sql";
    backupPick.dispatchEvent(new Event("change", { bubbles: true }));
    await wait(250);
  }
  const missingState = [...sqlDoc.querySelectorAll("#panel-body .panel-note")]
    .map((n) => n.textContent).join(" | ");
  ok("backup: sebab entri yang hilang tidak ditawarkan dikatakan di panel",
    /empty or missing/i.test(missingState) && missingState.includes("mysql-blog-1699990000.sql"),
    missingState.slice(0, 200));
  if (backupPick) {
    backupPick.value = "mysql-blog-1700000100.sql";
    backupPick.dispatchEvent(new Event("change", { bubbles: true }));
    await wait(250);
  }
  ok("backup: entri yang berkasnya ada tetap bisa dipulihkan",
    !!backupRestore && backupRestore.disabled === false,
    backupRestore ? "disabled=" + backupRestore.disabled : "tidak ada tombol");
  // phpMyAdmin: tombolnya tetap ada dan tetap aktif walau MariaDB berhenti
  // atau phpMyAdmin belum terpasang; penolakan backend yang menjelaskan.
  const pmaButton = [...sqlDoc.querySelectorAll("#panel-body .setup-row .link-btn")]
    .find((b) => b.textContent === "Open phpMyAdmin");
  ok("phpMyAdmin: tombol ada di panel Database dan tetap aktif",
    !!pmaButton && pmaButton.disabled === false, pmaButton ? pmaButton.title : "tombol tidak ada");
  if (pmaButton) {
    pmaButton.click();
    await wait(500);
  }
  const pmaCall = sqlFrame.contentWindow.__CALLS__.filter((call) => call.cmd === "open_phpmyadmin").pop();
  const pmaBanner = sqlDoc.getElementById("banner").textContent;
  ok("phpMyAdmin: tombol memanggil open_phpmyadmin dan menyebut alamatnya",
    !!pmaCall && pmaBanner.includes("phpMyAdmin opened at http://phpmyadmin.test"),
    pmaBanner.slice(0, 90));
  sqlFrame.remove();

  const pmaFailFrame = await frame("pmafail=1");
  const pmaFailDoc = pmaFailFrame.contentWindow.document;
  await openPath(pmaFailDoc, ["Tools", "Database..."]);
  await wait(400);
  const pmaFailButton = [...pmaFailDoc.querySelectorAll("#panel-body .setup-row .link-btn")]
    .find((b) => b.textContent === "Open phpMyAdmin");
  if (pmaFailButton) {
    pmaFailButton.click();
    await wait(500);
  }
  const pmaFailBanner = pmaFailDoc.getElementById("banner").textContent;
  ok("phpMyAdmin: penolakan backend tampil apa adanya",
    pmaFailBanner.includes("phpMyAdmin is not installed. Install it from Tools > Components... first."),
    pmaFailBanner.slice(0, 110));
  pmaFailFrame.remove();

  // ---- php_masalah per situs (backend tahap kedua) ----
  // Field yang belum ada di JSON berarti sehat: tidak ada lencana, tidak ada
  // baris peringatan, dan tidak ada galat.
  const cleanBadges = document.querySelectorAll("#site-list .site-badge-warn").length;
  ok("php_masalah: field yang belum dikirim backend tidak menampilkan apa pun",
    cleanBadges === 0 && !document.getElementById("dashboard-error").textContent.trim(),
    "lencana=" + cleanBadges);

  const nullFrame = await frame("phpnull=1");
  await wait(600);
  ok("php_masalah: null secara eksplisit juga tidak menampilkan apa pun",
    nullFrame.contentWindow.document.querySelectorAll("#site-list .site-badge-warn").length === 0 &&
      !nullFrame.contentWindow.document.getElementById("dashboard-error").textContent.trim(),
    "lencana=" + nullFrame.contentWindow.document.querySelectorAll("#site-list .site-badge-warn").length);
  nullFrame.remove();

  // Frame dengan batas waktu: kalau halamannya tidak siap, pemeriksaan di
  // bawah melaporkan kegagalan, bukan diam-diam dilewati.
  const masalahFrame = await Promise.race([frame("phpproblem=1"), wait(6000).then(() => null)]);
  ok("php_masalah: halaman dengan situs bermasalah siap diperiksa",
    !!masalahFrame, masalahFrame ? "siap" : "frame tidak siap dalam 6 detik");
  const phpDoc = masalahFrame ? masalahFrame.contentWindow.document : document.createElement("div");
  await wait(700);
  const warnRows = [...phpDoc.querySelectorAll("#site-list .site-row")].filter((row) =>
    row.querySelector(".site-badge-warn"));
  const warnBadge = warnRows[0]?.querySelector(".site-badge-warn");
  const expectedProblem =
    "PHP 8.3 untuk situs ini tidak bisa dinyalakan: port 9000 sudah dipakai program lain, jadi situs ini belum bisa dibuka.";
  ok("php_masalah: lencana hanya di situs yang bermasalah",
    warnRows.length === 1 && warnRows[0].textContent.includes("laravel-app") &&
      warnRows[0].querySelector(".site-php").textContent.includes("8.3") &&
      warnRows[0].querySelector(".site-badge-warn").title === expectedProblem,
    "baris berlencana: " + warnRows.length + " / " + (warnBadge ? warnBadge.title.slice(0, 40) : "tidak ada"));
  const rowBox = warnRows[0]?.getBoundingClientRect();
  const listNode = phpDoc.getElementById("site-list");
  ok("php_masalah: lencana tidak menggeser tata letak baris situs",
    !!rowBox && Math.round(rowBox.height) === 41 &&
      listNode.scrollWidth <= listNode.clientWidth + 1,
    (rowBox ? Math.round(rowBox.height) + " px" : "tidak ada baris") + " / " +
      listNode.scrollWidth + " vs " + listNode.clientWidth);
  const phpSiteName = [...phpDoc.querySelectorAll("#site-list .site-name")]
    .find((node) => node.textContent.includes("laravel-app"));
  if (phpSiteName) {
    phpSiteName.click();
    await wait(500);
  }
  const detailWarning = phpDoc.querySelector("#panel-body .site-detail-warning");
  ok("php_masalah: panel detail menampilkan kalimatnya apa adanya",
    !!detailWarning && detailWarning.textContent.trim() === expectedProblem,
    detailWarning ? detailWarning.textContent.trim().slice(0, 60) : "tidak ada baris peringatan");
  const warningTop = detailWarning?.getBoundingClientRect().top ?? 0;
  const cardsTop = phpDoc.querySelector("#panel-body .site-cards")?.getBoundingClientRect().top ?? 0;
  ok("php_masalah: baris peringatan tidak menutupi tombol atau kartu",
    !!detailWarning && warningTop > 0 && cardsTop >= detailWarning.getBoundingClientRect().bottom - 1,
    "peringatan bawah " + Math.round(detailWarning?.getBoundingClientRect().bottom ?? 0) +
      ", kartu atas " + Math.round(cardsTop));
  phpDoc.getElementById("panel-close").click();
  await wait(200);
  const healthyRow = [...phpDoc.querySelectorAll("#site-list .site-row")]
    .find((row) => row.textContent.includes("blog"));
  ok("php_masalah: situs sehat di daftar yang sama tetap tanpa lencana",
    !!healthyRow && !healthyRow.querySelector(".site-badge-warn"),
    healthyRow ? "blog tanpa lencana" : "baris blog tidak ada");
  if (masalahFrame) { masalahFrame.remove(); }

  // ---- layar galat fatal: tombol pemulihan ditentukan backend ----
  // Snapshot selalu gagal (fail=1). Tombol "Start with default settings" hanya
  // boleh muncul kalau backend mengatakan pemulihan mungkin; teks galat tidak
  // lagi dipakai sebagai penentu, karena state dari versi Larasan yang lebih
  // baru juga menyebut "schema" dan justru ditolak backend.
  const defaultsFrame = await frame("fail=1&defaults=1");
  const dDoc = defaultsFrame.contentWindow.document;
  await wait(500);
  const dButtons = [...dDoc.querySelectorAll("#dashboard-error .dash-error-actions button")]
    .map((node) => node.textContent);
  ok("layar galat: tombol pemulihan muncul saat backend mengizinkan",
    dButtons.includes("Start with default settings"), dButtons.join(","));
  ok("layar galat: Try again dan Open data folder tetap ada di sebelahnya",
    dButtons.includes("Try again") && dButtons.includes("Open data folder"), dButtons.join(","));
  const izinCalls = defaultsFrame.contentWindow.__CALLS__
    .filter((call) => call.cmd === "can_start_with_defaults").length;
  ok("layar galat: izin pemulihan ditanyakan ke backend, bukan ditebak dari teks galat",
    izinCalls === 1, "can_start_with_defaults dipanggil " + izinCalls + " kali");
  const startButton = [...dDoc.querySelectorAll("#dashboard-error button")]
    .find((node) => node.textContent === "Start with default settings");
  if (startButton) {
    startButton.click();
    await wait(500);
  }
  const defaultsRun = defaultsFrame.contentWindow.__CALLS__
    .filter((call) => call.cmd === "start_with_defaults").pop();
  ok("layar galat: tombol pemulihan memanggil start_with_defaults",
    !!defaultsRun, JSON.stringify(defaultsRun ? defaultsRun.args : null));
  defaultsFrame.remove();

  // Backend menolak pemulihan: tombolnya tidak ditawarkan sama sekali.
  const noDefaultsFrame = await frame("fail=1");
  const ndDoc = noDefaultsFrame.contentWindow.document;
  await wait(500);
  const ndButtons = [...ndDoc.querySelectorAll("#dashboard-error .dash-error-actions button")]
    .map((node) => node.textContent);
  ok("layar galat: backend yang menolak pemulihan tidak menampilkan tombolnya",
    ndButtons.includes("Try again") && !ndButtons.includes("Start with default settings"),
    ndButtons.join(","));
  noDefaultsFrame.remove();

  // F4: kartu galat menggantikan isi dashboard, bukan muncul di dalamnya.
  // Kepala "Services" dengan Stop all dan kepala tabel situs tanpa baris membuat
  // layar terbaca "tidak ada situs", padahal situsnya tidak terbaca.
  {
    const f4Frame = await frame("fail=1");
    const f4Doc = f4Frame.contentWindow.document;
    const takTampak = (node) => !node || node.getClientRects().length === 0;
    ok("layar galat: kepala Services dan Stop all tidak tampil",
      takTampak(f4Doc.querySelector(".services-block")) && takTampak(f4Doc.getElementById("btn-toggle")),
      "blok layanan tampak: " + !takTampak(f4Doc.querySelector(".services-block")));
    ok("layar galat: kepala tabel situs tidak tampil",
      takTampak(f4Doc.getElementById("site-head")), "site-head tampak: " + !takTampak(f4Doc.getElementById("site-head")));
    const f4Sync = f4Doc.getElementById("btn-sync");
    const f4Baru = f4Doc.getElementById("btn-new-site");
    const f4Cari = f4Doc.getElementById("site-search");
    ok("layar galat: Search, Sync, dan New site tidak bisa dipakai",
      !!f4Sync && !!f4Baru && !!f4Cari && f4Sync.disabled && f4Baru.disabled && f4Cari.disabled &&
        f4Sync.title === "Larasan has no data loaded yet" && f4Cari.title === "Larasan has no data loaded yet",
      "sync " + (f4Sync ? f4Sync.disabled : "?") + ", baru " + (f4Baru ? f4Baru.disabled : "?") +
        ", cari " + (f4Cari ? f4Cari.disabled : "?") + ", judul " + (f4Sync ? f4Sync.title : "?"));
    // Disabled harus terlihat, bukan hanya terpasang: kotak pencarian yang
    // tampak sama dengan kotak aktif membuat pengguna mengetik di kotak yang
    // tidak melakukan apa-apa.
    // Dibandingkan di dokumen dan tema yang sama: keadaan nonaktif dibaca,
    // lalu atributnya dilepas sebentar dan dibaca lagi, lalu dikembalikan.
    const gayaCari = f4Frame.contentWindow.getComputedStyle(f4Cari);
    const nonaktif = { bg: gayaCari.backgroundColor, warna: gayaCari.color };
    f4Cari.disabled = false;
    const gayaAktif = f4Frame.contentWindow.getComputedStyle(f4Cari);
    const aktif = { bg: gayaAktif.backgroundColor, warna: gayaAktif.color };
    f4Cari.disabled = true;
    const rasioLatar = kontrasWarna(nonaktif.bg, aktif.bg);
    const rasioTeks = kontrasWarna(nonaktif.warna, nonaktif.bg);
    ok("layar galat: kotak Search yang nonaktif terlihat berbeda dari yang aktif",
      rasioLatar >= 1.2 && rasioTeks >= 4.5,
      "latar " + nonaktif.bg + " lawan " + aktif.bg + " = " + rasioLatar.toFixed(2) + ":1 (min 1,2); " +
        "teks " + nonaktif.warna + " di " + nonaktif.bg + " = " + rasioTeks.toFixed(2) + ":1 (min 4,5)");
    const lebarKartu = Math.round(f4Doc.getElementById("dashboard-error").getBoundingClientRect().width);
    ok("layar galat: kartu galat selebar 720 px, bukan 560",
      lebarKartu > 560 && lebarKartu <= 720, "lebar " + lebarKartu);
    f4Frame.remove();
  }

  // F4 di jendela minimum 860x560: kartu harus muat dan tombolnya terlihat
  // tanpa menggulir, karena inilah layar pertama yang dilihat pengguna.
  {
    const f = document.createElement("iframe");
    f.width = 860 + 4;
    f.height = 560;
    f.src = location.pathname + "?fail=1";
    document.body.appendChild(f);
    await new Promise((resolve) => { f.onload = resolve; });
    await wait(900);
    const d = f.contentWindow.document;
    const tinggi = f.contentWindow.innerHeight;
    const kartu = d.getElementById("dashboard-error").getBoundingClientRect();
    const tombol = [...d.querySelectorAll("#dashboard-error .dash-error-actions button")];
    const semuaTerlihat = tombol.length >= 2 && tombol.every((b) => {
      const k = b.getBoundingClientRect();
      return k.bottom <= tinggi + 0.5 && k.top >= 0 && k.width > 0;
    });
    ok("layar galat: kartu muat di 860x560 dan tombolnya terlihat tanpa menggulir",
      semuaTerlihat && kartu.bottom <= tinggi + 0.5,
      "tinggi " + tinggi + ", kartu bawah " + Math.round(kartu.bottom) + ", tombol " + tombol.length);
    f.remove();
  }

  // Keadaan normal tidak boleh tersentuh: kelas fatal hanya dipasang saat kartu
  // galat tampil, dan ketiga tombol data kembali aktif.
  ok("keadaan normal: blok layanan tampil dan Search, Sync, New site aktif",
    !document.getElementById("dashboard").classList.contains("dashboard--fatal") &&
      document.querySelector(".services-block").getClientRects().length > 0 &&
      !document.getElementById("btn-sync").disabled &&
      !document.getElementById("btn-new-site").disabled &&
      !document.getElementById("site-search").disabled &&
      document.getElementById("btn-sync").title === "",
    "kelas fatal: " + document.getElementById("dashboard").className);

  // L4 jalur 1: aplikasi dibuka dan pembacaan gagal. Belum ada yang ditulis,
  // jadi kalimatnya harus mengatakan itu, dan tidak boleh ada kata yang
  // mendorong pengguna menghapus berkasnya.
  // Kalimat yang dibaca pengguna: paragraf penjelasan, bukan blok Details
  // teknis yang memang memuat pesan backend apa adanya.
  const teksBuka = ndDoc.querySelector("#dashboard-error > p")?.textContent ?? "";
  ok("layar galat: jalur buka menyatakan tidak ada yang berubah",
    teksBuka.includes("nothing was changed"), teksBuka.slice(0, 120));
  ok("layar galat: tidak ada kalimat yang mendorong penghapusan berkas",
    !/damaged|corrupt|state\.json/i.test(teksBuka), teksBuka.slice(0, 160));

  // L4 jalur 2: berkas lama sudah dipindah, lalu pembukaan gagal. Kalimatnya
  // harus menyebut nama berkas karantina dan tidak boleh mengaku tidak ada
  // yang berubah.
  const moveFrame = await frame("fail=1&defaults=1&defaultsmovefail=1");
  const mDoc = moveFrame.contentWindow.document;
  await wait(600);
  const moveButton = [...mDoc.querySelectorAll("#dashboard-error button")]
    .find((node) => node.textContent === "Start with default settings");
  if (moveButton) {
    moveButton.click();
    await wait(600);
  }
  const teksPindah = mDoc.querySelector("#dashboard-error > p")?.textContent ?? "";
  ok("layar galat: jalur pemulihan menyebut nama berkas karantina",
    teksPindah.includes("state.json.corrupt-20261219-101500"), teksPindah.slice(0, 160));
  ok("layar galat: jalur pemulihan tidak mengaku tidak ada yang berubah",
    teksPindah.includes("still in the data folder") &&
      !teksPindah.includes("nothing was changed"),
    teksPindah.slice(0, 200));
  // L4 jalur 2 (lanjutan): refresh() berikutnya gagal lagi tanpa menyebut
  // jalur, dan kartunya tidak boleh kembali ke kalimat jalur "buka".
  mDoc.defaultView.dispatchEvent(new mDoc.defaultView.Event("focus"));
  await wait(700);
  const teksPindahLagi = mDoc.querySelector("#dashboard-error > p")?.textContent ?? "";
  ok("layar galat: kalimat karantina bertahan sesudah penyegaran yang gagal lagi",
    teksPindahLagi.includes("state.json.corrupt-20261219-101500") &&
      teksPindahLagi.includes("still in the data folder"),
    teksPindahLagi.slice(0, 160));
  moveFrame.remove();

  // Galat izin folder data bukan soal berkas pengaturan: backend tidak
  // mengizinkan pemulihan, jadi tombolnya tidak boleh muncul, dan pesan backend
  // yang menyebut sebabnya tetap terbaca di blok Details.
  const izinFrame = await frame("faildata=1&defaults=0");
  const izinDoc = izinFrame.contentWindow.document;
  await wait(500);
  const izinButtons = [...izinDoc.querySelectorAll("#dashboard-error .dash-error-actions button")]
    .map((node) => node.textContent);
  ok("layar galat: galat izin tidak menawarkan pengaturan bawaan",
    izinButtons.includes("Try again") && !izinButtons.includes("Start with default settings"),
    izinButtons.join(","));
  const izinDetails = izinDoc.querySelector("#dashboard-error details pre")?.textContent ?? "";
  ok("layar galat: sebab galat izin tetap terbaca di Details",
    izinDetails.includes("Access is denied"), izinDetails.slice(0, 160));
  izinFrame.remove();

  // Build lama tanpa perintah itu: tidak ada tombol, dan tidak ada galat yang
  // bocor ke pengguna.
  const noCmdFrame = await frame("fail=1&defaultsmissing=1");
  const ncDoc = noCmdFrame.contentWindow.document;
  await wait(500);
  const ncButtons = [...ncDoc.querySelectorAll("#dashboard-error .dash-error-actions button")]
    .map((node) => node.textContent);
  const ncBanner = ncDoc.getElementById("banner");
  // C24: semua select di satu panel memakai lebar yang sama.
  const pilihFrame = await frame("");
  const pilihDoc = pilihFrame.contentWindow.document;
  pilihDoc.getElementById("btn-preferences").click();
  await wait(500);
  const lebarSelect = [...pilihDoc.querySelectorAll("#panel-body select")]
    .map((node) => Math.round(node.getBoundingClientRect().width));
  ok("Preferences: select memakai lebar yang sama",
    lebarSelect.length >= 2 && Math.max(...lebarSelect) - Math.min(...lebarSelect) <= 1,
    lebarSelect.join(" | "));

  // C08: tepi pengubah ukuran tidak menutupi tombol jendela.
  const tumpang = [];
  const tombolJendela = [...pilihDoc.querySelectorAll(".win-btn")].map((node) => node.getBoundingClientRect());
  for (const tepi of [...pilihDoc.querySelectorAll(".resize-edge")]) {
    const r = tepi.getBoundingClientRect();
    for (const t of tombolJendela) {
      const lebar = Math.min(r.right, t.right) - Math.max(r.left, t.left);
      const tinggi = Math.min(r.bottom, t.bottom) - Math.max(r.top, t.top);
      if (lebar > 0 && tinggi > 0) {
        tumpang.push(tepi.className + " " + Math.round(lebar) + "x" + Math.round(tinggi));
      }
    }
  }
  ok("jendela: tepi pengubah ukuran tidak menutupi tombol minimize dan Close",
    tumpang.length === 0, tumpang.join(", ") || "tidak ada irisan");
  lebarFrame.remove();

  ok("layar galat: perintah yang tidak ada di build lama tidak menampilkan tombol atau galat",
    !ncButtons.includes("Start with default settings") && ncBanner.hidden && ncBanner.textContent.trim() === "",
    ncButtons.join(",") + " / banner: " + (ncBanner.hidden ? "tersembunyi" : ncBanner.textContent.slice(0, 60)));
  noCmdFrame.remove();

  // Percobaan pemulihan yang gagal lagi harus terlihat. Sebelum ini layar
  // galat yang gagal lagi tampil sama persis seperti sebelumnya: banner tetap
  // tersembunyi, tombol tidak berubah, dan pengguna tidak bisa membedakan
  // "tombolku tidak bekerja" dari "masih gagal".
  const retryFrame = await frame("fail=1&defaults=1");
  const rDoc = retryFrame.contentWindow.document;
  await wait(600);
  const retryButton = [...rDoc.querySelectorAll("#dashboard-error button")]
    .find((node) => node.textContent === "Try again");
  const teksSebelum = rDoc.getElementById("dashboard-error").textContent;
  if (retryButton) {
    retryButton.click();
    await wait(800);
  }
  const alasanRetry = rDoc.querySelector("#dashboard-error .dash-error-reason");
  const teksSesudah = rDoc.getElementById("dashboard-error").textContent;
  const snapshotCalls = retryFrame.contentWindow.__CALLS__
    .filter((call) => call.cmd === "snapshot").length;
  ok("layar galat: Try again yang gagal lagi menampilkan alasannya",
    !!alasanRetry && !alasanRetry.hidden &&
      /^Trying again failed at \d\d:\d\d:\d\d: /.test(alasanRetry.textContent) &&
      alasanRetry.textContent.includes("state.json is unreadable"),
    alasanRetry ? alasanRetry.textContent.slice(0, 100) : "tidak ada baris alasan");
  ok("layar galat: percobaan kedua benar-benar dijalankan dan layarnya berubah",
    snapshotCalls === 2 && teksSebelum !== teksSesudah,
    "snapshot " + snapshotCalls + " kali, teks layar " +
      (teksSebelum === teksSesudah ? "sama" : "berubah"));
  ok("layar galat: tombol Try again bisa dipakai lagi setelah gagal",
    [...rDoc.querySelectorAll("#dashboard-error button")]
      .some((node) => node.textContent === "Try again" && !node.disabled),
    [...rDoc.querySelectorAll("#dashboard-error button")].map((node) => node.textContent).join(","));
  retryFrame.remove();

  // Pemulihan yang ditolak backend: alasannya tampil di bawah tombol, bukan
  // hanya di dalam Technical details yang tertutup.
  const refuseFrame = await frame("fail=1&defaults=1&defaultsrefuse=1");
  const rjDoc = refuseFrame.contentWindow.document;
  await wait(600);
  const refuseButton = [...rjDoc.querySelectorAll("#dashboard-error button")]
    .find((node) => node.textContent === "Start with default settings");
  if (refuseButton) {
    refuseButton.click();
    await wait(800);
  }
  const alasanRefuse = rjDoc.querySelector("#dashboard-error .dash-error-reason");
  ok("layar galat: pemulihan yang ditolak backend menampilkan alasannya",
    !!alasanRefuse && !alasanRefuse.hidden &&
      /^Starting with default settings failed at \d\d:\d\d:\d\d: /.test(alasanRefuse.textContent) &&
      alasanRefuse.textContent.includes("written by a newer Larasan"),
    alasanRefuse ? alasanRefuse.textContent.slice(0, 110) : "tidak ada baris alasan");
  refuseFrame.remove();

  // Pemulihan yang berhasil menyebut berkas state lama yang dipindahkan: itu
  // satu-satunya penjelasan yang diterima pengguna setelah memilih pemulihan.
  const recoverFrame = await frame("fail=1&defaults=1");
  const rcDoc = recoverFrame.contentWindow.document;
  await wait(600);
  const recoverButton = [...rcDoc.querySelectorAll("#dashboard-error button")]
    .find((node) => node.textContent === "Start with default settings");
  if (recoverButton) {
    recoverButton.click();
    await wait(900);
  }
  const recoverBanner = rcDoc.getElementById("banner").textContent;
  ok("layar galat: pemulihan menyebut berkas state lama yang dipindahkan",
    recoverBanner.includes("the unreadable state file was renamed to") &&
      recoverBanner.includes("state.unreadable-20231219-021500.json"),
    recoverBanner.slice(0, 120));
  recoverFrame.remove();

  // Menu Stop/Start harus memberi tahu hasilnya, termasuk kegagalan sebagian.
  const menuStopFrame = await frame("stopall=sebagian");
  const msDoc = menuStopFrame.contentWindow.document;
  await wait(400);
  msDoc.getElementById("menu-button").click();
  await wait(220);
  const msStop = [...msDoc.querySelectorAll("#menu .menu-item")]
    .find((node) => node.querySelector(".label")?.textContent === "Stop");
  if (msStop) {
    msStop.click();
    await wait(700);
  }
  const msBanner = msDoc.getElementById("banner");
  ok("menu Stop: hasilnya tampil dengan kata kerja berhenti dan kegagalan sebagian disebut",
    msBanner.textContent.includes("stopped: apache, php") &&
      msBanner.textContent.includes("failed: mysql: still running") &&
      !msBanner.textContent.includes("started:") &&
      msBanner.className.includes("banner--error"),
    msBanner.textContent.slice(0, 120));
  menuStopFrame.remove();

  // Tautan yang mati harus terlihat mati, bukan sama gelapnya dengan yang hidup.
  const matiFrame = await frame("noready=1");
  const mtDoc = matiFrame.contentWindow.document;
  await openPath(mtDoc, ["Tools", "Database..."]);
  await wait(450);
  const mtMati = [...mtDoc.querySelectorAll("#panel-body .setup-row .link-btn")]
    .find((node) => node.textContent === "Back up MariaDB now");
  const mtHidup = [...mtDoc.querySelectorAll("#panel-body .setup-row .link-btn")]
    .find((node) => node.textContent === "Open phpMyAdmin");
  const gayaMati = mtMati ? getComputedStyle(mtMati) : null;
  const gayaHidup = mtHidup ? getComputedStyle(mtHidup) : null;
  ok("Database: tautan yang mati terlihat mati, bukan sama dengan yang hidup",
    !!gayaMati && !!gayaHidup &&
      mtMati.disabled === true &&
      Number(gayaMati.opacity) < Number(gayaHidup.opacity) &&
      gayaMati.color !== gayaHidup.color,
    gayaMati
      ? "mati: " + gayaMati.color + " opacity " + gayaMati.opacity +
        " / hidup: " + gayaHidup.color + " opacity " + gayaHidup.opacity
      : "tidak ada tombol");
  matiFrame.remove();

  // C-08: Quick app menunjukkan bahwa ia masih bekerja, lalu meringkas apa
  // yang dibuat dan apa yang dilaporkan backend.
  const quickFrame = await frame("quicklambat=3000");
  const qDoc = quickFrame.contentWindow.document;
  await wait(500);
  qDoc.getElementById("menu-button").click();
  await wait(200);
  const qQuick = [...qDoc.querySelectorAll("#menu .menu-item")]
    .find((node) => node.querySelector(".label")?.textContent === "Quick app");
  if (qQuick) qQuick.dispatchEvent(new MouseEvent("mouseenter", { bubbles: false }));
  await wait(150);
  const qLaravel = [...qDoc.querySelectorAll("#menu .menu-item")]
    .find((node) => node.querySelector(".label")?.textContent === "Laravel");
  if (qLaravel) qLaravel.click();
  await wait(400);
  const qInput = qDoc.querySelector("#dialog-body input");
  if (qInput) {
    qInput.value = "demo-lambat";
    qInput.dispatchEvent(new Event("input", { bubbles: true }));
    qDoc.getElementById("dialog-form").requestSubmit();
  }
  await wait(200);
  const qBannerKerja = qDoc.getElementById("banner");
  ok("Quick app: selama berjalan banner menyebut Working dan sebabnya kalau lama",
    !qBannerKerja.hidden &&
      qBannerKerja.textContent.startsWith("Working... creating demo-lambat") &&
      qBannerKerja.textContent.includes("Composer"),
    qBannerKerja.textContent.slice(0, 120));
  // Angka detiknya harus benar-benar berjalan, bukan angka tetap.
  const detikAwal = (qBannerKerja.textContent.match(/\((\d+) s\)/) || [])[1];
  await wait(1500);
  const detikAkhir = (qBannerKerja.textContent.match(/\((\d+) s\)/) || [])[1];
  ok("Quick app: banner yang berjalan menyebut waktu berjalan yang bertambah",
    detikAwal !== undefined && detikAkhir !== undefined && Number(detikAkhir) > Number(detikAwal),
    "detik " + detikAwal + " lalu " + detikAkhir);
  await wait(2600);
  const qBannerAkhir = qDoc.getElementById("banner");
  ok("Quick app: sesudah selesai ringkasannya menyebut folder dan catatan backend",
    qBannerAkhir.className.includes("banner--success") &&
      qBannerKerja.textContent.includes("Project demo-lambat created at") &&
      qBannerKerja.textContent.includes("downloaded through Composer"),
    qBannerAkhir.textContent.slice(0, 160));
  quickFrame.remove();

  const quickFailFrame = await frame("quickfail=1");
  const qfDoc = quickFailFrame.contentWindow.document;
  await wait(500);
  qfDoc.getElementById("menu-button").click();
  await wait(200);
  const qfQuick = [...qfDoc.querySelectorAll("#menu .menu-item")]
    .find((node) => node.querySelector(".label")?.textContent === "Quick app");
  if (qfQuick) qfQuick.dispatchEvent(new MouseEvent("mouseenter", { bubbles: false }));
  await wait(150);
  const qfLaravel = [...qfDoc.querySelectorAll("#menu .menu-item")]
    .find((node) => node.querySelector(".label")?.textContent === "Laravel");
  if (qfLaravel) qfLaravel.click();
  await wait(400);
  const qfInput = qfDoc.querySelector("#dialog-body input");
  if (qfInput) {
    qfInput.value = "demo-gagal";
    qfInput.dispatchEvent(new Event("input", { bubbles: true }));
    qfDoc.getElementById("dialog-form").requestSubmit();
  }
  await wait(800);
  const qfBanner = qfDoc.getElementById("banner");
  ok("Quick app: banner gagal memuat alasannya, bukan menunjuk pesan yang sudah ditimpa",
    qfBanner.className.includes("banner--error") &&
      qfBanner.textContent.includes("The project demo-gagal was not created") &&
      qfBanner.textContent.includes("composer create-project failed") &&
      !/see the reason above/i.test(qfBanner.textContent),
    qfBanner.textContent.slice(0, 160));
  quickFailFrame.remove();

  // Catatan startup tidak boleh menimpa banner hasil aksi. Di sini snapshot
  // berikutnya sengaja diberi catatan baru sesudah aksi, persis keadaan yang
  // dulu menghapus satu-satunya konfirmasi bahwa tindakannya berhasil.
  const catatanFrame = await frame("mysql=1");
  const ctWin = catatanFrame.contentWindow;
  const ctDoc = ctWin.document;
  await wait(700);
  const ctInvokeAsli = ctWin.__TAURI_INTERNALS__.invoke;
  ctWin.__TAURI_INTERNALS__.invoke = async (cmd, args) => {
    const hasil = await ctInvokeAsli(cmd, args);
    if (cmd === "snapshot" && hasil && typeof hasil === "object") {
      hasil.notes = ["stopped a leftover process from a previous session: php-cgi.exe (pid 1234)"];
    }
    return hasil;
  };
  const ctToggle = ctDoc.getElementById("btn-toggle");
  if (ctToggle) {
    ctToggle.click();
    await wait(1100);
  }
  const ctBanner = ctDoc.getElementById("banner");
  ok("banner hasil aksi tidak ditimpa catatan startup",
    !ctBanner.hidden &&
      !ctBanner.textContent.includes("leftover process") &&
      (ctBanner.textContent.includes("started") || ctBanner.textContent.includes("stopped")),
    ctBanner.textContent.slice(0, 110));
  // Sesudah pengguna menutup banner hasil aksi, catatan startup yang tertunda
  // tampil; tidak ada catatan yang hilang.
  const ctTutup = ctDoc.getElementById("banner-close");
  if (ctTutup) {
    ctTutup.click();
    await wait(200);
  }
  ok("catatan startup tertunda tampil setelah banner aksi ditutup",
    !ctBanner.hidden && ctBanner.textContent.includes("leftover process"),
    ctBanner.textContent.slice(0, 110));
  catatanFrame.remove();

  // Klaim "isinya sudah disimpan" hanya untuk berkas yang benar-benar ada:
  // kalimatnya memakai ukuran yang dilaporkan backend, dan tanpa ukuran ia
  // tidak menunjuk path sama sekali.
  // Membuka panel Database dengan percobaan ulang: menu di dalam iframe kadang
  // belum siap saat klik pertama, dan pemeriksaan yang bergantung pada satu
  // klik rapuh terhadap itu.
  const bukaDatabase = async (doc) => {
    for (let i = 0; i < 6; i++) {
      if (doc.querySelector("#panel-body .link-btn")) return true;
      doc.getElementById("menu-button").click();
      await wait(260);
      const tools = [...doc.querySelectorAll("#menu .menu-item")]
        .find((node) => node.querySelector(".label")?.textContent === "Tools");
      if (tools) tools.dispatchEvent(new MouseEvent("mouseenter", { bubbles: false }));
      await wait(160);
      const db = [...doc.querySelectorAll("#menu .menu-item")]
        .find((node) => node.querySelector(".label")?.textContent === "Database...");
      if (db) db.click();
      await wait(500);
    }
    return !!doc.querySelector("#panel-body .link-btn");
  };
  const restoreFrame = await frame("mysql=1");
  const rsDoc = restoreFrame.contentWindow.document;
  await wait(600);
  await bukaDatabase(rsDoc);
  const rsTombol = [...rsDoc.querySelectorAll("#panel-body .link-btn")]
    .find((node) => node.textContent === "Restore...");
  if (rsTombol) rsTombol.click();
  await wait(300);
  const rsField = rsDoc.querySelector("#dialog-body input");
  if (rsField) {
    rsField.value = "blog";
    rsField.dispatchEvent(new Event("input", { bubbles: true }));
    rsDoc.getElementById("dialog-form").requestSubmit();
  }
  await wait(700);
  const rsBanner = rsDoc.getElementById("banner").textContent;
  ok("Database: hasil restore menyebut berkas cadangan pengaman beserta ukurannya",
    rsBanner.includes("The previous contents are saved in") &&
      rsBanner.includes("mysql-blog-1700000200.sql") &&
      rsBanner.includes("2.0 KB"),
    rsBanner.slice(0, 150));
  restoreFrame.remove();

  const noSafetyFrame = await frame("mysql=1&restorenosafety=1");
  const nsfDoc = noSafetyFrame.contentWindow.document;
  await wait(600);
  await bukaDatabase(nsfDoc);
  const nsfTombol = [...nsfDoc.querySelectorAll("#panel-body .link-btn")]
    .find((node) => node.textContent === "Restore...");
  if (nsfTombol) nsfTombol.click();
  await wait(300);
  const nsfField = nsfDoc.querySelector("#dialog-body input");
  if (nsfField) {
    nsfField.value = "blog";
    nsfField.dispatchEvent(new Event("input", { bubbles: true }));
    nsfDoc.getElementById("dialog-form").requestSubmit();
  }
  await wait(700);
  const nsfBanner = nsfDoc.getElementById("banner").textContent;
  const nsfPanggilan = noSafetyFrame.contentWindow.__CALLS__
    .filter((call) => call.cmd === "restore_database").length;
  const nsfStatus = [...nsfDoc.querySelectorAll("#panel-body .panel-note")]
    .map((node) => node.textContent).join(" | ");
  ok("Database: tanpa cadangan pengaman yang pasti, kalimatnya tidak menunjuk berkas",
    nsfBanner.includes("could not confirm a safety backup") &&
      !nsfBanner.includes("The previous contents are saved in"),
    "restore_database " + nsfPanggilan + " kali / banner: " + nsfBanner.slice(0, 90) +
      " / panel: " + nsfStatus.slice(0, 80));
  noSafetyFrame.remove();

  // Ikon situs yang dijeda harus terlihat mati di ketiga tema, dan tidak ada
  // kontrol mati yang menampilkan kursor tangan.
  const temaIkon = [];
  for (const tema of ["light", "dark", "blue"]) {
    const ikonFrame = await frame("theme=" + tema);
    const ikonDoc = ikonFrame.contentWindow.document;
    await wait(700);
    const baris = [...ikonDoc.querySelectorAll("#site-list .site-row")];
    const mati = baris.find((row) => row.querySelector(".site-tag"))?.querySelector(".site-icon");
    const hidup = baris.find((row) => !row.querySelector(".site-tag"))?.querySelector(".site-icon");
    const gayaMati = mati ? ikonDoc.defaultView.getComputedStyle(mati) : null;
    const gayaHidup = hidup ? ikonDoc.defaultView.getComputedStyle(hidup) : null;
    temaIkon.push({
      tema,
      mati: gayaMati ? gayaMati.opacity + "/" + gayaMati.cursor : "tidak ada",
      hidup: gayaHidup ? gayaHidup.opacity + "/" + gayaHidup.cursor : "tidak ada",
      lulus: !!gayaMati && !!gayaHidup &&
        Number(gayaMati.opacity) < Number(gayaHidup.opacity) &&
        gayaMati.cursor === "default" && gayaHidup.cursor === "pointer",
    });
    ikonFrame.remove();
  }
  ok("Sites: ikon situs yang dijeda terlihat mati di ketiga tema",
    temaIkon.every((item) => item.lulus),
    temaIkon.map((item) => item.tema + ": mati " + item.mati + ", hidup " + item.hidup).join(" | "));

  const kursorFrame = await frame("norun=1&noready=1");
  const kDoc2 = kursorFrame.contentWindow.document;
  await wait(800);
  kDoc2.getElementById("btn-preferences").click();
  await wait(500);
  const kursorSalah = [...kDoc2.querySelectorAll("button[disabled]")]
    .filter((node) => kDoc2.defaultView.getComputedStyle(node).cursor === "pointer")
    .map((node) => node.textContent.trim().slice(0, 30) || node.id);
  ok("kontrol mati tidak memakai kursor tangan",
    kursorSalah.length === 0,
    kursorSalah.length === 0 ? "tidak ada" : kursorSalah.join(", "));
  kursorFrame.remove();

  // C-02: profil Node/Python tidak disediakan, dan panel Profiles mengatakannya
  // di tempat orang mencarinya, lengkap dengan jalan yang tersedia.
  const profilFrame = await frame("mysql=1");
  const profDoc = profilFrame.contentWindow.document;
  await openPath(profDoc, ["Tools", "Profiles", "Profile details..."]);
  await wait(500);
  const pfNotes = [...profDoc.querySelectorAll("#panel-body .panel-note")]
    .map((node) => node.textContent).join(" | ");
  const nodeRow = [...profDoc.querySelectorAll("#panel-body .setup-row")]
    .find((row) => row.querySelector(".setup-name")?.textContent === "Node");
  const nodeStart = nodeRow ? [...nodeRow.querySelectorAll(".link-btn")]
    .find((node) => node.textContent === "Switch to this profile") : null;
  ok("Profiles: profil yang menyebut layanan tak didukung menyatakan itu dan Start-nya mati",
    !!nodeRow &&
      nodeRow.querySelector(".setup-state").textContent.includes("not supported:") &&
      nodeRow.querySelector(".setup-state").textContent.includes("node") &&
      !!nodeStart && nodeStart.disabled === true &&
      nodeStart.title.includes("cannot start") && nodeStart.title.includes("node"),
    nodeRow
      ? nodeRow.querySelector(".setup-state").textContent.slice(0, 120) +
        " / Start mati: " + (nodeStart ? nodeStart.disabled : "tidak ada tombol")
      : "baris Node tidak ada");
  // Profil dinilai dari kemampuan Larasan, bukan dari daftar layanan yang
  // sedang punya baris: nginx yang terpasang tetapi bukan web server terpilih
  // tidak boleh dilaporkan "not supported".
  {
    const nginxTerpasangFrame = await frame("nginxada=1&web=apache");
    const ntDoc = nginxTerpasangFrame.contentWindow.document;
    await openPath(ntDoc, ["Tools", "Profiles", "Profile details..."]);
    await wait(500);
    const nodeRowNt = [...ntDoc.querySelectorAll("#panel-body .setup-row")]
      .find((row) => row.querySelector(".setup-name")?.textContent === "Node");
    const teksNt = nodeRowNt ? nodeRowNt.querySelector(".setup-state").textContent : "";
    ok("Profiles: nginx yang terpasang tidak dilaporkan tidak didukung",
      teksNt.includes("not supported: node") && !teksNt.includes("not supported: nginx"),
      teksNt.slice(0, 120));
    nginxTerpasangFrame.remove();
  }

  // Berpindah profil: tombolnya bernama Switch, dan daftar apa yang berhenti
  // serta apa yang menyala muncul sebelum apa pun dikirim ke backend.
  const klasikRow = [...profDoc.querySelectorAll("#panel-body .setup-row")]
    .find((row) => row.querySelector(".setup-name")?.textContent === "Web klasik");
  const klasikSwitch = klasikRow ? [...klasikRow.querySelectorAll(".link-btn")]
    .find((node) => node.textContent === "Switch to this profile") : null;
  const sebelumKlik = profDoc.querySelectorAll("#panel-body .profile-switch-confirm:not(.hidden)").length;
  const panggilanSebelum = window.__CALLS__.filter((call) => call.cmd === "start_profile").length;
  if (klasikSwitch) {
    klasikSwitch.click();
    await wait(200);
  }
  const konfirmasi = klasikRow ? klasikRow.querySelector(".profile-switch-confirm") : null;
  const teksKonfirmasi = konfirmasi ? konfirmasi.textContent ?? "" : "";
  ok("Profiles: Switch menampilkan apa yang berhenti dan apa yang menyala sebelum dikirim",
    !!klasikSwitch && sebelumKlik === 0 && !!konfirmasi &&
      !konfirmasi.classList.contains("hidden") &&
      teksKonfirmasi.includes("Switch to Web klasik") &&
      teksKonfirmasi.includes("stops") && teksKonfirmasi.includes("starts") &&
      window.__CALLS__.filter((call) => call.cmd === "start_profile").length === panggilanSebelum,
    teksKonfirmasi.slice(0, 140) || "tidak ada konfirmasi");
  const switchNow = konfirmasi ? [...konfirmasi.querySelectorAll(".link-btn")]
    .find((node) => node.textContent === "Switch now") : null;
  if (switchNow) {
    switchNow.click();
    await wait(400);
  }
  const switchCall = window.__CALLS__.filter((call) => call.cmd === "start_profile").pop();
  ok("Profiles: Switch now mengirim start_profile sekali",
    !!switchNow && !!switchCall && switchCall.args.name === "Web klasik",
    switchCall ? switchCall.args.name : "tidak ada panggilan");
  // Editor profil: validasi yang sama dengan plan() di backend dipakai sebelum
  // Save, jadi pengguna melihat masalahnya saat mengisi. Anggaran waktu maya
  // harness sudah hampir penuh, jadi hanya dua jalur yang diperiksa di sini;
  // aturan lain (versi database tanpa layanannya) diuji di larasan-core.
  const editTombol = klasikRow ? [...klasikRow.querySelectorAll(".link-btn")]
    .find((node) => node.textContent === "Edit") : null;
  const hapusTombol = klasikRow ? [...klasikRow.querySelectorAll(".link-btn")]
    .find((node) => node.textContent === "Delete") : null;
  // Web klasik bawaan sekaligus sedang berjalan; alasan bawaan yang dipakai,
  // karena menghapusnya ditolak backend apa pun keadaan layanannya.
  ok("Profiles: Delete mati untuk profil bawaan, dengan alasannya",
    !!hapusTombol && hapusTombol.disabled === true &&
      hapusTombol.title.includes("is built in, so it cannot be deleted") &&
      hapusTombol.title.includes("change its contents instead"),
    hapusTombol ? hapusTombol.title : "tidak ada tombol Delete");
  if (editTombol) {
    editTombol.click();
    await wait(60);
  }
  const editor = klasikRow ? klasikRow.querySelector(".profile-editor") : null;
  const kotakLayanan = editor ? [...editor.querySelectorAll("input[type=checkbox]")] : [];
  const simpanProfil = editor ? [...editor.querySelectorAll(".link-btn")]
    .find((node) => node.textContent === "Save") : null;
  const namaField = editor ? editor.querySelector("input[aria-label^='Name of profile']") : null;
  const callsFrame = profilFrame.contentWindow.__CALLS__ ?? [];
  const simpanSebelum = callsFrame.filter((call) => call.cmd === "save_profile").length;
  for (const kotak of kotakLayanan) {
    kotak.checked = false;
  }
  if (simpanProfil) {
    simpanProfil.click();
    await wait(60);
  }
  const galatEditor = editor ? editor.querySelector(".field-error")?.textContent ?? "" : "";
  ok("Profiles: editor menolak profil tanpa layanan sebelum Save",
    !!editor && !!namaField && galatEditor.includes("at least one service") &&
      callsFrame.filter((call) => call.cmd === "save_profile").length === simpanSebelum,
    galatEditor || "tidak ada pesan galat");

  // Layanan apache dipilih lagi, web server tetap apache: sekarang isinya sah
  // dan Save harus mengirim profil yang diedit ke backend.
  const apacheKotak = kotakLayanan.find((kotak) => kotak.parentElement?.textContent?.trim() === "apache");
  if (apacheKotak) {
    apacheKotak.checked = true;
  }
  if (simpanProfil) {
    simpanProfil.click();
    await wait(120);
  }
  const simpanCall = callsFrame.filter((call) => call.cmd === "save_profile").pop();
  ok("Profiles: Save mengirim profil yang diedit ke backend",
    !!simpanCall && simpanCall.args.name === "Web klasik" &&
      simpanCall.args.profile.services.join(",") === "apache" &&
      simpanCall.args.profile.web_server === "apache",
    simpanCall ? JSON.stringify(simpanCall.args.profile).slice(0, 120) : "tidak ada panggilan");

  ok("Profiles: panel menyatakan Node.js dan Python tidak disediakan, beserta jalannya",
    pfNotes.includes("Node.js and Python profiles are not provided") &&
      pfNotes.includes("Larasan cannot start Node.js or Python services") &&
      pfNotes.includes("Procfile"),
    pfNotes.slice(0, 170));
  profilFrame.remove();

  // C-06: sebelum backup dijalankan, panel menyebut database dan tujuannya;
  // sesudahnya, nama berkas dan ukurannya, plus aturan rotasi yang dipakai.
  const backupC06Frame = await frame("mysql=1");
  const bkDoc = backupC06Frame.contentWindow.document;
  await openPath(bkDoc, ["Tools", "Database..."]);
  await wait(450);
  const bkStatus = () => [...bkDoc.querySelectorAll("#panel-body .panel-note")]
    .map((node) => node.textContent).find((text) => text.includes("Backs up") || text.includes("Backup written")) ?? "";
  const bkSebelum = bkStatus();
  const bkTombol = [...bkDoc.querySelectorAll("#panel-body .setup-row .link-btn")]
    .find((node) => node.textContent === "Back up MariaDB now");
  if (bkTombol) {
    bkTombol.click();
    await wait(700);
  }
  const bkSesudah = bkStatus();
  ok("Database: sebelum backup, database dan tujuannya disebut",
    bkSebelum.includes("Backs up larasan to data/backups") &&
      bkSebelum.includes("keeps the newest 7 backups") &&
      !!bkTombol && bkTombol.title.includes("larasan"),
    bkSebelum.slice(0, 150) + " / title: " + (bkTombol ? bkTombol.title : "-"));
  ok("Database: hasil backup menyebut nama berkas dan ukurannya",
    bkSesudah.includes("Backup written: mysql-2026-12-18.sql") &&
      bkSesudah.includes("1.0 MB") &&
      bkSesudah.includes("keeps the newest 7 backups"),
    bkSesudah.slice(0, 160));
  backupC06Frame.remove();

  // Teks UI harus cocok dengan yang sebenarnya dilakukan backend.
  // (a) Folder dilewati karena namanya, bukan karena tidak punya index file.
  const skipFrame = await frame("sync=skipped");
  const skDoc = skipFrame.contentWindow.document;
  await openPath(skDoc, ["www", "Sites..."]);
  await wait(450);
  const catatanSkip = skDoc.querySelector("#panel-body .panel-note")?.textContent ?? "";
  ok("Sites: catatan menyebut nama folder sebagai sebab dilewati, bukan index file",
    catatanSkip.includes("its name is not a site name") &&
      !/index file/i.test(catatanSkip),
    catatanSkip.slice(0, 160));
  skipFrame.remove();

  // (b) Database bawaan belum dibuat: tidak ada yang bisa dibackup, dan panel
  // tidak menjanjikan berkas dump.
  const belumFrame = await frame("noready=1");
  const blDoc = belumFrame.contentWindow.document;
  await openPath(blDoc, ["Tools", "Database..."]);
  await wait(450);
  const belumStatus = [...blDoc.querySelectorAll("#panel-body .panel-note")]
    .map((node) => node.textContent).join(" | ");
  const belumTombol = [...blDoc.querySelectorAll("#panel-body .setup-row .link-btn")]
    .find((node) => node.textContent === "Back up MariaDB now");
  const belumPre = blDoc.querySelector("#panel-body pre")?.textContent ?? "";
  ok("Database: database bawaan belum dibuat tidak menawarkan backup",
    belumStatus.includes("The default database has not been created yet") &&
      !belumStatus.includes("Writes a .sql dump") &&
      !!belumTombol && belumTombol.disabled === true &&
      belumTombol.title.includes("Start MariaDB once"),
    (belumTombol ? "tombol disabled=" + belumTombol.disabled + " title=" + belumTombol.title : "tidak ada tombol") +
      " / " + belumStatus.slice(0, 120));
  ok("Database: keterangan database yang belum dibuat sejalan dengan blok status",
    belumPre.includes("default database not created yet"),
    belumPre.slice(0, 120));
  belumFrame.remove();

  // (c) Backup yang gagal: pesan di baris status menunjuk ke atas, dan banner
  // memang di atas baris itu.
  const gagalFrame = await frame("backupfail=1");
  const gbDoc = gagalFrame.contentWindow.document;
  await openPath(gbDoc, ["Tools", "Database..."]);
  await wait(450);
  const gbTombol = [...gbDoc.querySelectorAll("#panel-body .setup-row .link-btn")]
    .find((node) => node.textContent === "Back up MariaDB now");
  if (gbTombol) {
    gbTombol.click();
    await wait(600);
  }
  const gbStatus = [...gbDoc.querySelectorAll("#panel-body .panel-note")]
    .find((node) => node.textContent.includes("was not written"));
  const gbBanner = gbDoc.getElementById("banner");
  const arahBenar = !!gbStatus &&
    gbBanner.getBoundingClientRect().top >= gbStatus.getBoundingClientRect().bottom - 1;
  ok("Database: backup yang gagal menunjuk banner yang memang ada di bawahnya",
    !!gbStatus &&
      gbStatus.textContent.includes("see the message below") &&
      gbBanner.textContent.includes("mysqldump could not read the database") &&
      arahBenar,
    (gbStatus ? gbStatus.textContent : "tidak ada status") + " / banner di " +
      Math.round(gbBanner.getBoundingClientRect().top) + ", status di " +
      (gbStatus ? Math.round(gbStatus.getBoundingClientRect().bottom) : 0));
  gagalFrame.remove();

  // (d) Pilih port yang gagal: pesan di Preferences dulu menunjuk ke atas,
  // padahal banner Larasan duduk di dasar jendela.
  const portArahFrame = await frame("norun=1&portfail=1");
  const paDoc = portArahFrame.contentWindow.document;
  paDoc.getElementById("btn-preferences").click();
  await wait(400);
  const paTombol = [...paDoc.querySelectorAll("#panel-body .link-btn")]
    .find((node) => node.textContent === "Choose other ports");
  if (paTombol) {
    paTombol.click();
    await wait(600);
  }
  const paStatus = paDoc.getElementById("ports-status");
  const paBanner = paDoc.getElementById("banner");
  // Banner Larasan duduk di dasar jendela, di bawah panel. Baris status bisa
  // terpotong tepi panel, jadi yang dibandingkan adalah tepi bawah panel.
  const paPanel = paDoc.getElementById("panel");
  ok("Preferences: pesan pilih port yang gagal menunjuk banner di bawah, bukan di atas",
    !!paStatus &&
      paStatus.textContent.includes("see the message below") &&
      paBanner.textContent.includes("could not read the list of listening ports") &&
      paBanner.getBoundingClientRect().top >= paPanel.getBoundingClientRect().bottom - 2,
    (paStatus ? paStatus.textContent : "tidak ada status") + " / banner di " +
      Math.round(paBanner.getBoundingClientRect().top) + ", panel berakhir di " +
      Math.round(paPanel.getBoundingClientRect().bottom));
  portArahFrame.remove();

  // Gagal membuka folder log: alasannya tetap sampai ke pengguna lewat banner.
  const openFailFrame = await frame("openpathfail=1");
  const ofDoc = openFailFrame.contentWindow.document;
  const ofName = ofDoc.querySelector("#site-list .site-name");
  if (ofName) {
    ofName.click();
    await wait(600);
  }
  const ofComposer = [...ofDoc.querySelectorAll("#panel-body .composer-actions .link-btn")]
    .find((node) => node.textContent === "Composer install");
  if (ofComposer) {
    ofComposer.click();
    await wait(500);
  }
  const ofLogs = ofDoc.querySelector("#panel-body .composer-status .composer-log");
  if (ofLogs) {
    ofLogs.click();
    await wait(400);
  }
  const ofBanner = ofDoc.getElementById("banner");
  ok("composer: folder log yang tidak bisa dibuka menampilkan alasannya",
    ofBanner.className.includes("banner--error") &&
      ofBanner.textContent.includes("could not open") &&
      ofBanner.textContent.includes("access is denied"),
    ofBanner.textContent.slice(0, 90));
  openFailFrame.remove();

  // Banner Stop all / Start all: kata kerjanya mengikuti aksi yang benar-benar
  // dijalankan. Backend memakai "started" untuk setiap layanan yang disentuh,
  // termasuk yang baru dihentikan, jadi tanpa pemetaan ini "Stop all"
  // melaporkan layanan yang dihentikan sebagai "started".
  const stopFrame = await frame("stopall=sebagian");
  const stopDoc = stopFrame.contentWindow.document;
  stopDoc.getElementById("btn-toggle").click();
  await wait(900);
  const stopBanner = stopDoc.getElementById("banner-text").textContent;
  ok("Stop all: layanan yang dihentikan disebut stopped, bukan started",
    stopBanner.includes("stopped: apache, php") &&
      !stopBanner.includes("started:") &&
      stopBanner.includes("failed: mysql: still running"),
    stopBanner.replace(/\n/g, " / "));
  stopFrame.remove();

  const startFrame = await frame("norun=1");
  const startDoc = startFrame.contentWindow.document;
  startDoc.getElementById("btn-toggle").click();
  await wait(900);
  const startBanner = startDoc.getElementById("banner-text").textContent;
  ok("Start all: layanan yang dinyalakan disebut started",
    startBanner.includes("started: apache, php") && !startBanner.includes("stopped:"),
    startBanner.replace(/\n/g, " / "));
  startFrame.remove();

  // Keterangan per layanan dari backend: dulu tidak dibaca sama sekali, jadi
  // satu-satunya penjelasan kenapa sebuah layanan belum siap hilang.
  const detailText = "running, but port 9000 does not answer yet";
  const detailFrame = await frame("detail=" + encodeURIComponent(detailText));
  const detailDoc = detailFrame.contentWindow.document;
  const phpRow = [...detailDoc.querySelectorAll("#service-list .svc")].find((row) => row.textContent.includes("PHP"));
  const phpNote = phpRow ? phpRow.nextElementSibling : null;
  ok("service: keterangan dari backend tampil di bawah baris layanannya",
    !!phpNote && phpNote.className === "svc-detail" &&
      phpNote.textContent === detailText && phpRow.title === detailText,
    phpNote ? phpNote.textContent.slice(0, 70) : "tidak ada keterangan");
  const detailNotes = [...detailDoc.querySelectorAll("#service-list .svc-detail")].map((n) => n.textContent);
  const svcRow = (name) => [...detailDoc.querySelectorAll("#service-list .svc")].find((row) => row.textContent.includes(name));
  const duplikat = (row) => !!row && !!row.nextElementSibling && row.nextElementSibling.className === "svc-detail";
  // Penyaring harus bekerja pada keadaan yang benar-benar dikirim backend:
  // detail yang hanya mengulang kata keadaan tidak digambar dua kali.
  const ulangFrame = await frame("detail=stopped");
  const ulangDoc = ulangFrame.contentWindow.document;
  const barisDari = (doc, nama) => [...doc.querySelectorAll("#service-list .svc")]
    .find((row) => row.textContent.includes(nama));
  const keteranganDi = (doc, nama) => {
    const baris = barisDari(doc, nama);
    return baris && baris.nextElementSibling && baris.nextElementSibling.className === "svc-detail"
      ? baris.nextElementSibling.textContent : null;
  };
  ok("service: keterangan yang hanya mengulang keadaan tidak ditulis dua kali",
    keteranganDi(ulangDoc, "MariaDB") === null && keteranganDi(ulangDoc, "PHP") === null,
    "MariaDB " + JSON.stringify(keteranganDi(ulangDoc, "MariaDB")) +
      ", PHP " + JSON.stringify(keteranganDi(ulangDoc, "PHP")));
  ulangFrame.remove();
  detailFrame.remove();

  const plainFrame = await frame("detail=");
  const plainDoc = plainFrame.contentWindow.document;
  ok("service: keterangan kosong tidak menampilkan apa pun",
    plainDoc.querySelectorAll("#service-list .svc-detail").length === 0 &&
      [...plainDoc.querySelectorAll("#service-list .svc")].every((row) => row.title === ""),
    plainDoc.querySelectorAll("#service-list .svc-detail").length + " baris keterangan");
  plainFrame.remove();

  // Menu harus punya jalan keluar aplikasi. Aplikasi Windows tanpa Quit di
  // menunya terasa janggal, dan pengguna mencari jalan keluar di sana.
  document.getElementById("menu-button").click();
  await wait(250);
  const quitItem = [...document.querySelectorAll("#menu .menu-item")].find(
    (node) => node.querySelector(".label")?.textContent === "Quit Larasan",
  );
  const closeBefore = window.__CALLS__.filter((call) => call.cmd === "window_action").length;
  if (quitItem) {
    quitItem.click();
  }
  await wait(250);
  const closeCall = window.__CALLS__.filter((call) => call.cmd === "window_action").pop();
  ok("menu: ada item Quit yang menjalankan aksi tutup jendela",
    !!quitItem && !!closeCall && closeCall.args.action === "close" &&
      window.__CALLS__.filter((call) => call.cmd === "window_action").length === closeBefore + 1,
    quitItem ? "Quit Larasan -> " + JSON.stringify(closeCall && closeCall.args) : "tidak ada item Quit");

  // Panel Log harus punya jalan ke folder log, bukan hanya kartu Composer.
  document.getElementById("menu-button").click();
  await wait(200);
  const toolsNode = [...document.querySelectorAll("#menu .menu-item")].find(
    (node) => node.querySelector(".label")?.textContent === "Tools",
  );
  if (toolsNode) {
    toolsNode.dispatchEvent(new MouseEvent("mouseenter", { bubbles: false }));
  }
  await wait(200);
  const logNode = [...document.querySelectorAll("#menu .menu-item")].find(
    (node) => node.querySelector(".label")?.textContent === "Log",
  );
  if (logNode) {
    logNode.click();
  }
  await wait(500);
  const openLogsButton = [...document.querySelectorAll("#panel-body .panel-actions button")].find(
    (node) => node.textContent === "Open logs folder",
  );
  const logsBefore = window.__CALLS__.filter((call) => call.cmd === "open_path").length;
  if (openLogsButton) {
    openLogsButton.click();
    await wait(250);
  }
  const logsFolderCall = window.__CALLS__.filter((call) => call.cmd === "open_path").pop();
  ok("log: panel Log punya tombol Open logs folder yang membuka folder logs",
    !!openLogsButton && !!logsFolderCall && logsFolderCall.args.kind === "logs" &&
      window.__CALLS__.filter((call) => call.cmd === "open_path").length === logsBefore + 1,
    openLogsButton ? JSON.stringify(logsFolderCall && logsFolderCall.args) : "tidak ada tombol");

  // Catatan skrip Composer yang gagal ditulis tidak boleh menunjuk berkas log:
  // kalimatnya menyebut sebabnya sendiri.
  const noteFrame = await frame("composernote=0");
  const noteDoc = noteFrame.contentWindow.document;
  const noteName = noteDoc.querySelector("#site-list .site-name");
  if (noteName) {
    noteName.click();
    await wait(600);
  }
  const noteInstall = [...noteDoc.querySelectorAll("#panel-body .composer-actions button")].find(
    (node) => node.textContent === "Composer install",
  );
  if (noteInstall) {
    noteInstall.click();
    await wait(600);
  }
  const noteStatus = noteDoc.querySelector("#panel-body .composer-status");
  ok("composer: catatan yang gagal ditulis tidak menunjuk berkas log",
    !!noteStatus && noteStatus.textContent.includes("could not be written to the log") &&
      !noteStatus.textContent.includes("the log says why"),
    noteStatus ? noteStatus.textContent.slice(0, 120) : "tidak ada status");
  noteFrame.remove();

  // Galat backup: kalimat dari backend ditampilkan apa adanya, bukan dipotong
  // atau dibungkus ulang oleh UI.
  const backupFrame = await frame("backupfail=1");
  const backupDoc = backupFrame.contentWindow.document;
  backupDoc.getElementById("menu-button").click();
  await wait(200);
  const backupTools = [...backupDoc.querySelectorAll("#menu .menu-item")].find(
    (node) => node.querySelector(".label")?.textContent === "Tools",
  );
  if (backupTools) {
    backupTools.dispatchEvent(new MouseEvent("mouseenter", { bubbles: false }));
  }
  await wait(200);
  const backupDb = [...backupDoc.querySelectorAll("#menu .menu-item")].find(
    (node) => node.querySelector(".label")?.textContent === "Database...",
  );
  if (backupDb) {
    backupDb.click();
    await wait(600);
  }
  const dbBackupButton = [...backupDoc.querySelectorAll("#panel-body button")].find(
    (node) => node.textContent === "Back up MariaDB now",
  );
  if (dbBackupButton) {
    dbBackupButton.click();
    await wait(700);
  }
  // Jadwal otomatis berlaku untuk kedua mesin, dan panelnya harus menyebut
  // keduanya. Satu kalimat tanpa mesin membuat pemakai PostgreSQL tidak tahu
  // apakah databasenya ikut dijadwalkan.
  const backupOtomatis = backupDoc.querySelector("#panel-body .backup-otomatis");
  const teksOtomatis = backupOtomatis ? backupOtomatis.textContent : "";
  // Tiga baris terpisah: kalimat jadwal sendiri, lalu satu baris per mesin.
  // Kalimat yang menyatu benar isinya tetapi sulit dipindai.
  const barisMesin = [...backupDoc.querySelectorAll("#panel-body .backup-otomatis-mesin")]
    .map((node) => node.textContent);
  ok("database: jadwal otomatis menyebut MariaDB dan PostgreSQL",
    !teksOtomatis.includes("MariaDB:") &&
      teksOtomatis.includes("MariaDB and PostgreSQL") &&
      barisMesin.length === 2 &&
      barisMesin[0].startsWith("MariaDB:") &&
      barisMesin[1].startsWith("PostgreSQL:"),
    JSON.stringify([teksOtomatis.slice(0, 80), barisMesin]));

  // Panel adalah DIV di dalam .app, jadi peredupnya adalah bayangan panel itu
  // sendiri; dialog::backdrop tidak pernah menjangkaunya.
  const panelNode = backupDoc.getElementById("panel");
  const gayaPanel = panelNode ? backupDoc.defaultView.getComputedStyle(panelNode) : null;
  ok("panel: punya bayangan tegas sebagai peredup, bukan hanya ::backdrop",
    !!gayaPanel && gayaPanel.boxShadow !== "none" &&
      gayaPanel.boxShadow.includes("rgba(15, 23, 42, 0.28)"),
    gayaPanel ? gayaPanel.boxShadow : "tidak ada panel");

  // Dua tombol SQLsan di panel Database harus bisa dibedakan dari labelnya.
  const tombolSql = [...backupDoc.querySelectorAll("#panel-body .link-btn")]
    .map((node) => node.textContent)
    .filter((teks) => teks.startsWith("Open in SQLsan"));
  ok("Database: tombol Open in SQLsan menyebut mesinnya dan tidak kembar",
    tombolSql.length === 2 &&
      tombolSql[0] === "Open in SQLsan (MariaDB)" &&
      tombolSql[1] === "Open in SQLsan (PostgreSQL)" &&
      new Set(tombolSql).size === 2,
    tombolSql.join(" | "));

  // Tiap tombol mesin harus duduk di blok databasenya sendiri, dan tidak ada
  // tombol SQLsan yang tertinggal di luar blok.
  const blokDb = [...backupDoc.querySelectorAll("#panel-body .db-block")];
  const blokMesin = (mesin) => blokDb.find((node) => node.dataset.engine === mesin) ?? null;
  const blokMaria = blokMesin("mysql");
  const blokPg = blokMesin("postgres");
  const sqlsanDi = (blok) => blok
    ? [...blok.querySelectorAll(".panel-btn")].filter((b) => b.textContent.startsWith("Open in SQLsan"))
    : [];
  const semuaSqlsan = [...backupDoc.querySelectorAll("#panel-body .panel-btn")]
    .filter((b) => b.textContent.startsWith("Open in SQLsan"));
  ok("Database: tombol SQLsan MariaDB duduk di blok MariaDB",
    blokDb.length === 2 && !!blokMaria &&
      sqlsanDi(blokMaria).length === 1 &&
      sqlsanDi(blokMaria)[0].textContent === "Open in SQLsan (MariaDB)" &&
      (blokMaria.textContent ?? "").includes("MariaDB: ") &&
      !(blokMaria.textContent ?? "").includes("PostgreSQL"),
    blokMaria ? (blokMaria.textContent ?? "").slice(0, 90) : "tidak ada blok mysql");
  ok("Database: tombol SQLsan PostgreSQL duduk di blok PostgreSQL",
    !!blokPg &&
      sqlsanDi(blokPg).length === 1 &&
      sqlsanDi(blokPg)[0].textContent === "Open in SQLsan (PostgreSQL)" &&
      (blokPg.textContent ?? "").includes("PostgreSQL: ") &&
      !(blokPg.textContent ?? "").includes("MariaDB"),
    blokPg ? (blokPg.textContent ?? "").slice(0, 90) : "tidak ada blok postgres");
  ok("Database: tidak ada tombol SQLsan di luar blok databasenya",
    semuaSqlsan.length === 2 && semuaSqlsan.every((b) => !!b.closest(".db-block")),
    semuaSqlsan.map((b) => (b.closest(".db-block") ? "di blok" : "di luar blok")).join(" | "));

  const backupBanner = backupDoc.getElementById("banner-text").textContent;
  ok("database: galat backup tampil sebagai kalimat dari backend apa adanya",
    backupBanner.includes("Backup of database larasan failed") &&
      backupBanner.includes("could not read the database") &&
      backupBanner.includes("backup.log") &&
      !backupBanner.includes("Got error"),
    backupBanner.slice(0, 120));
  backupFrame.remove();

  // Pemeriksaan penutup: selalu yang terakhir. Kalau proses berhenti di
  // tengah, pemeriksaan ini tidak terdaftar dan jumlah hasil tidak lagi sama
  // dengan patokan, jadi pemotongan tidak bisa lolos sebagai hasil yang lebih
  // pendek.
  ok("penutup: seluruh pemeriksaan dijalankan sampai akhir", true, "selesai");
  const outNode = document.getElementById("out");
  outNode.textContent = JSON.stringify(results);
  // Penanda bahwa halaman benar-benar sampai akhir, bukan berhenti karena
  // anggaran waktu maya habis.
  outNode.setAttribute("data-done", "1");
})().catch((error) => {
  document.getElementById("out").textContent = JSON.stringify([{ name: "pemeriksaan berhenti", pass: false, detail: String(error) }]);
});
`;

// Patokan pemeriksaan dibaca dari daftar tertulis, bukan dihitung dari sumber.
// Patokan yang menghitung dirinya sendiri ikut mengecil saat satu pemeriksaan
// dihapus, jadi harness tetap hijau padahal pemeriksaannya sudah hilang. Daftar
// ini yang jadi kebenaran: nama yang tidak muncul berarti gagal, dan
// pemeriksaan yang jalan tanpa nama terdaftar juga gagal.
const daftarPatokan = join(here, "expected-checks.txt");
if (!existsSync(daftarPatokan)) {
  console.error(`harness/expected-checks.txt tidak ada (${daftarPatokan})`);
  process.exit(2);
}
const expectedNames = readFileSync(daftarPatokan, "utf8")
  .split("\n")
  .map((baris) => baris.trim())
  .filter((baris) => baris !== "" && !baris.startsWith("#"));
const expectedChecks = expectedNames.length;
if (expectedChecks === 0) {
  console.error("harness/expected-checks.txt tidak memuat satu nama pun");
  process.exit(2);
}
const patokanGanda = expectedNames.filter((nama, posisi) => expectedNames.indexOf(nama) !== posisi);
if (patokanGanda.length > 0) {
  console.error(`harness/expected-checks.txt memuat nama ganda: ${[...new Set(patokanGanda)].join(" | ")}`);
  process.exit(2);
}
const patokanSet = new Set(expectedNames);

// Skrip halaman disimpan sebagai template String.raw, jadi node --check pada
// berkas ini tidak membuktikan skrip yang benar-benar dikirim ke halaman bisa
// diurai: dua `const` bernama sama di lingkup yang sama lolos di sini dan baru
// meledak di peramban, dengan keluaran kosong. Karena itu skripnya ditulis ke
// berkas lalu diurai dengan node --check sebelum peramban dijalankan.
const skripHalaman = checks;
const berkasSkrip = join(tmpdir(), `larasan-checks-${process.pid}.js`);
writeFileSync(berkasSkrip, skripHalaman);
try {
  execFileSync(process.execPath, ["--check", berkasSkrip], { stdio: "pipe" });
} catch (error) {
  const keluaran = [error.stderr, error.stdout]
    .filter(Boolean)
    .map((buf) => buf.toString())
    .join("\n")
    .trim();
  console.error(`skrip halaman tidak bisa diurai (${berkasSkrip}):`);
  console.error(keluaran || String(error.message));
  process.exit(2);
}

// Nama tingkat atas yang dipakai dua kali juga ditolak di sini, supaya benturan
// antar-perubahan ketahuan di pohon sendiri, bukan saat dua branch digabung.
const namaTingkatAtas = [...skripHalaman.matchAll(/^(?:const|let|var|function)\s+([A-Za-z_$][\w$]*)/gm)]
  .map((cocok) => cocok[1]);
const namaGanda = namaTingkatAtas.filter((nama, posisi) => namaTingkatAtas.indexOf(nama) !== posisi);
if (namaGanda.length > 0) {
  console.error(`skrip halaman mendeklarasikan nama yang sama lebih dari sekali: ${[...new Set(namaGanda)].join(", ")}`);
  process.exit(2);
}

const marker = '<script type="module" src="main.js"></script>';
const html = readFileSync(join(dist, "index.html"), "utf8");
if (!html.includes(marker)) {
  console.error("dist/index.html tidak memuat <script type=\"module\" src=\"main.js\">");
  process.exit(2);
}
// Galat halaman dicatat di #page-errors supaya halaman yang berhenti tanpa
// keluaran bisa dijelaskan, bukan hanya dilaporkan kosong.
const penangkapGalat = `<pre id="page-errors" style="display:none"></pre><script>
window.__PAGE_ERRORS__ = [];
const catatGalat = (teks) => {
  window.__PAGE_ERRORS__.push(String(teks));
  const node = document.getElementById("page-errors");
  if (node) node.textContent = JSON.stringify(window.__PAGE_ERRORS__);
};
addEventListener("error", (event) => catatGalat(event.message || event.error));
addEventListener("unhandledrejection", (event) => catatGalat(event.reason));
</script>`;
const isiVersi = (teks) => teks.replaceAll("__VERSI_APP__", APP_VERSION);
const page = isiVersi(html)
  .replace(marker, `<pre id="out" style="display:none"></pre>${penangkapGalat}<script>window.__APP_VERSION__ = "__VERSI_APP__";</script><script src="/mock-tauri.js"></script><script src="/checks.js"></script>${marker}`)
  .replace("</body>", `<pre id="out" style="display:none"></pre></body>`);

const types = { ".js": "text/javascript", ".css": "text/css", ".html": "text/html; charset=utf-8" };
const server = createServer((request, response) => {
  const path = (request.url || "/").split("?")[0];
  if (path === "/" || path === "/index.html") {
    response.writeHead(200, { "content-type": types[".html"] });
    response.end(isiVersi(html.replace(marker, `<pre id="out" style="display:none"></pre><script>window.__APP_VERSION__ = "__VERSI_APP__";</script><script src="/mock-tauri.js"></script><script src="/checks.js"></script>${marker}`)));
    return;
  }
  if (path === "/mock-tauri.js") {
    response.writeHead(200, { "content-type": types[".js"] });
    response.end(readFileSync(join(here, "mock-tauri.js")));
    return;
  }
  if (path === "/checks.js") {
    response.writeHead(200, { "content-type": types[".js"] });
    response.end(checks);
    return;
  }
  const file = join(dist, path.replace(/^\//, ""));
  if (existsSync(file)) {
    response.writeHead(200, { "content-type": types[extname(file)] || "application/octet-stream" });
    response.end(readFileSync(file));
    return;
  }
  response.writeHead(404);
  response.end("not found");
});

server.listen(port, "127.0.0.1", () => {
  const child = spawn(chrome, [
    "--headless=new",
    "--no-sandbox",
    "--disable-gpu",
    "--hide-scrollbars",
    `--window-size=${process.env.SHOOT_SIZE || "1024,700"}`,
    // Anggaran waktu maya harus cukup untuk seluruh pemeriksaan. Nilai lama
    // 90000 habis sebelum bagian terakhir, dan bagian yang belum sempat jalan
    // hilang tanpa galat: hasilnya tampak lulus padahal beberapa pemeriksaan
    // tidak pernah dijalankan. 240000 habis lagi setelah panel Profiles
    // mendapat editor profil dan pemeriksaan switch; pemeriksaan penutup yang
    // menangkapnya (bukan anggaran yang lebih longgar), jadi angkanya
    // dinaikkan secukupnya, bukan pemeriksaannya yang dikurangi.
    "--virtual-time-budget=360000",
    ...(process.env.SHOOT ? [`--screenshot=${process.env.SHOOT}`] : ["--dump-dom"]),
    `http://127.0.0.1:${port}/index.html${
      process.env.SHOOT
        ? `?shoot=${process.env.SHOOT_VIEW || "proses"}${process.env.SHOOT_QUERY ? `&${process.env.SHOOT_QUERY}` : ""}`
        : ""
    }`,
  ]);
  let dom = "";
  child.stdout.on("data", (chunk) => {
    dom += chunk.toString();
  });
  // Tanpa ini, peramban yang gagal dijalankan berakhir sebagai galat spawn
  // yang tidak tertangani dan seluruh pemeriksaan hilang tanpa penjelasan.
  child.on("error", (error) => {
    console.error(`Peramban tidak bisa dijalankan (${chrome}): ${error.message}`);
    server.close();
    process.exit(2);
  });
  // Batas waktu nyata untuk seluruh proses: pemeriksaan yang menggantung tidak
  // boleh menggantungkan CI tanpa batas.
  const watchdog = setTimeout(() => {
    console.error("pemeriksaan tidak selesai dalam 180 detik; proses peramban dihentikan");
    try {
      child.kill("SIGKILL");
    } catch {
      // Sudah berhenti.
    }
    server.close();
    process.exit(1);
  }, 180000);
  watchdog.unref?.();

  child.on("close", () => {
    clearTimeout(watchdog);
    server.close();
    // Mode tangkapan layar: peramban menulis PNG, bukan DOM, jadi tidak ada
    // hasil pemeriksaan yang bisa dibandingkan di sini.
    if (process.env.SHOOT) {
      console.log(`tangkapan layar ditulis ke ${process.env.SHOOT}`);
      process.exit(0);
    }
    const match = dom.match(/<pre id="out"[^>]*>([\s\S]*?)<\/pre>/);
    const galatHalaman = dom.match(/<pre id="page-errors"[^>]*>([\s\S]*?)<\/pre>/);
    const galatTeks = galatHalaman ? galatHalaman[1].trim() : "";
    if (!match || match[1].trim() === "") {
      console.error(
        "halaman tidak menghasilkan keluaran sama sekali (bukan pemeriksaan yang merah): " +
          "skrip pemeriksaan berhenti sebelum menulis hasil.",
      );
      if (galatTeks !== "") {
        console.error(`galat halaman: ${galatTeks}`);
      } else {
        console.error("tidak ada galat halaman yang tercatat; kemungkinan peramban gagal dimuat.");
      }
      process.exit(1);
    }
    let results;
    try {
      results = JSON.parse(match[1].replace(/&quot;/g, '"').replace(/&amp;/g, "&").replace(/&lt;/g, "<").replace(/&gt;/g, ">").replace(/&#39;/g, "'"));
    } catch (error) {
      console.error("keluaran tidak bisa dibaca:", match[1].slice(0, 400));
      process.exit(1);
    }
    const failed = results.filter((item) => !item.pass);
    const done = /data-done="1"/.test(dom);
    const ranNames = new Set(results.map((item) => item.name));
    const missing = expectedNames.filter((name) => !ranNames.has(name));
    // Pemeriksaan yang jalan tapi tidak terdaftar juga kesalahan: bisa berarti
    // nama berubah tanpa daftar ikut diubah, atau pemeriksaan lama diganti diam-diam.
    const extra = results.map((item) => item.name).filter((name) => !patokanSet.has(name));
    const ganda = results
      .map((item) => item.name)
      .filter((name, posisi, semua) => semua.indexOf(name) !== posisi);
    const counts = {
      patokan: expectedChecks,
      dijalankan: results.length,
      lulus: results.length - failed.length,
      selisih: expectedChecks - results.length,
      hilang: missing.length,
      takTerdaftar: extra.length,
    };
    if (asJson) {
      console.log(
        JSON.stringify({ results, failed: failed.length, counts, done, missing, extra, ganda }, null, 2),
      );
    } else {
      for (const item of results) {
        console.log(`${item.pass ? "OK  " : "FAIL"} ${item.name}${item.detail ? "  [" + item.detail + "]" : ""}`);
      }
      console.log(
        `\npatokan ${counts.patokan} · dijalankan ${counts.dijalankan} · lulus ${counts.lulus}` +
          (counts.selisih === 0 ? "" : ` · selisih ${counts.selisih}`),
      );
      if (missing.length > 0) {
        console.log(`pemeriksaan yang tidak muncul (${missing.length}):`);
        for (const name of missing) {
          console.log(`  - ${name}`);
        }
      }
      if (extra.length > 0) {
        console.log(`pemeriksaan yang jalan tapi tidak terdaftar di expected-checks.txt (${extra.length}):`);
        for (const name of extra) {
          console.log(`  + ${name}`);
        }
      }
      if (ganda.length > 0) {
        console.log(`pemeriksaan yang berjalan lebih dari sekali (${ganda.length}):`);
        for (const name of [...new Set(ganda)]) {
          console.log(`  x ${name}`);
        }
      }
    }
    if (!done) {
      console.error(
        "halaman berhenti sebelum selesai (anggaran waktu maya habis atau UI tidak selesai dimuat): pemeriksaan tidak lengkap",
      );
      process.exit(1);
    }
    if (missing.length > 0 || extra.length > 0 || ganda.length > 0) {
      console.error(
        `daftar pemeriksaan tidak cocok: patokan ${expectedChecks}, dijalankan ${results.length}, ` +
          `tidak muncul ${missing.length}, tak terdaftar ${extra.length}, ganda ${ganda.length}`,
      );
      process.exit(1);
    }
    if (counts.selisih !== 0) {
      console.error(
        `jumlah pemeriksaan tidak sama dengan patokan: patokan ${counts.patokan}, dijalankan ${counts.dijalankan}, selisih ${counts.selisih}`,
      );
      process.exit(1);
    }
    process.exit(failed.length === 0 ? 0 : 1);
  });
});
