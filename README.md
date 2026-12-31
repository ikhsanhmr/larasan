# Larasan

Local development environment portable untuk Windows 10/11 64-bit, ditulis dengan Rust dan Tauri 2. Alur pakainya mirip Laragon: klik Start All, folder di `www/` langsung bisa dibuka sebagai `http://nama.test`. Semua kode lisensi MIT, ditulis dari nol, tanpa kode, logo, ikon, atau nama dari Laragon.

## Download (Windows 10/11)

Installer resmi selalu ada di halaman rilis terbaru:

**https://github.com/ikhsanhmr/larasan/releases/latest**

Berkas yang ada di setiap rilis:

- `Larasan_<versi>_x64-setup.exe` - installer NSIS, dipasang untuk pemakai saat ini. Aplikasi meminta hak Administrator saat dijalankan (untuk port 80/443 dan berkas hosts), jadi UAC muncul setiap kali dan aplikasi tidak bisa dijalankan dari folder jaringan UNC.
- `Larasan_<versi>_x64-setup.exe.sha256` - checksum SHA256 untuk berkas yang sama

Cara pasang:

1. Buka tautan di atas, lalu unduh berkas `Larasan_<versi>_x64-setup.exe`.
2. Windows akan menampilkan peringatan **Windows protected your PC** dari SmartScreen. Ini muncul karena installer belum ditandatangani secara digital (sertifikat code signing berbayar). Klik **More info**, lalu **Run anyway**.
3. Ikuti wizard pemasangan, lalu jalankan Larasan dari menu Start.

Cek checksum (opsional, di PowerShell):

```powershell
Get-FileHash .\Larasan_<versi>_x64-setup.exe -Algorithm SHA256
```

Bandingkan hasilnya dengan isi berkas `.sha256` dari halaman rilis yang sama.

### Kalau ingin memasang tanpa dialog SmartScreen

Sertifikat code signing tidak dibeli untuk proyek ini, dan sertifikat self-signed tidak menolong: Microsoft menggolongkan installer bertanda tangan sendiri sama seperti installer tanpa tanda tangan, jadi dialognya tetap muncul.

Yang benar-benar bekerja adalah menghapus Mark of the Web pada berkas installer. Setelah diunduh, lakukan salah satu:

- Klik kanan berkas installer, pilih **Properties**, centang **Unblock** di bagian bawah, lalu **OK**.
- Atau di PowerShell: `Unblock-File .\Larasan_<versi>_x64-setup.exe`

Cara lain: jalankan installer dari PowerShell (`Start-Process .\Larasan_<versi>_x64-setup.exe`), pemeriksaan SmartScreen tidak berjalan di jalur ini.

Setelah terpasang, pembaruan lewat updater aplikasi tidak membawa Mark of the Web, jadi peringatan hanya muncul sekali pada instalasi pertama.

Satu pengecualian yang tidak bisa diakali: kalau **Smart App Control** di Windows 11 berstatus **On**, aplikasi tanpa sertifikat diblokir total dan cara di atas tidak menolong. Cek di **Settings > Windows Security > App & browser control > Smart App Control**.

Catatan jujur: langkah di atas menghilangkan dialog di komputer yang mengunduhnya sendiri. Untuk orang lain yang mengunduh berkas yang sama, dialog SmartScreen tetap bisa muncul, dan itu tidak bisa dijanjikan hilang tanpa sertifikat berbayar.

Installer dibangun otomatis oleh GitHub Actions setiap kali ada tag `v*` (workflow `.github/workflows/build-windows.yml`). Kalau rilis gagal, hasil build tetap tersimpan sebagai artifact di tab Actions. Cara membangun sendiri ada di bagian Mulai cepat di bawah.

## Komponen Apache, PHP, dan MariaDB

Installer tidak membawa binary pihak ketiga. Saat pertama dijalankan, Larasan mendeteksi komponen yang belum ada dan membuka panel **Set up components**: aplikasi mengambil versi terbaru dari manifes resmi vendor (Apache Lounge, windows.php.net, archive.mariadb.org), mengunduh build Windows resminya, memeriksa SHA256 yang diterbitkan vendor, lalu mengekstraknya ke folder portable. Total unduhan sekitar 147 MB (Apache 14,8 MB, PHP 35,4 MB, MariaDB 97,2 MB).

