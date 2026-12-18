# Status jujur per fitur

Dokumen ini sengaja membedakan tiga hal: yang sudah teruji, yang sudah ditulis tapi belum bisa diuji di mesin pengembangan, dan yang belum ada. Jangan menganggap fitur "sudah ditulis" berarti "sudah terbukti jalan".

Tanggal: 17 Desember 2026.

## Sudah teruji (dijalankan di Linux)

_Diperbarui 18 Desember 2026._

Seluruh logika ada di crate `larasan-core` dan dites dengan `cargo test -p larasan-core`: **259 tes lulus**.

| Bagian | Yang diuji |
| --- | --- |
| `paths` | susunan folder portable, pembuatan folder, path relatif |
| `state` | simpan/muat `state.json`, penulisan atomik, cadangan, file rusak tidak ditimpa, pemulihan dari `.bak` lalu `.bak2`, migrasi schema lama, TLD tidak sah jatuh ke `test` dengan catatan di banner |
| `ports` | deteksi port terpakai, menunggu port bebas/aktif, parsing `netstat` Windows dan `ss` Linux |
| `hosts` | blok terkelola: tambah, ganti, hapus, baris pengguna utuh, CRLF dipertahankan, cadangan |
| `vhost` | nama situs divalidasi, vhost Apache dan Nginx, penyesuaian `httpd.conf` dan `nginx.conf`, pemindaian `www` |
| `process` | start/stop nyata dengan proses sungguhan, start ganda ditolak, port bentrok ditolak dengan PID, proses mati sendiri terdeteksi, berkas PID hanya dibuang kalau prosesnya terbukti mati |
| `procfile` | parsing `nama: perintah`, kutip, nama ganda |
| `version` | perbandingan versi numerik (8.10 > 8.9), versi aktif |
| `download` | ekstrak ZIP dan tar.gz, checksum benar/salah, menolak arsip dengan path berbahaya, menolak komponen tanpa checksum |
| `phpini` | baca/tulis direktif, daftar ekstensi, aktif/nonaktif ekstensi; `php.ini` disimpan di `etc/php` sehingga pengaturan bertahan saat versi PHP diganti |
| `backup` | rotasi backup, menolak hasil dump kosong |
| `ssl`, `ngrok`, `quicksite`, `profiles` | rencana perintah, validasi, penyimpanan token |
| `secret` | kata sandi 32 byte dari CSPRNG, berkas rahasia berizin 600, tanpa berkas sementara tertinggal |
| `dbinit` | SQL user/database awal MySQL dan PostgreSQL, penanda selesai yang dibuktikan dengan koneksi, kata sandi root MariaDB acak, `pg_hba.conf` datadir lama diperketat ke `scram-sha-256` lewat klien tiruan, galat yang menyebut klien yang hilang |

## Sudah ditulis, belum bisa diuji di sini

Ini kode yang hanya berjalan di Windows, atau butuh aplikasi pihak ketiga yang tidak ada di mesin pengembangan. Semua bagian ini **harus diverifikasi di Windows** sebelum dianggap selesai.

| Bagian | Kenapa belum teruji | Cara memverifikasi |
| --- | --- | --- |
| Aplikasi Tauri dan tray | butuh Windows (WebView2) untuk dijalankan | jalankan `larasan.exe`, cek tray, Start All |
| Pemasangan installer NSIS/MSI | butuh Windows | build di CI, pasang hasilnya |
| Penulisan file hosts asli di `C:\Windows\System32\drivers\etc\hosts` | butuh Windows + Administrator | Sync vhost sebagai Administrator, cek file hosts |
| Apache (`httpd.exe`) dan Nginx (`nginx.exe`) benar-benar menyala | binary tidak ada di mesin pengembangan | pasang lewat Quick Add, Start All, buka `http://situs.test` |
| PHP FastCGI (`php-cgi.exe -b`) | sama | pasang PHP, buka file `.php` |
| MariaDB (`mysqld --defaults-file`) | sama | pasang MariaDB, Start All, cek port 3306 |
| PostgreSQL (`postgres.exe -D`) | sama | pasang PostgreSQL, jalankan `initdb` sekali, Start All |
| `mysqldump` / `pg_dump` | butuh database yang benar-benar jalan | tombol Backup |
| mkcert | binary tidak ada | tombol SSL di situs |
| ngrok | binary + akun ngrok | isi authtoken, Start |
| Laravel lewat Quick App | butuh Composer dan internet | Quick App |
| Angka RAM idle dan ukuran installer | tidak bisa diukur di Linux | `scripts/measure-idle-ram.ps1` |

