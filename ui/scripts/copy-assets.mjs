import { copyFileSync, mkdirSync } from "node:fs";

mkdirSync("dist", { recursive: true });
copyFileSync("index.html", "dist/index.html");
copyFileSync("styles.css", "dist/styles.css");
// Ikon aplikasi disalin dari set ikon jendela, bukan digambar ulang: layar
// sambutan, penanda merek, dan favicon memakai berkas yang sama dengan
// taskbar dan judul jendela.
copyFileSync("../src-tauri/icons/128x128.png", "dist/icon.png");
copyFileSync("../src-tauri/icons/32x32.png", "dist/icon-32.png");
console.log("aset UI disalin ke dist/");