Kalau `php-cgi.exe` sudah ada di PATH, panel juga menawarkan untuk memakai PHP yang sudah terpasang itu.

Rincian sumber versi, sumber checksum, dan batasannya ada di `docs/SETUP.md`.

## Pembaruan dari dalam aplikasi

Larasan bisa memeriksa dan memasang versi baru sendiri. Tombolnya ikon kecil di pojok kanan atas jendela, di deretan `[default]`, `h`, `?`, dan gear. Klik, dan popover kecil muncul di bawahnya: aplikasi menanyakan versi terbaru ke GitHub, menampilkan nomor versi baru, mengunduh dengan progres, memasang, lalu meminta restart. Kalau sudah versi terbaru, muncul satu baris singkat.

Ada satu syarat penting: **updater tidak bisa membaca rilis dari repo privat**. GitHub hanya mengizinkan unduhan aset rilis privat dengan kredensial, jadi aplikasi akan menerima 404. Selama repo ini privat, tombol Update akan melaporkan galat dan tidak memasang apa pun. Pilihannya: jadikan repo publik (lisensinya MIT, tidak ada rahasia di dalamnya), atau pakai repo rilis terpisah yang publik. Rincian dan langkahnya ada di `docs/UPDATE.md`.

Kunci penandatangan updater sudah dibuat untuk repo ini dengan generator resmi Tauri, tanpa kata sandi. Yang ada di repo hanya public key di `tauri.conf.json`; kunci privatnya disimpan sebagai secret GitHub `TAURI_SIGNING_PRIVATE_KEY`, tidak pernah di repo. Rinciannya di `docs/UPDATE.md`.

## Deploy ke hosting

Panel satu situs punya kartu **Deploy** dengan dua tombol.

**Check for Linux** membaca rujukan berkas di dalam folder situs (`include`/`require` PHP, atribut `src` dan `href`, serta `url(...)` di CSS) lalu membandingkannya dengan ejaan sebenarnya di disk. Berkas yang ditulis `assets/Logo.png` padahal di disk bernama `assets/logo.png` berjalan di Windows dan 404 di hosting Linux. Hasilnya satu baris per temuan: berkas, nomor baris, rujukan, dan ejaan yang benar. Rujukan yang dibentuk dari variabel tidak dinilai, dan berkas yang memang tidak ada tidak dilaporkan: keduanya bukan soal huruf besar-kecil. Yang dibaca hanya berkas teks sampai 512 KB, tanpa mengikuti symlink, dan tanpa menyentuh service atau berkas hosts.

**Build package** membuat satu zip di `data/paket/`:

- isi folder situs di `files/`, tanpa `.env`, `.env.local`, `.git`, `node_modules`, dan catatan Larasan; `.env.example` tetap ikut
- `database.sql` dari dump yang Anda sebutkan (path relatif di dalam folder situs), dengan `CREATE DATABASE`, `USE`, dan `DEFINER=` dibuang, collation khusus MySQL 8 diganti `utf8mb4_unicode_ci`, dan alamat lokal diganti alamat hosting, termasuk di dalam nilai serial WordPress yang panjangnya ikut dihitung ulang
- `README-HOSTING.md` berisi langkah unggah dan apa saja yang tidak ikut

Alamat lokal yang diganti diambil dari alamat situs di pengaturan, jadi tidak ada alamat yang perlu diketik ulang. Kalau folder situs lebih besar dari 512 MB, atau dump-nya lebih dari 256 MB, paketnya ditolak dengan alasan yang jelas: paket setengah jadi lebih berbahaya daripada tidak ada paket.

## Port yang dipakai program lain

Kalau port 80, 443, atau 3306 sudah dipegang program lain, Larasan bisa memindahkannya sendiri. Buka **Preferences**, lalu klik **Choose other ports** di bawah kolom port. Larasan memeriksa port yang tercatat di pengaturan: port yang benar-benar dipakai program lain dipindahkan ke port bebas berikutnya, ditulis ke pengaturan dan konfigurasi service, lalu dilaporkan apa adanya, misalnya `HTTP port 80 was in use (PID 4242), so Larasan switched to 8889`. Port yang kosong tidak diubah. Catatannya tampil di baris status Preferences dan di banner, dan nilai port di form langsung ikut diperbarui tanpa menutup panel.

