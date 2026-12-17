# Arsitektur

## Bentuk umum

```
larasan/
  crates/larasan-core/   semua logika, tanpa Tauri
  src-tauri/             aplikasi Tauri 2: jendela, tray, command
  ui/                    frontend TypeScript tanpa framework
```

Aturan yang dipegang: **keputusan penting tidak boleh berada di lapisan UI**. Semua yang menentukan benar/salah (port bentrok, isi file hosts, nama virtual host, checksum, penghapusan data) ada di `larasan-core` dan punya tes. Lapisan Tauri hanya meneruskan panggilan dan mengubah error menjadi teks.

## Kenapa tanpa TLS stack

Unduhan komponen memakai `curl.exe` bawaan Windows 10/11. Konsekuensinya binary tidak perlu membawa pustaka TLS besar, installer lebih kecil, dan RAM idle lebih rendah. Verifikasi keaslian tetap dilakukan di Rust: SHA-256 dihitung dengan crate `sha2` dan dibandingkan dengan berkas checksum resmi vendor.

## Kenapa checksum tidak ditanam di kode

Angka checksum yang diketik tangan akan basi setiap kali vendor merilis versi baru, dan angka yang salah lebih berbahaya daripada tidak ada angka karena memberi rasa aman yang salah. Karena itu:

1. Kalau vendor menerbitkan berkas checksum (`SHASUMS256.txt`, `<file>.sha256`), berkas itu diambil saat pemasangan dan hash-nya dicocokkan.
2. Kalau vendor tidak menerbitkan, Larasan **menolak** memasang dan meminta pengguna mengisi checksum dari halaman resmi.

## Manajemen proses

`ServiceManager` menyimpan `Child` per service. Aturannya:

- Port dicek dulu; kalau terpakai, service tidak dinyalakan dan pesan error menyebut PID pemakainya.
- Setiap service menulis log ke `logs/<id>.log`, jadi kegagalan start bisa dibaca.
- Di Windows, penghentian memakai `taskkill /T /F` supaya anak proses (misalnya worker MySQL) tidak tertinggal.
- PID dicatat di `data/run/<id>.pid`. Saat aplikasi dibuka lagi, PID sisa yang masih memegang port service dihentikan.

## Virtual host

Setiap subfolder `www/` menjadi satu situs. Nama folder dipakai langsung sebagai nama host, jadi hanya huruf kecil, angka, dan tanda hubung yang diterima; folder dengan nama lain dilewati dan dilaporkan, bukan diubah diam-diam.

Virtual host ditulis ke `etc/vhosts/apache-<nama>.conf` dan `etc/vhosts/nginx-<nama>.conf`. Berkas `httpd.conf` dan `nginx.conf` dari paket resmi disesuaikan seperlunya (port, DocumentRoot, include), bukan ditulis ulang dari nol.

File hosts hanya disentuh di antara penanda:

```
# >>> larasan: blok otomatis, jangan diedit manual >>>
...
# <<< larasan: akhir blok otomatis <<<
```

Baris lain milik pengguna tidak pernah diubah, dan file dicadangkan ke `hosts.larasan.bak` sebelum ditulis.

## State

`data/state.json` menyimpan versi terpasang, versi aktif, status jeda situs, profil, dan pengaturan. Penulisan atomik: tulis ke berkas sementara, lalu rename. Kalau berkas rusak, Larasan berhenti dengan pesan jelas dan **tidak** menimpanya dengan state kosong.