## Sudah ada, belum diuji di Windows

- Pembuatan user dan database awal: setelah service database menyala, Larasan membuat database `larasan` dan user `larasan` dengan kata sandi acak di `data/secrets/`, lalu menandainya selesai di `data/<engine>/.larasan-app-user-ok`. Penanda itu tidak dipercaya begitu saja: setiap kali service dinyalakan, Larasan mencoba masuk sebagai `larasan`, dan kalau gagal penandanya dibuang lalu langkahnya diulang sekali. Verifikasi di Windows: Start All, lalu `mariadb -u larasan -p larasan` dan `psql -U larasan -d larasan` dengan kata sandi dari `data/secrets/`.
- Kata sandi root MariaDB: dibuat acak di `data/secrets/mysql-root-password.txt` dan disetel di akhir skrip SQL, lalu dipakai `mysqldump` dan restore lewat `MYSQL_PWD`. Verifikasi di Windows: `mariadb -u root -p` tanpa kata sandi harus ditolak, dan Backup tetap berhasil.
- `pg_hba.conf` datadir lama: data directory PostgreSQL yang dibuat versi lama memakai `trust` untuk koneksi host. Saat service dinyalakan, Larasan menyetel kata sandi superuser lewat koneksi trust yang masih ada, menulis `pg_hba.conf` baru secara atomik (`trust` menjadi `scram-sha-256`), lalu meminta server membaca ulang lewat `psql`. Verifikasi di Windows: pasang PostgreSQL, ganti `pg_hba.conf` ke `trust`, Start, lalu `psql -h 127.0.0.1 -U postgres` tanpa kata sandi harus ditolak.

## Belum ada sama sekali

- Deteksi otomatis versi terbaru dari situs vendor.
- Auto-start service saat Windows login.
- Menu konteks Explorer untuk membuka folder situs.
- Uninstaller yang membersihkan tray icon dan file hosts. Saat ini uninstall hanya menghapus aplikasi; folder `www/`, `data/`, dan `bin/` tetap ada (dan memang sengaja, supaya data tidak hilang).

## Installer Windows

Workflow `.github/workflows/build-windows.yml` membangun `Larasan_<versi>_x64-setup.exe` (NSIS, target `x86_64-pc-windows-msvc`) di runner Windows milik GitHub, menghitung SHA256, menyimpannya sebagai artifact, dan melampirkannya ke rilis saat ada tag `v*`.

Kejujuran soal status: workflow ini **belum pernah dijalankan**. Repo GitHub masih kosong dan tidak ada satu pun run CI, jadi tidak ada installer yang bisa diunduh sekarang. Yang sudah diperiksa di mesin Linux: YAML-nya valid, perintah `cargo tauri build --target x86_64-pc-windows-msvc --bundles nsis` sesuai CLI Tauri 2, dan path hasil build cocok dengan `src-tauri/target/<triple>/release/bundle/nsis`. Angka ukuran installer dan RAM idle tetap harus diukur setelah build pertama berhasil.

## Penyiapan komponen, tema, dan pembaruan

| Bagian | Status |
| --- | --- |
| Membaca manifes vendor (Apache Lounge, releases.json PHP, sha256sums MariaDB) | teruji dengan berkas contoh asli di `crates/larasan-core/testdata`, 211 tes lulus |
| Mengunduh dan mengekstrak komponen | belum pernah dijalankan di Windows; butuh `curl.exe` dan internet |
| Memakai PHP dari PATH | logika pencarian PATH teruji; jalur service belum diuji di Windows |
| Tema Light, Dark, Blue | teruji lewat render UI; penyimpanan tema teruji di `larasan-core` |
| Tombol Check for updates | UI teruji lewat render; jalur unduh dan pasang belum diuji karena butuh rilis nyata |
