# Pembaruan dari dalam aplikasi

Larasan punya tombol ikon kecil (tanda panah melingkar) di pojok kanan atas jendela, di deretan `[default]`, `h`, `?`, dan gear. Klik tombol itu dan muncul popover kecil di bawahnya: keadaan pemeriksaan, progres unduhan, dan penjelasan kapan pembaruan akan dipasang. Popover ditutup dengan tombol silang, klik di luar, atau klik tombolnya lagi. Semua teks di aplikasi berbahasa Inggris; dokumen ini berbahasa Indonesia.

## Unduhan dan pemasangan otomatis

Larasan memeriksa pembaruan sendiri, mengunduhnya di latar belakang, dan **memasangnya sendiri**. Tidak ada tombol pasang dan tidak ada wizard.

- Pemeriksaan pertama berjalan 5 detik setelah jendela tampil (startup tidak pernah menunggu jaringan), lalu diulang setiap 6 jam selama aplikasi berjalan.
- Kalau ada versi baru, unduhannya langsung berjalan di latar belakang. Progresnya hanya terlihat di popover, jadi tidak ada dialog yang mengganggu.
- Begitu unduhan selesai dan tanda tangannya lolos verifikasi, aplikasi memasangnya pada kesempatan pertama yang aman (lihat bagian berikut).
- Sebelum jendela hilang, isian yang belum dikirim disimpan lebih dulu, lalu muncul pemberitahuan singkat: "Installing Larasan <versi>. Larasan closes while the installer runs and opens again when it finishes."
- Di Windows, installer menutup Larasan, memasang, lalu membuka Larasan lagi sendiri (NSIS). Untuk MSI, lihat bagian "Dua jenis installer".

Kalau pemeriksaan atau unduhan gagal (jaringan putus di tengah unduhan, GitHub tidak menjawab), tidak ada dialog galat: kegagalannya ditulis ke `logs/update.log`, popover menampilkan "Update failed" beserta alasannya, dan percobaan berikutnya menyusul 15 menit kemudian. Unduhan yang terputus tidak pernah meninggalkan berkas setengah jadi: plugin membuangnya, dan percobaan berikutnya mengunduh ulang dari awal.

Unduhan yang sudah selesai disimpan di folder data, jadi aplikasi yang ditutup sebelum sempat memasang tidak perlu mengunduh ulang pada pembukaan berikutnya.

## Kapan pemasangan berjalan (predikat aman)

Pemasangan hanya berjalan kalau **semua** keadaan berikut terpenuhi. Predikatnya satu fungsi di `src-tauri/src/update.rs` dan dipakai bersama oleh pemasangan otomatis dan pemasangan saat aplikasi ditutup, supaya tidak ada dua daftar syarat yang bisa berbeda.

- Tidak ada service yang menyala. Berkas Apache, PHP, dan MariaDB dipegang proses yang sedang berjalan, jadi memasang sambil service hidup berarti memotong pekerjaan pengguna. Tidak ada service yang dimatikan diam-diam.
- Tidak ada restore database yang sedang berjalan, termasuk penanda restore yang tertinggal dari sesi sebelumnya.
- Tidak ada backup yang sedang berjalan, dan tidak ada pekerjaan terjadwal yang sedang jalan.
- Tidak ada Composer yang sedang berjalan.
- Tidak ada pemasangan atau perbaikan komponen yang sedang berjalan.
- Tidak ada pemindaian atau pemeriksaan yang sedang berjalan.
- Tidak ada isian formulir yang belum disimpan. Isian itu disimpan lebih dulu (kolom rahasia tidak pernah ditulis ke disk), baru pemasangan dijalankan.

Selama salah satu syarat belum terpenuhi, popover menampilkan bahwa unduhan sudah siap dan menunggu, dan aplikasi mencoba lagi secara berkala. Pemeriksaan berkala juga tidak mengunduh ulang paket yang sudah ada.

## Dua jenis installer

Jenis pemasangan dibaca dari biner, bukan dari nama berkas.

| Jenis | Yang terjadi |
| --- | --- |
| NSIS (`-setup.exe`, per pengguna) | Dipasang saat aplikasi dipakai, tanpa izin Windows. Installer menutup Larasan, memasang, lalu membuka Larasan lagi. |
| MSI (per mesin) | Windows meminta izin (UAC) saat memasang. Jendela izin itu tidak bisa dijawab tanpa orang di depan layar, jadi pemasangan menunggu aplikasi ditutup. Saat ditutup, Larasan memasang tanpa membuka dirinya lagi, karena pengguna baru saja menutupnya. |

MSI tetap dipasang saat aplikasi ditutup walaupun prosesnya berjalan sebagai Administrator. Memasang MSI saat aplikasi masih memakai berkasnya membuat Windows Installer menutup aplikasi sendiri atau meminta restart, dan itu menambah dialog yang tidak perlu.

Kalau jendela izin Windows tidak dijawab, pemasangan itu tidak jadi berjalan dan versi yang sama dicoba lagi pada penutupan berikutnya. Aplikasi tidak pernah menggantung menunggu jawaban izin: prosesnya berhenti sebelum jendela izin muncul.

## Kegagalan memasang

Pemasangan yang gagal dicatat per versi di `data/state.json`. Versi yang sudah gagal dipasang **tidak dicoba lagi**, dan popover menampilkan "Version <versi> could not be installed". Versi berikutnya tetap dipasang seperti biasa. Ini yang menghentikan lingkaran pasang, gagal, pasang lagi.

