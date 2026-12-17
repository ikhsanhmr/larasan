import { copyFileSync, mkdirSync } from "node:fs";

mkdirSync("dist", { recursive: true });
copyFileSync("index.html", "dist/index.html");
copyFileSync("styles.css", "dist/styles.css");
console.log("aset UI disalin ke dist/");
