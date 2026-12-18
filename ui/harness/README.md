# Harness UI Larasan

Menjalankan UI hasil `npm run build` di Chromium headless dengan jembatan Tauri
tiruan, tanpa aplikasi Tauri dan tanpa Windows.

| Berkas | Isi |
| --- | --- |
| `mock-tauri.js` | Jembatan tiruan: `window.__TAURI_INTERNALS__.invoke` dengan snapshot tetap (6 service, 2 situs, komponen, log, ekstensi, katalog, setup, pembaruan). Setiap panggilan dicatat di `window.__CALLS__`. |
| `verify.js` | Penyaji statis + pemeriksa: membuka UI di Chrome headless, menjalankan pemeriksaan yang terdaftar di `expected-checks.txt`, mencetak OK/FAIL, keluar dengan kode 1 bila ada yang gagal. |
| `expected-checks.txt` | Daftar nama pemeriksaan yang harus dijalankan, satu nama per baris. Ini patokannya, bukan hasil jalannya. |

## Patokan pemeriksaan

`expected-checks.txt` yang menentukan jumlah dan nama pemeriksaan. Harness gagal
bila ada nama di daftar yang tidak muncul saat dijalankan, bila ada pemeriksaan
yang jalan tapi namanya tidak terdaftar, atau bila satu nama berjalan lebih dari
sekali. Menambah pemeriksaan berarti menambah namanya di daftar itu; menghapus
pemeriksaan berarti menghapus namanya juga. Tanpa itu harness merah, dan itu
disengaja: patokan yang menghitung dirinya sendiri dari sumber tidak bisa
menangkap pemeriksaan yang dihapus.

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
| `mysql=1` | MariaDB menyala, supaya profil "Web klasik" cocok dengan keadaan sekarang |
| `nobackups=1` | manifest backup kosong |
| `nolist=1` | `list_backups` tidak ada, untuk menguji panel Database tanpa daftar |
| `restorefail=1` | `restore_database` gagal karena cadangan pengaman gagal |
| `profilefail=1` | `start_profile` melaporkan service yang gagal |
| `norun=1` | semua service berhenti, jadi tombol pilih port hidup |
| `ports=free` | `choose_free_ports` tidak memindahkan port apa pun |
| `portfail=1` | `choose_free_ports` gagal |
| `portmove=<port>` | port HTTP baru setelah `choose_free_ports` (default 8889) |

## Yang diperiksa `verify.js`

Sakelar 34x18 di baris 28 px; menu Quick app hanya menawarkan Blank project
dan Laravel; dialog Quick App satu kolom nama tanpa checksum dan dibuka tanpa
pesan galat merah; TLD bertitik ditolak di kolomnya; Save tanpa
perubahan tidak mengirim apa pun; ganti tema mengirim pengaturan lengkap dan
tema terpasang; banner pesan sukses bertahan setelah refresh; menu klik kanan
dijepit ke jendela dan bisa difokus; panel tidak menutupi banner; teks log
terang di tema gelap; panel log punya tombol Refresh; banner Sync sites untuk
tiap bentuk laporan (reloaded, web server berhenti, belum terpasang, folder
terlewat, laporan lama tanpa field reload, galat engine) dan banner Pause di
panel Sites.

Tombol pilih port di Preferences diperiksa dalam tiga keadaan: mati saat ada
service menyala (dengan alasan di baris status dan title), hidup saat semua
service berhenti lalu menampilkan status bekerja dan mengirim satu perintah
saja walau diklik dua kali, catatan port tampil di banner dan baris status,
nilai Port HTTP di form ikut diperbarui tanpa menutup panel, pesan khusus saat
semua port sudah kosong, dan galat perintah yang tampil apa adanya dengan
tombol hidup lagi.

Panel Database (B-26) diperiksa dengan daftar backup dari manifest: nama
database tujuan, konfirmasi yang menyebut penimpaan, panggilan
`restore_database` dengan `confirmed: true`, hasil yang menyebut cadangan
pengaman, galat cadangan pengaman yang tampil apa adanya, dan panel yang tidak
menawarkan tombol saat daftar backup tidak terbaca atau kosong.

Menu profil (B-38) diperiksa lewat Tools > Profiles: lima profil bawaan
ditawarkan, klik profil memanggil `start_profile`, banner menyebut hasilnya apa
adanya, dan panel Profiles menyebut profil yang sedang aktif atau mengatakannya
kalau tidak ada yang cocok.

SSL satu klik (B-27) diperiksa di panel Sites: tombol Enable HTTPS memanggil
`make_cert` untuk situs itu, lalu panel menampilkan URL https-nya.

Kontras warna per tema diuji terpisah oleh `npm test` (`src/contrast.test.ts`),
yang membaca `styles.css` tanpa browser.
