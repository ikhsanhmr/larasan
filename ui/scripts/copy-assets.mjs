import { copyFileSync, mkdirSync } from "node:fs";

mkdirSync("dist", { recursive: true });
copyFileSync("index.html", "dist/index.html");
copyFileSync("styles.css", "dist/styles.css");
// Ikon aplikasi disalin dari set ikon jendela, bukan digambar ulang: layar
// sambutan, penanda merek, dan favicon memakai berkas yang sama dengan
// taskbar dan judul jendela.
// 128x128@2x.png (256 px) dipakai untuk icon.png, bukan 128x128.png: ikon bilah
// judul, penanda merek, dan logo layar sambutan memakainya pada DPI 200-300 %,
// dan 256 px aman sampai 300 % tanpa berkas baru.
copyFileSync("../src-tauri/icons/128x128@2x.png", "dist/icon.png");
copyFileSync("../src-tauri/icons/32x32.png", "dist/icon-32.png");
// Favicon 48 px untuk layar berkerapatan tinggi; 32 px tetap ada untuk yang lama.
copyFileSync("../src-tauri/icons/icon-48.png", "dist/icon-48.png");
console.log("aset UI disalin ke dist/");
