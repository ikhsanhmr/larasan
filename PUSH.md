# Cara memasukkan kode ini ke GitHub

Folder ini sudah berupa repo git: commit-commit kecil sudah dibuat, branch-nya `main`. Yang tersisa hanya menghubungkan ke repo GitHub dan mendorongnya. Semua langkah di bawah dijalankan oleh kamu di mesinmu, bukan oleh agen.

## Langkah

1. Buka PowerShell atau terminal di folder ini.
2. Tambahkan repo GitHub sebagai remote bernama `origin`, arahkan ke `https://github.com/ikhsanhmr/larasan.git`.
3. Periksa dengan `git remote -v` bahwa alamatnya benar.
4. Dorong branch `main` ke `origin`.
5. Buka https://github.com/ikhsanhmr/larasan dan pastikan commit-nya muncul.

Kalau `git` meminta login, ikuti prompt-nya (browser atau token). Skrip ini tidak menyimpan kredensial apa pun.

## Setelah push

1. Workflow **CI** jalan otomatis pada push ke `main` (tes di Ubuntu dan Windows).
2. Untuk membuat installer, buat tag versi lalu dorong tag itu:

   ```powershell
   git tag v0.1.1
   git push origin v0.1.1
   ```

   Tag `v*` memicu workflow **Build installer Windows**, yang membangun installer NSIS di runner Windows, menyimpannya sebagai artifact `larasan-windows-x64`, lalu melampirkan dua berkas ke GitHub Release: `Larasan_0.1.1_x64-setup.exe` dan `Larasan_0.1.1_x64-setup.exe.sha256`. Halaman `releases/latest` di README akan menunjuk ke rilis ini.
3. Tanpa tag, workflow tetap bisa dijalankan manual dari tab Actions (**Run workflow**). Hasilnya hanya artifact, tidak ada rilis.

Syarat nama aset: versi di `src-tauri/tauri.conf.json` dan `Cargo.toml` harus sama dengan angka di tag. Kalau berbeda, workflow tetap jalan tetapi menulis peringatan di ringkasan.

## Kalau ada yang salah

- `remote: Permission to ... denied`: akun yang login tidak punya izin tulis ke repo itu.
- `failed to push some refs`: repo di GitHub sudah punya commit lain (misalnya README yang dibuat saat repo dibuat). Tarik dulu dengan rebase, baru dorong lagi.
- Jangan memakai force push ke `main` kalau di sana sudah ada commit orang lain.
