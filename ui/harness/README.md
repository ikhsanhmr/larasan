# Harness UI Larasan

Menjalankan UI hasil `npm run build` di Chromium headless dengan jembatan Tauri
tiruan, tanpa aplikasi Tauri dan tanpa Windows.

| Berkas | Isi |
| --- | --- |
| `mock-tauri.js` | Jembatan tiruan: `window.__TAURI_INTERNALS__.invoke` dengan snapshot tetap (6 service, 2 situs, komponen, log, ekstensi, katalog, setup, pembaruan). Setiap panggilan dicatat di `window.__CALLS__`. |
| `verify.js` | Penyaji statis + pemeriksa: membuka UI di Chrome headless, menjalankan 27 pemeriksaan, mencetak OK/FAIL, keluar dengan kode 1 bila ada yang gagal. |

## Pakai

```bash
cd ui
npm run build          # wajib dulu: dist/main.js, dist/bridge.js, dist/styles.css
npm run verify         # sama dengan: node harness/verify.js
```

`CHROME=/usr/bin/chromium npm run verify` bila Chrome tidak bernama `google-chrome`.
Opsi lain: `--port 8899`, `--json`, `--chrome /path/ke/chrome`.

## Parameter `mock-tauri.js`

| Parameter | Efek |
| --- | --- |
| `theme=light\|dark\|blue` | paksa tema pada snapshot |
| `fail=1` | `snapshot` selalu gagal (keadaan galat) |
| `failonce=1` | `snapshot` gagal sekali, lalu berhasil |
| `notes=1` | dua catatan startup |
| `allpaused=1` | semua situs dijeda |
| `extfail=1` | `set_php_extension` gagal |
| `settingsfail=1` | `save_settings` gagal seperti galat serde |
| `logfail=1` | `tail_log` gagal |
| `nosaveapply=1` | snapshot tidak memakai pengaturan yang terakhir disimpan (default: dipakai) |
| `sync=reloaded\|notrunning\|notinstalled\|skipped\|legacy\|fail` | bentuk SyncReport dari `sync_sites` dan `set_site_paused` |

## Yang diperiksa `verify.js`

Sakelar 34x18 di baris 28 px; dialog WordPress punya kolom nama + checksum,
checksum opsional (tidak dikirim saat kosong, dikirim saat diisi); dialog
Laravel tetap satu kolom; TLD bertitik ditolak di kolomnya; Save tanpa
perubahan tidak mengirim apa pun; ganti tema mengirim pengaturan lengkap dan
tema terpasang; banner pesan sukses bertahan setelah refresh; menu klik kanan
dijepit ke jendela dan bisa difokus; panel tidak menutupi banner; teks log
terang di tema gelap; panel log punya tombol Refresh; banner Sync sites untuk
tiap bentuk laporan (reloaded, web server berhenti, belum terpasang, folder
terlewat, laporan lama tanpa field reload, galat engine) dan banner Pause di
panel Sites.

Kontras warna per tema diuji terpisah oleh `npm test` (`src/contrast.test.ts`),
yang membaca `styles.css` tanpa browser.
