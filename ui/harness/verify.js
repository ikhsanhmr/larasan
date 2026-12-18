#!/usr/bin/env node
// verify.js — jalankan UI hasil `npm run build` di Chromium headless dengan
// jembatan Tauri tiruan (mock-tauri.js) dan cetak hasil pemeriksaan.
//
// Pakai:  node ui/harness/verify.js
//         CHROME=/usr/bin/chromium node ui/harness/verify.js
//         node ui/harness/verify.js --port 8899 --json
//
// Keluar dengan kode 1 bila ada pemeriksaan yang gagal. Butuh `npm run build`
// lebih dulu (dist/main.js, dist/bridge.js, dist/styles.css, dist/index.html).

import { spawn } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import { createServer } from "node:http";
import { dirname, extname, join } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const dist = join(here, "..", "dist");
const args = process.argv.slice(2);
const flag = (name, fallback) => {
  const index = args.indexOf(name);
  return index >= 0 && args[index + 1] ? args[index + 1] : fallback;
};
const asJson = args.includes("--json");
const port = Number(flag("--port", "8788"));
const chrome = process.env.CHROME || flag("--chrome", "google-chrome");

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
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
const click = (id) => document.getElementById(id).click();
const item = (label) => [...document.querySelectorAll("#menu .menu-item")].find((n) => n.querySelector(".label")?.textContent === label);
const type = (node, value) => { node.value = value; node.dispatchEvent(new Event("input", { bubbles: true })); };
const openQuick = async (kind) => {
  click("menu-button");
  await wait(140);
  const quick = item("Quick app");
  quick.dispatchEvent(new MouseEvent("mouseenter", { bubbles: false }));
  await wait(80);
  item(kind).click();
  await wait(260);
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

  const theme = [...document.querySelectorAll("#panel-body select")][1];
  theme.value = "dark";
  theme.dispatchEvent(new Event("change", { bubbles: true }));
  await wait(400);
  const themeSave = window.__CALLS__.filter((c) => c.cmd === "save_settings").pop();
  ok("ganti tema mengirim pengaturan lengkap", themeSave && themeSave.args.settings.theme === "dark" && themeSave.args.settings.http_port === 80, JSON.stringify(themeSave && { http_port: themeSave.args.settings.http_port, theme: themeSave.args.settings.theme }));
  ok("tema gelap terpasang", document.documentElement.dataset.theme === "dark");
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
  const syncBanner = async (query) => {
    const frameNode = await frame(query);
    const doc = frameNode.contentWindow.document;
    const button = [...doc.querySelectorAll("#port-list .link-btn")].find((node) => node.textContent === "Sync sites");
    button.click();
    await wait(450);
    const node = doc.getElementById("banner");
    const result = { text: node.textContent, title: node.title, kind: node.className };
    frameNode.remove();
    return result;
  };

  const reloaded = await syncBanner("sync=reloaded");
  ok("sync: Apache disebut restarted, bukan reloaded", reloaded.text === "3 vhost files written, hosts updated, Apache restarted.", reloaded.text);
  const nginx = await syncBanner("sync=nginx");
  ok("sync: Nginx disebut reloaded", nginx.text === "3 vhost files written, hosts updated, Nginx reloaded.", nginx.text);
  const unchanged = await syncBanner("sync=unchanged");
  ok("sync: konfigurasi tidak berubah tidak mengaku restart",
    unchanged.text === "3 vhost files written, hosts unchanged. No site configuration changed, so Apache was left running.",
    unchanged.text);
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

  document.getElementById("out").textContent = JSON.stringify(results);
})().catch((error) => {
  document.getElementById("out").textContent = JSON.stringify([{ name: "pemeriksaan berhenti", pass: false, detail: String(error) }]);
});
`;

const marker = '<script type="module" src="main.js"></script>';
const html = readFileSync(join(dist, "index.html"), "utf8");
if (!html.includes(marker)) {
  console.error("dist/index.html tidak memuat <script type=\"module\" src=\"main.js\">");
  process.exit(2);
}
const page = html
  .replace(marker, `<pre id="out" style="display:none"></pre><script src="/mock-tauri.js"></script><script src="/checks.js"></script>${marker}`)
  .replace("</body>", `<pre id="out" style="display:none"></pre></body>`);

const types = { ".js": "text/javascript", ".css": "text/css", ".html": "text/html; charset=utf-8" };
const server = createServer((request, response) => {
  const path = (request.url || "/").split("?")[0];
  if (path === "/" || path === "/index.html") {
    response.writeHead(200, { "content-type": types[".html"] });
    response.end(html.replace(marker, `<pre id="out" style="display:none"></pre><script src="/mock-tauri.js"></script><script src="/checks.js"></script>${marker}`));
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
    "--window-size=1024,700",
    "--virtual-time-budget=45000",
    "--dump-dom",
    `http://127.0.0.1:${port}/index.html`,
  ]);
  let dom = "";
  child.stdout.on("data", (chunk) => {
    dom += chunk.toString();
  });
  child.on("close", () => {
    server.close();
    const match = dom.match(/<pre id="out"[^>]*>([\s\S]*?)<\/pre>/);
    if (!match) {
      console.error("halaman tidak menghasilkan keluaran (Chrome gagal atau UI tidak selesai dimuat)");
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
    if (asJson) {
      console.log(JSON.stringify({ results, failed: failed.length }, null, 2));
    } else {
      for (const item of results) {
        console.log(`${item.pass ? "OK  " : "FAIL"} ${item.name}${item.detail ? "  [" + item.detail + "]" : ""}`);
      }
      console.log(`\n${results.length - failed.length}/${results.length} pemeriksaan lulus`);
    }
    process.exit(failed.length === 0 ? 0 : 1);
  });
});
