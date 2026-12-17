# Pembaruan dari dalam aplikasi

Larasan punya tombol ikon kecil (tanda panah melingkar) di pojok kanan atas jendela, di deretan `[default]`, `h`, `?`, dan gear. Klik tombol itu dan muncul popover kecil di bawahnya: periksa versi, tampilkan versi baru kalau ada, unduh dengan progres, pasang, lalu minta restart. Popover ditutup dengan tombol silang, klik di luar, atau klik tombolnya lagi. Semua teks di aplikasi berbahasa Inggris; dokumen ini berbahasa Indonesia.

## Bagian yang terlibat

| Bagian | Berkas |
| --- | --- |
| Plugin dan perintah | `src-tauri/src/update.rs`, `src-tauri/src/lib.rs` |
| Endpoint dan kunci publik | `src-tauri/tauri.conf.json` bagian `plugins.updater` |
| Artefak bertanda tangan | `bundle.createUpdaterArtifacts: true` |
| Manifest rilis | `.github/workflows/build-windows.yml`, langkah "Siapkan aset dengan nama tetap" |
| Antarmuka | `ui/index.html` (tombol `btn-update` dan popover `update-popover`), `ui/src/main.ts`, fungsi `wireUpdates` |

Perintah Rust yang dipanggil UI: `check_update`, `install_update`, `update_progress`, `restart_app`. Progres dibaca dengan polling 400 ms ke `update_progress`, jadi UI tidak butuh modul event.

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
  "version": "0.1.0",
  "notes": "Larasan 0.1.0",
  "pub_date": "2026-12-18T00:00:00Z",
  "platforms": {
    "windows-x86_64": {
      "signature": "<isi berkas .sig>",
      "url": "https://github.com/ikhsanhmr/larasan/releases/download/v0.1.0/Larasan_0.1.0_x64-setup.exe"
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

## Kalau repo dijadikan publik

Yang perlu diubah hanya tiga hal:

1. Repo GitHub dijadikan publik (Settings > General > Danger Zone > Change visibility).
2. Pastikan `plugins.updater.endpoints` menunjuk ke repo itu.
3. Tidak ada perubahan kode lain. `latest.json` dan installer sudah publik karena ikut rilis.

Kalau repo tetap privat tetapi memakai repo rilis terpisah, ganti `endpoints` ke `https://github.com/<akun>/larasan-releases/releases/latest/download/latest.json`, dan tambahkan langkah unggah ke repo itu di workflow.

## Alur merilis versi baru

1. Ubah versi di `src-tauri/tauri.conf.json`, `src-tauri/Cargo.toml`, `Cargo.toml`, dan `ui/package.json`. Semuanya harus sama.
2. Commit, lalu `git tag v0.1.1` dan `git push origin v0.1.1`.
3. Workflow membangun installer, menandatanganinya, menulis `latest.json`, dan melampirkan semuanya ke rilis tag itu.
4. Aplikasi versi lama akan melihat versi baru pada pemeriksaan berikutnya.

## Batasan yang perlu diketahui

- Updater hanya bekerja untuk aplikasi yang dipasang lewat installer NSIS. Build portable yang dijalankan dari folder tidak punya jalur pemasangan yang bisa diganti.
- Windows tetap menampilkan dialog SmartScreen saat installer pembaruan dijalankan, karena berkasnya belum ditandatangani dengan sertifikat code signing. Lihat bagian Download di README.
- `createUpdaterArtifacts` membuat `cargo tauri build` gagal kalau `TAURI_SIGNING_PRIVATE_KEY` tidak ada. Untuk build lokal tanpa rilis, jalankan dengan `--no-bundle` atau setel variabel itu lebih dulu.