Unduhan yang gagal dipasang dibuang, jadi percobaan berikutnya mengunduh ulang alih-alih mengulang berkas yang sama.

## Pilihan pengguna

Unduhan otomatis bisa dimatikan di **Preferences > Download updates automatically**. Bawaannya hidup, dan pilihannya disimpan di `data/state.json` (`auto_download_updates`), berkas pengaturan yang sama dengan port dan tema. Mematikan pilihan ini menghentikan pemeriksaan, unduhan, dan pemasangan otomatis; tombol **Check now** di popover tetap bekerja untuk memeriksa lebih awal.

## Tanda tangan

Tidak ada jalur yang melewati verifikasi. `Update::download` memverifikasi unduhan dengan kunci publik di `tauri.conf.json` (`plugins.updater.pubkey`), dan `Update::install` memverifikasinya sekali lagi sebelum memasang. Unduhan yang dipakai ulang dari folder data juga diverifikasi ulang sebelum dipasang, jadi berkas yang berubah di disk tidak pernah sampai ke tahap pasang.

## Berkas yang terlibat

| Bagian | Berkas |
| --- | --- |
| Plugin, perintah, predikat aman, pasang otomatis | `src-tauri/src/update.rs` |
| Pemasangan saat jendela ditutup | `src-tauri/src/lib.rs` |
| Endpoint dan kunci publik | `src-tauri/tauri.conf.json` bagian `plugins.updater` |
| Artefak bertanda tangan | `bundle.createUpdaterArtifacts: true` |
| Manifest rilis | `.github/workflows/build-windows.yml`, langkah "Siapkan aset dengan nama tetap" |
| Antarmuka | `ui/index.html` (tombol `btn-update` dan popover `update-popover`), `ui/src/main.ts`, fungsi `wireUpdates` |
| Catatan percobaan per versi | `data/state.json` lewat `crates/larasan-core` |
| Log kegagalan | `logs/update.log` |

Tahap dan progres dibaca UI dengan polling ke `update_status` (500 ms selama popover terbuka, 20 detik sekali untuk pemberitahuan banner), jadi UI tidak butuh modul event.

## Kunci penandatangan

Kunci untuk repo ini dibuat dengan generator resmi Tauri (`npx @tauri-apps/cli signer generate`), tanpa kata sandi. Yang ada di repo hanya public key, di `plugins.updater.pubkey`. Kunci privat tidak pernah ada di repo, di dokumen, atau di pesan: isinya diserahkan ke pemilik repo sebagai berkas, untuk dipasang sebagai secret GitHub Actions:

- `TAURI_SIGNING_PRIVATE_KEY` = seluruh isi berkas kunci privat
- `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` = kosong, karena kunci dibuat tanpa kata sandi

Selama secret itu belum ada, workflow berhenti di langkah penjaga dengan pesan yang jelas, dan setiap manifest akan ditolak karena tanda tangannya tidak cocok.

Kalau kunci ini hilang, rilis berikutnya harus memakai kunci baru: buat lagi, ganti pubkey, dan aplikasi yang sudah terpasang tidak akan bisa memverifikasi rilis baru sampai pengguna memasang installer secara manual sekali. Simpan kuncinya baik-baik.

## Manifest latest.json

Workflow menulis `latest.json` dari tanda tangan artefak dan mengunggahnya bersama installer. Bentuknya:

```json
{
  "version": "0.1.3",
  "notes": "Larasan 0.1.3",
  "pub_date": "2026-12-18T00:00:00Z",
  "platforms": {
    "windows-x86_64": {
      "signature": "<isi berkas .sig>",
      "url": "https://github.com/ikhsanhmr/larasan/releases/download/v0.1.3/Larasan_0.1.3_x64-setup.exe"
    }
  }
}
```

Endpoint di `tauri.conf.json` menunjuk ke `https://github.com/ikhsanhmr/larasan/releases/latest/download/latest.json`, jadi aplikasi selalu membaca rilis terbaru tanpa URL yang berubah.

## Repo privat: ini yang menentukan

Selama repo GitHub privat, updater **tidak bisa bekerja**. Alasannya bukan bug di Larasan:

- Aset rilis di repo privat hanya bisa diunduh dengan kredensial. Permintaan tanpa kredensial dari aplikasi akan menerima 404, karena GitHub juga tidak membocorkan keberadaan repo privat.
- Endpoint `releases/latest/download/latest.json` karena itu gagal, dan aplikasi menampilkan pesan galat dari updater, biasanya berbunyi 404 atau "Could not fetch a valid release JSON".
- Menanam token di dalam aplikasi bukan jalan keluar: token bisa dibaca siapa pun yang memegang installer, dan token itu memberi akses ke repo.

Pilihan yang jujur, urut dari paling sederhana:

1. **Jadikan repo publik.** Proyek ini MIT, jadi tidak ada rahasia di dalamnya. Setelah publik, endpoint rilis langsung bisa dibaca dan updater bekerja tanpa perubahan kode.
2. **Repo rilis terpisah yang publik.** Kode tetap privat, tetapi buat repo lain (misalnya `larasan-releases`) yang publik dan hanya berisi aset rilis plus `latest.json`. Ubah `plugins.updater.endpoints` ke repo itu, dan ubah langkah rilis di workflow supaya mengunggah ke sana. Ini butuh token repo kedua di secret.
3. **Server sendiri.** Unggah `latest.json` dan installer ke hosting statis milikmu, lalu arahkan endpoint ke sana. Sama-sama butuh langkah unggah tambahan.

Yang tidak akan dirancang: menempel token atau kredensial apa pun di dalam aplikasi.
