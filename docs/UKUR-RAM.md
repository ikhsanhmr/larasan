# Mengukur RAM idle dan ukuran installer

Angka RAM idle dan ukuran installer **belum diukur**. Mesin pengembangan proyek ini tidak punya Windows, jadi angka apa pun yang ditulis di sini akan jadi karangan. Yang disediakan adalah cara mengukurnya.

## RAM idle

1. Build release: `cargo tauri build`.
2. Buka PowerShell di folder hasil build.
3. Jalankan:

```powershell
powershell -ExecutionPolicy Bypass -File scripts\measure-idle-ram.ps1 -ExePath .\src-tauri\target\release\larasan.exe
```

Skrip menunggu 30 detik supaya aplikasi idle, lalu mengambil 5 sampel berturut-turut dan melaporkan rata-rata Private Memory dan Working Set. Skrip juga menghitung proses `msedgewebview2` milik aplikasi, karena WebView2 punya RAM sendiri di luar proses utama.

Angka yang perlu dicatat:

- Private Memory rata-rata proses `larasan.exe`
- Working Set rata-rata proses `larasan.exe`
- Jumlah proses `msedgewebview2` dan total RAM-nya

Catatan penting: WebView2 adalah komponen Windows, bukan bagian dari binary Larasan. Kalau tujuannya menekan RAM, WebView2 adalah biaya tetap yang tidak bisa dihilangkan tanpa mengganti arsitektur UI.

## Ukuran installer

```powershell
Get-ChildItem src-tauri\target\release\bundle -Recurse -Include *.exe,*.msi |
  Select-Object Name, @{n='MB';e={[math]::Round($_.Length/1MB,2)}}
```

Yang perlu dicatat: ukuran `larasan.exe`, ukuran installer NSIS, dan ukuran MSI.

## Kenapa profil release diatur begini

`Cargo.toml` memakai `opt-level = "z"`, `lto = true`, `codegen-units = 1`, `panic = "abort"`, dan `strip = true`. Tujuannya satu: binary sekecil mungkin. Kalau nanti ukurannya masih terlalu besar, langkah berikutnya adalah memeriksa fitur bawaan Tauri yang tidak dipakai dan mematikan default features.