Tombol itu mati selama ada service yang menyala, dengan alasannya di baris status: port service yang sedang berjalan memang sedang dipegang prosesnya sendiri, jadi memindahkannya hanya akan membuat konfigurasi dan proses tidak cocok. Hentikan service dulu lewat **Stop**, lalu klik tombolnya. Kalau semua port sudah kosong, Larasan mengatakannya dan tidak mengubah apa pun.

## Tema

Preferences punya pilihan tema **Light**, **Dark**, dan **Blue**. Tema berlaku langsung tanpa restart, tersimpan di berkas pengaturan, dan dipakai lagi saat aplikasi dibuka berikutnya. Yang berubah bukan hanya latar: jendela, daftar service, kolom port, menu popup, popover update, panel, dialog, tombol bawah, dan kotak isian ikut berganti.

## Yang sudah jalan dan yang belum

Baca `docs/STATUS.md` sebelum memakai. Di situ ada daftar fitur yang sudah teruji, yang baru ditulis dan belum diuji di Windows, dan yang belum ada sama sekali. Proyek ini tidak punya tombol dekoratif: setiap tombol di UI memanggil fungsi yang benar-benar ada, dan fitur yang butuh komponen belum terpasang akan menolak dengan pesan yang jelas.

## Kebutuhan

- Windows 10 atau 11, 64-bit
- Untuk memakai: tidak perlu Rust. Cukup installer dari halaman Release.
- Untuk membangun sendiri: Rust stable (lihat `rust-toolchain.toml`), Node.js 20, dan Tauri CLI 2.

## Mulai cepat (pembangunan)

```powershell
# 1. UI
cd ui
npm ci
npm run build

# 2. Aplikasi + installer
cd ..
cargo install tauri-cli --version "^2" --locked
cargo tauri build
```

Hasilnya ada di:

- `src-tauri/target/release/larasan.exe` (aplikasi)
- `src-tauri/target/release/bundle/nsis/*.exe` (installer NSIS)
- `src-tauri/target/release/bundle/msi/*.msi` (installer MSI)

Build installer Windows hanya bisa dilakukan di Windows. Di Linux, crate inti tetap bisa dites: `cargo test -p larasan-core`.

## Susunan folder portable

Semua yang dibutuhkan Larasan berada dalam satu folder. Pindahkan foldernya, dan semuanya ikut pindah.

```
larasan/
  larasan.exe
  bin/        apache/ nginx/ php/ mariadb/ node/ python/ composer/ mkcert/ ngrok/
  www/        satu subfolder = satu situs
  data/       state.json, mysql/, backups/, run/, secrets/
  etc/        vhosts/, apache/, nginx/, mysql/, certs/
  logs/       satu berkas per service
  tmp/
```

`LARASAN_ROOT` bisa dipakai untuk memaksa root folder lain (dipakai juga oleh tes).

Dua isi folder itu perlu diperlakukan sebagai berkas sensitif:

- `data/secrets/` menyimpan kata sandi dan token **dalam teks biasa**: kata sandi user database `larasan`, kata sandi root MariaDB, dan passphrase kunci SSL. Karena itu folder portable ini jangan dibagikan, jangan ditaruh di folder yang tersinkron ke cloud, dan jangan di-commit ke git.
- `logs/security.log` mencatat kejadian keamanan, misalnya Larasan dijalankan dari folder yang bisa ditulisi pengguna Windows lain. Cap waktunya **UTC** dengan penanda `Z`, jadi bisa berbeda dari jam dinding setempat.

## Cara memakai

1. Jalankan `larasan.exe`. Kalau perlu mengubah file hosts, jalankan sebagai Administrator (klik kanan, Run as administrator).
2. Buka **Tools > Components** untuk melihat yang sudah terpasang, atau **Tools > Set up components** untuk memasang Apache atau Nginx, PHP, dan MariaDB sekaligus dari manifes resmi vendor.
3. Klik **Start All**.
4. Buat folder di `www/`, misalnya `www/blog`, lalu klik **Sync sites**. Situs langsung bisa dibuka di `http://blog.test`.
5. Klik **Stop All** sebelum menutup aplikasi, atau pilih **Keluar** dari tray.

