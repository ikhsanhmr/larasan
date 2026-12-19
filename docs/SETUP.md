# Penyiapan komponen saat pertama dijalankan

Larasan tidak membawa Apache, PHP, atau MariaDB di dalam installer. Saat pertama dijalankan, aplikasi mendeteksi komponen yang belum ada, lalu menawarkan panel **Set up components** yang mengunduh build resmi Windows dari situs vendor, memeriksa SHA256 yang diterbitkan vendor itu sendiri, dan mengekstraknya ke folder portable.

## Kenapa tidak dibundel di installer

Ukuran unduhan resminya, diukur langsung dari server vendor pada 18 Desember 2026:

| Komponen | Berkas | Ukuran |
| --- | --- | --- |
| Apache 2.4.72 (Apache Lounge) | `httpd-2.4.72-261209-Win64-VS18.zip` | 14,8 MB |
| PHP 8.4.29 (windows.php.net) | `php-8.4.29-nts-Win32-vs17-x64.zip` | 35,4 MB |
| MariaDB 11.4.14 | `mariadb-11.4.14-winx64.zip` | 97,2 MB |
| **Total** | | **sekitar 147 MB** |

Membundel semuanya berarti installer naik dari ratusan KB menjadi sekitar 150 MB, dan setiap pembaruan komponen harus lewat rilis aplikasi baru. Dengan unduh-saat-dipakai, installer tetap kecil dan komponen bisa diperbarui tanpa merilis ulang aplikasi. Lisensi ketiganya mengizinkan redistribusi: Apache License 2.0 untuk Apache, PHP License 3.01 untuk PHP, dan GNU GPL version 2 untuk MariaDB (sumber versi yang didistribusikan ditautkan di LICENSE-BUNDLED.txt). Jadi keputusan ini soal ukuran dan kecepatan pembaruan, bukan soal lisensi.

## Dari mana versi dan checksum diambil

Semua dari manifes resmi vendor, bukan angka yang diketik tangan:

| Komponen | Versi | SHA256 |
| --- | --- | --- |
| Apache | nama berkas terbaru di `https://www.apachelounge.com/download/` | `https://www.apachelounge.com/download/VS18/binaries/<berkas>.txt`, baris `SHA256-Checksum for: <berkas>` |
| PHP | `releases.json`, branch 8.4, build `nts-*-x64` | kolom `sha256` di `releases.json` yang sama |
| MariaDB | `DEFAULT_MARIADB_VERSION` di `crates/larasan-core/src/bootstrap.rs` | `https://archive.mariadb.org/mariadb-<versi>/winx64-packages/sha256sums.txt` |

Kalau checksum tidak cocok, unduhan ditolak dan tidak ada yang diekstrak. Kalau manifes vendor tidak bisa dibaca, panel menampilkan galat dan tidak memasang apa pun.

Catatan: Apache Lounge dan windows.php.net memilih ABI build sendiri (vs16, vs17, vs18) tergantung branch PHP. Karena itu berkas PHP dicari lewat pola `nts-*-x64`, bukan nama berkas yang ditulis tetap. Katalog lama memakai `vs17` untuk semua versi, dan itu akan gagal untuk branch yang dibangun dengan ABI lain.

## PHP yang sudah ada di komputer

Kalau `php-cgi.exe` ditemukan di `PATH`, panel menampilkan tombol **Use the PHP at C:\...**. Memilihnya menyimpan folder itu di pengaturan (`system_php_dir`) dan service PHP memakai binary tersebut, sementara Apache dan MariaDB tetap diunduh. PHP itu harus build non-thread-safe dengan `php-cgi.exe`, karena Larasan menjalankannya sebagai FastCGI.

## Setelah penyiapan

Tekan **Start**. Larasan menulis konfigurasi Apache, `php.ini`, dan `my.ini` ke folder `etc/`, lalu menjalankan Apache di port 80, PHP FastCGI di 9000, dan MariaDB di 3306 (angka bisa diubah di Preferences).

## Batasan yang perlu diketahui

- Penyiapan butuh internet dan `curl.exe` (sudah ada di Windows 10/11 sejak 1803).
- Di balik proxy perusahaan, `curl.exe` mungkin perlu variabel `HTTPS_PROXY`.
- MariaDB yang diunduh belum punya database selain bawaan. Larasan membuat database `larasan` dan user `larasan` saat service database pertama kali dinyalakan; kata sandinya ada di `data/secrets/` (lihat `docs/STATUS.md`).
- Versi komponen diambil dari manifes saat panel dibuka, jadi bisa berubah kalau vendor merilis versi baru.
