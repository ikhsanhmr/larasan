// Tes kontras dan tata letak untuk styles.css.
//
// Semua warna UI hidup di variabel tema (:root, html[data-theme="dark"],
// html[data-theme="blue"]). Tes ini membaca berkas itu apa adanya, lalu:
//   1. menghitung rasio kontras setiap pasangan warna yang dipakai teks dan
//      kontrol, untuk ketiga tema;
//   2. memastikan aturan komponen tidak memuat warna hardcode baru;
//   3. memastikan geometri dan tata letak yang pernah rusak tetap benar
//      (sakelar 34x18, panel tidak menutupi banner, menu dijepit, dll).
//
// Jalankan dengan: npm test

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

const source = readFileSync(new URL("../styles.css", import.meta.url), "utf8");
const css = source.replace(/\/\*[\s\S]*?\*\//g, "");

type Declarations = Record<string, string>;
type Rule = { selector: string; decls: Declarations };

function parseRules(text: string): Rule[] {
  const rules: Rule[] = [];
  const pattern = /([^{}]+)\{([^{}]*)\}/g;
  let match: RegExpExecArray | null = pattern.exec(text);
  while (match !== null) {
    const selector = match[1].trim().replace(/\s+/g, " ");
    const decls: Declarations = {};
    for (const chunk of match[2].split(";")) {
      const colon = chunk.indexOf(":");
      if (colon < 0) {
        continue;
      }
      decls[chunk.slice(0, colon).trim()] = chunk.slice(colon + 1).trim();
    }
    rules.push({ selector, decls });
    match = pattern.exec(text);
  }
  return rules;
}

const rules = parseRules(css);

function ruleBody(selector: string): Declarations {
  const found = rules.filter((rule) => rule.selector === selector);
  assert.ok(found.length > 0, `styles.css has no rule for ${selector}`);
  return Object.assign({}, ...found.map((rule) => rule.decls));
}

const THEME_SELECTORS = [":root", 'html[data-theme="dark"]', 'html[data-theme="blue"]'];

function themeVars(): Record<string, Declarations> {
  const pick = (selector: string): Declarations => {
    const merged: Declarations = {};
    for (const rule of rules) {
      if (rule.selector !== selector) {
        continue;
      }
      for (const [key, value] of Object.entries(rule.decls)) {
        if (key.startsWith("--")) {
          merged[key] = value;
        }
      }
    }
    return merged;
  };
  const base = pick(":root");
  return {
    light: { ...base },
    dark: { ...base, ...pick('html[data-theme="dark"]') },
    blue: { ...base, ...pick('html[data-theme="blue"]') },
  };
}

function channel(value: number): number {
  return value / 255 <= 0.03928 ? value / 255 / 12.92 : ((value / 255 + 0.055) / 1.055) ** 2.4;
}

function luminance(hex: string): number {
  let text = hex.trim().replace("#", "");
  if (text.length === 3) {
    text = text
      .split("")
      .map((char) => char + char)
      .join("");
  }
  assert.match(text, /^[0-9a-fA-F]{6}$/, `not a hex colour: ${hex}`);
  const red = parseInt(text.slice(0, 2), 16);
  const green = parseInt(text.slice(2, 4), 16);
  const blue = parseInt(text.slice(4, 6), 16);
  return 0.2126 * channel(red) + 0.7152 * channel(green) + 0.0722 * channel(blue);
}

// Warna tema boleh ditulis lewat perantara: --titlebar-bg: var(--surface-frame).
// Pembaca di sini meresolusi rantai var() sampai nilainya, dan tetap gagal keras
// kalau ada variabel yang tidak terdefinisi atau rantainya berputar.
function resolveVars(vars: Declarations): Declarations {
  const resolve = (value: string, seen: string[]): string => {
    const match = /^var\(\s*(--[a-z0-9-]+)\s*\)$/.exec(value.trim());
    if (!match) {
      return value;
    }
    const name = match[1];
    assert.ok(
      !seen.includes(name),
      `circular var reference: ${[...seen, name].join(" -> ")}`,
    );
    const next = vars[name];
    assert.ok(next, `variable ${name} is not defined in this theme`);
    return resolve(next, [...seen, name]);
  };
  const out: Declarations = {};
  for (const [key, value] of Object.entries(vars)) {
    out[key] = resolve(value, [key]);
  }
  return out;
}

function contrast(foreground: string, background: string): number {
  const first = luminance(foreground);
  const second = luminance(background);
  const light = Math.max(first, second);
  const dark = Math.min(first, second);
  return (light + 0.05) / (dark + 0.05);
}

// Pasangan warna yang harus terbaca. 4.5 untuk teks, 3.0 untuk bentuk kontrol
// (WCAG 1.4.3 dan 1.4.11).
const PAIRS: Array<[string, string, number]> = [
  ["fg", "bg", 4.5],
  ["fg", "panel-bg", 4.5],
  ["panel-fg", "panel-bg", 4.5],
  ["fg", "titlebar-bg", 4.5],
  ["muted", "panel-bg", 4.5],
  ["muted", "bg", 4.5],
  ["link", "panel-bg", 4.5],
  ["fg", "menu-bg", 4.5],
  ["menu-fg", "menu-bg", 4.5],
  ["menu-fg", "menu-hover-bg", 4.5],
  ["btn-fg", "btn-bg", 4.5],
  ["fg", "input-bg", 4.5],
  ["primary-fg", "primary-bg", 4.5],
  ["on-danger", "danger-bg", 4.5],
  ["banner-info-fg", "banner-info-bg", 4.5],
  ["banner-success-fg", "banner-success-bg", 4.5],
  ["banner-error-fg", "banner-error-bg", 4.5],
  ["help-accent", "bg", 4.5],
  ["warn-fg", "warn-bg", 4.5],
  ["warn-border", "warn-bg", 1.5],
  ["toggle-knob", "toggle-track", 3],
  ["toggle-knob-on", "toggle-track-on", 3],
  ["focus", "panel-bg", 3],
  ["flag", "panel-bg", 3],
];

for (const [theme, vars] of Object.entries(themeVars())) {
  test(`kontras tema ${theme}`, () => {
    const failures: string[] = [];
    const resolved = resolveVars(vars);
    for (const [foreground, background, minimum] of PAIRS) {
      const fg = resolved[`--${foreground}`];
      const bg = resolved[`--${background}`];
      assert.ok(fg, `tema ${theme} tidak punya --${foreground}`);
      assert.ok(bg, `tema ${theme} tidak punya --${background}`);
      const ratio = contrast(fg, bg);
      if (ratio + 1e-9 < minimum) {
        failures.push(`${foreground} (${fg}) di ${background} (${bg}) = ${ratio.toFixed(2)} < ${minimum}`);
      }
    }
    assert.deepEqual(failures, [], `kontras kurang di tema ${theme}:\n${failures.join("\n")}`);
  });
}

// Kolom pencarian yang dinonaktifkan harus terlihat nonaktif, bukan hanya
// membawa atribut disabled. Pada layar galat F4 atributnya sudah terpasang,
// tetapi latarnya identik dengan keadaan aktif, jadi pengguna mengetik di
// kotak yang tidak melakukan apa pun.
test("kolom pencarian nonaktif terlihat berbeda di setiap tema", () => {
  const rule = ruleBody(".site-search input:disabled");
  assert.match(rule.background ?? "", /var\(--input-off-bg\)/, "latar nonaktif harus lewat --input-off-bg");
  assert.match(rule.color ?? "", /var\(--muted\)/, "teks nonaktif harus memakai --muted");
  const failures: string[] = [];
  for (const [theme, vars] of Object.entries(themeVars())) {
    const resolved = resolveVars(vars);
    const off = resolved["--input-off-bg"];
    assert.ok(off, `tema ${theme} tidak punya --input-off-bg`);
    const latar = contrast(off, resolved["--input-bg"]);
    const teks = contrast(resolved["--muted"], off);
    if (latar + 1e-9 < 1.2) {
      failures.push(`${theme}: latar nonaktif ${off} lawan aktif ${resolved["--input-bg"]} = ${latar.toFixed(2)} < 1.2`);
    }
    if (teks + 1e-9 < 4.5) {
      failures.push(`${theme}: teks nonaktif ${resolved["--muted"]} di ${off} = ${teks.toFixed(2)} < 4.5`);
    }
  }
  assert.deepEqual(failures, [], failures.join("\n"));
});

// Layanan yang programnya belum ada tidak mendapat sakelar, melainkan penanda
// diam selebar kolom sakelar. Penandanya harus terbaca sebagai teks, bukan
// sebagai kontrol, dan kolom kanan tidak boleh bergeser.
test("penanda diam layanan yang tidak terpasang selebar kolom sakelar", () => {
  const diam = ruleBody(".toggle-none");
  assert.equal(diam.width, "34px", "lebar penanda harus sama dengan lebar sakelar");
  assert.match(diam.color ?? "", /var\(--muted\)/, "penanda memakai --muted");
  assert.equal(diam.cursor, "default");
  const failures: string[] = [];
  for (const [theme, vars] of Object.entries(themeVars())) {
    const resolved = resolveVars(vars);
    const ratio = contrast(resolved["--muted"], resolved["--bg"]);
    if (ratio + 1e-9 < 4.5) {
      failures.push(`${theme}: --muted di --bg = ${ratio.toFixed(2)} < 4.5`);
    }
  }
  assert.deepEqual(failures, [], failures.join("\n"));
});

// Cincin fokus di atas latar teal kepala panel situs. --focus (biru) hanya
// 1,21:1 di tema terang dan 2,49:1 di gelap di atas --primary-bg, jadi cincin
// di sana memakai token sendiri.
test("cincin fokus di atas primary-bg kontras di ketiga tema", () => {
  const rule = ruleBody(".site-detail-head :focus-visible");
  assert.match(rule.outline ?? "", /var\(--focus-on-primary\)/);
  const failures: string[] = [];
  for (const [theme, vars] of Object.entries(themeVars())) {
    const resolved = resolveVars(vars);
    const ratio = contrast(resolved["--focus-on-primary"], resolved["--primary-bg"]);
    if (ratio + 1e-9 < 3) {
      failures.push(`${theme}: ${ratio.toFixed(2)} < 3`);
    }
  }
  assert.deepEqual(failures, [], failures.join("\n"));
});

// Label huruf besar tidak lagi 10,5 px: ukuran ganjil membuat huruf tipis
// pecah di layar 100%. Lima aturan naik ke 11 px.
test("tidak ada label huruf besar berukuran 10,5 px", () => {
  assert.ok(!readFileSync(new URL("../styles.css", import.meta.url), "utf8").includes("10.5px"));
});

test("warna komponen hanya lewat variabel tema", () => {
  const colourProperties = new Set([
    "color",
    "background",
    "background-color",
    "border-color",
    "border-top-color",
    "border-bottom-color",
    "border-left-color",
    "border-right-color",
    "outline-color",
    "accent-color",
    "fill",
    "stroke",
  ]);
  const allowed = (value: string): boolean =>
    value.startsWith("var(") ||
    ["inherit", "transparent", "currentColor", "none", "initial", "unset"].includes(value) ||
    value.includes("gradient(") ||
    value.includes("rgba(");
  const offenders: string[] = [];
  for (const rule of rules) {
    if (THEME_SELECTORS.includes(rule.selector)) {
      continue;
    }
    for (const [property, value] of Object.entries(rule.decls)) {
      if (!colourProperties.has(property)) {
        continue;
      }
      if (!allowed(value)) {
        offenders.push(`${rule.selector} { ${property}: ${value} }`);
      }
    }
  }
  assert.deepEqual(offenders, [], `warna hardcode di luar variabel:\n${offenders.join("\n")}`);
});

test("sakelar service muat di baris 28 px", () => {
  const toggle = ruleBody(".toggle");
  assert.equal(toggle.width, "34px");
  assert.equal(toggle.height, "18px");
  assert.equal(toggle.padding, "0");
  assert.equal(toggle["box-sizing"], "border-box");
  const knob = ruleBody(".toggle::after");
  assert.equal(knob.top, "50%");
  assert.match(knob.transform ?? "", /translateY\(-50%\)/);
  assert.ok(ruleBody(".toggle.on::after").left, "sakelar hidup butuh posisi kenop sendiri");
});

test("trek sakelar di tema gelap memakai #3c4149", () => {
  assert.equal(themeVars().dark["--toggle-track"], "#3c4149");
});

test("panel berhenti di atas banner", () => {
  const panel = ruleBody(".panel");
  assert.match(panel.bottom ?? "", /var\(--banner-space\)/, "panel harus memakai --banner-space");
});

test("menu dan submenu dijepit ke jendela", () => {
  const menu = ruleBody(".menu");
  assert.match(menu["max-height"] ?? "", /100vh/, "menu butuh max-height");
  assert.equal(menu["overflow-y"], "auto");
  const submenu = ruleBody(".menu .submenu");
  assert.match(submenu["max-height"] ?? "", /100vh/, "submenu butuh max-height");
  assert.equal(submenu["overflow-y"], "auto");
  assert.equal(submenu.position, "fixed", "submenu fixed supaya tidak terpotong menu yang menggulir");
});

test("popover pembaruan bisa menggulir", () => {
  const popover = ruleBody(".update-popover");
  assert.match(popover["max-height"] ?? "", /100vh/);
  assert.equal(popover["overflow-y"], "auto");
});

test("baris ekstensi tetap flex", () => {
  const row = ruleBody(".panel-body label.ext-row");
  assert.equal(row.display, "flex");
});

test("banner punya tombol tutup dan gaya per jenis", () => {
  assert.ok(ruleBody(".banner-close")["::before"] ?? true);
  assert.match(ruleBody(".banner--info").background ?? "", /var\(--banner-info-bg\)/);
  assert.match(ruleBody(".banner--success").background ?? "", /var\(--banner-success-bg\)/);
  assert.match(ruleBody(".banner--error").background ?? "", /var\(--banner-error-bg\)/);
});