Menutup jendela hanya menyembunyikan aplikasi ke tray. Service tetap jalan sampai kamu memilih Keluar.

## Fitur per tahap

**Tahap 1 (MVP)**

- Start All / Stop All, status, PID, port per service
- Kelola Apache, Nginx, PHP (FastCGI), MySQL/MariaDB
- Pengecekan port bentrok dengan PID pemakainya
- Tray dengan menu klik kanan
- Virtual host otomatis untuk setiap folder di `www/`, plus blok terkelola di file hosts
- Portable, semua path relatif terhadap root

**Tahap 2**

- Ganti versi PHP, web server, dan database
- Quick App: proyek kosong atau Laravel (Composer)
- SSL lokal satu klik lewat mkcert
- Quick Add: unduh komponen dari URL resmi vendor dan verifikasi checksum
- Penampil log, editor `php.ini`, aktif/nonaktif ekstensi PHP

**Tahap 3**

- Node.js, Python, Composer
- Profil multi-stack, dengan menu Profil di UI
- Backup database dengan rotasi berkas, dan Restore dari panel Database

Yang **belum** ada di UI walaupun kodenya ada di inti: ngrok (perintahnya ada, tidak ada tombolnya), phpMyAdmin (bisa dipasang dari katalog, tetapi tidak ada yang menyajikannya), dan `Procfile` untuk service kustom per situs (pembacanya ada di inti, tanpa perintah dan tanpa UI). Semuanya sengaja tidak dijanjikan di daftar di atas.

## Keamanan dan data

- Tidak ada binary pihak ketiga di repo ini. Semua komponen diunduh dari domain resmi vendor saat dipasang.
- Checksum SHA-256 selalu diperiksa terhadap berkas checksum resmi vendor. Kalau vendor tidak menerbitkan checksum, Larasan menolak memasang dan meminta kamu mengisi checksum-nya. Larasan tidak menanam angka checksum karangan di dalam kode.
- Tidak ada token atau sandi di repo. Kata sandi database dan token yang dibuat Larasan disimpan di `data/secrets/` di mesin kamu, bukan di repo.
- Data database tidak pernah dihapus saat update, ganti versi, atau uninstall. Yang dihapus hanya berkas backup lama, sesuai jumlah simpan yang kamu atur.
- Satu pengecualian: PostgreSQL tidak lagi dipakai Larasan, jadi sisa PostgreSQL dari versi lama dihapus. Folder `data/postgres` dan berkas `data/secrets/postgres-*.txt` dibersihkan **sekali** saat aplikasi dibuka, hasilnya dicatat di `logs/larasan.log` sebagai `sisa PostgreSQL dihapus: <jumlah berkas>, <ukuran>`. Tombol **Bersihkan sisa PostgreSQL** di Preferences menjalankannya lagi kapan saja. Kalau masih ada database PostgreSQL yang kamu butuhkan, salin dulu folder `data/postgres` sebelum membuka versi ini.

## Tes

```bash
cargo test -p larasan-core          # unit test logika inti
cargo clippy -p larasan-core --all-targets -- -D warnings
python3 scripts/check-no-unwrap.py  # memastikan tidak ada unwrap/expect di kode produksi
npm --prefix ui run verify          # harness UI di peramban tiruan
```

Harness UI menjalankan setiap nama yang terdaftar di `ui/harness/expected-checks.txt`, dan menolak lulus kalau ada nama terdaftar yang tidak dijalankan atau ada pemeriksaan yang jalan tanpa terdaftar. Yang perlu diperiksa saat angka bergerak bukan apakah jumlah di dokumen ini cocok, melainkan apakah harness masih menolak kedua keadaan itu. Jumlah nama saat ini 203.

## Lisensi

MIT. Lihat `LICENSE`.

Copyright LOKPROMEDIA. Teks lisensi MIT di atas berlaku apa adanya.
