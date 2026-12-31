//! Cek Linux: rujukan berkas yang ejaannya berbeda dari nama di disk.
//!
//! Windows tidak membedakan huruf besar-kecil, Linux membedakannya. Rujukan
//! `assets/Logo.png` yang di disk bernama `assets/logo.png` berjalan di
//! komputer pengembang lalu 404 di hosting Linux. Cek ini membaca rujukan
//! statis di dalam folder situs dan membandingkannya dengan ejaan sebenarnya
//! di disk.
//!
//! Batasnya disengaja: hanya rujukan statis di dalam berkas teks yang dibaca.
//! Rujukan yang dibentuk dari variabel tidak bisa dinilai tanpa menjalankan
//! kodenya, dan diam soal itu lebih baik daripada menuduh yang salah. Rujukan
//! yang berkasnya memang tidak ada juga tidak dilaporkan: itu bukan soal huruf
//! besar-kecil, dan Windows pun akan gagal membukanya.
//!
//! Perbandingan ejaan selalu memakai daftar isi folder, bukan `Path::exists`.
//! Di Windows `exists` menjawab `true` untuk ejaan apa pun, jadi cek yang
//! memakai `exists` tidak akan pernah menemukan apa pun di komputer tempat
//! aplikasi ini dipakai.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

/// Batas jumlah berkas yang dibaca dalam satu folder situs.
pub const BATAS_BERKAS: usize = 4000;
/// Batas ukuran satu berkas yang dibaca.
pub const BATAS_BYTE_BERKAS: u64 = 512 * 1024;
/// Batas jumlah temuan yang dikirim ke UI.
pub const BATAS_TEMUAN: usize = 200;
/// Batas kedalaman folder yang ditelusuri, dihitung dari folder situs.
pub const BATAS_DALAM: usize = 12;
/// Batas jumlah rujukan yang diperiksa per berkas.
const BATAS_RUJUKAN_BERKAS: usize = 500;

/// Berkas yang dibaca. Selain ini tidak dibaca: rujukan di dalam biner atau di
/// dalam berkas data tidak bisa dinilai dengan aman.
const EKSTENSI: &[&str] = &["php", "phtml", "inc", "html", "htm", "css", "js", "mjs"];

/// Folder yang tidak ditelusuri. `vendor` sengaja TIDAK dilewati: rujukan yang
/// salah huruf di dalam paket pihak ketiga tetap 404 di hosting, dan itulah
/// yang ingin diketahui sebelum mengunggah.
const FOLDER_DILEWATI: &[&str] = &[".git", "node_modules", ".idea", ".vscode", ".svn", "target"];

/// Satu rujukan yang ejaannya tidak cocok dengan disk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Temuan {
    /// Berkas yang memuat rujukan, relatif terhadap folder situs, memakai `/`.
    pub berkas: String,
    /// Nomor baris, mulai dari 1.
    pub baris: usize,
    /// Rujukan seperti ditulis di berkas.
    pub rujukan: String,
    /// Ejaan yang benar menurut disk, untuk rujukan yang sama.
    pub ejaan_disk: String,
}

/// Hasil satu kali cek.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaporanCek {
    pub temuan: Vec<Temuan>,
    /// Jumlah berkas teks yang benar-benar dibaca.
    pub berkas_diperiksa: usize,
    /// `true` kalau batas berkas atau batas temuan tercapai, jadi hasilnya
    /// bukan seluruh isi folder situs.
    pub dipotong: bool,
}

impl LaporanCek {
    /// Satu kalimat untuk pengguna, dalam bahasa aplikasi.
    pub fn ringkas(&self) -> String {
        if self.temuan.is_empty() {
            if self.berkas_diperiksa == 0 {
                return "no text file to check in this site folder".to_string();
            }
            return format!("no case mismatch in {} file(s)", self.berkas_diperiksa);
        }
        let dasar = format!(
            "{} reference(s) in {} file(s) do not match the case on disk",
            self.temuan.len(),
            self.berkas_diperiksa
        );
        if self.dipotong {
            format!("{dasar} (only the first {BATAS_TEMUAN} are shown)")
        } else {
            dasar
        }
    }
}

/// Memeriksa satu folder situs.
pub fn cek(root: &Path) -> Result<LaporanCek> {
    let meta = std::fs::symlink_metadata(root).map_err(|err| Error::io(root, err))?;
    if !meta.is_dir() || meta.file_type().is_symlink() {
        return Err(Error::config(format!(
            "{} is not a site folder",
            root.display()
        )));
    }
    let (berkas, berkas_dipotong) = kumpulkan_berkas(root)?;
    let mut temuan: Vec<Temuan> = Vec::new();
    let mut dipotong = berkas_dipotong;
    let mut diperiksa = 0usize;
    for path in &berkas {
        // Berkas yang tidak terbaca dilewati: satu berkas terkunci tidak boleh
        // membatalkan seluruh cek.
        let Ok(isi) = std::fs::read_to_string(path) else {
            continue;
        };
        diperiksa += 1;
        let relatif = relatif_ke(root, path);
        let folder = path.parent().unwrap_or(root);
        let mut sudah: BTreeSet<(usize, String)> = BTreeSet::new();
        for (posisi, baris) in isi.lines().enumerate() {
            for rujukan in rujukan_dalam_baris(baris) {
                if !sudah.insert((posisi + 1, rujukan.clone())) {
                    continue;
                }
                let Some(ejaan) = periksa_rujukan(root, folder, &rujukan) else {
                    continue;
                };
                if temuan.len() >= BATAS_TEMUAN {
                    dipotong = true;
                    break;
                }
                temuan.push(Temuan {
                    berkas: relatif.clone(),
                    baris: posisi + 1,
                    rujukan,
                    ejaan_disk: ejaan,
                });
            }
            if temuan.len() >= BATAS_TEMUAN {
                dipotong = true;
                break;
            }
        }
        if temuan.len() >= BATAS_TEMUAN {
            break;
        }
    }
    Ok(LaporanCek {
        temuan,
        berkas_diperiksa: diperiksa,
        dipotong,
    })
}

/// Semua berkas teks di bawah `root`, urut supaya hasilnya bisa diulang.
fn kumpulkan_berkas(root: &Path) -> Result<(Vec<PathBuf>, bool)> {
    let mut hasil: Vec<PathBuf> = Vec::new();
    let mut dipotong = false;
    telusuri(root, 0, &mut hasil, &mut dipotong)?;
    hasil.sort();
    Ok((hasil, dipotong))
}

fn telusuri(
    folder: &Path,
    dalam: usize,
    hasil: &mut Vec<PathBuf>,
    dipotong: &mut bool,
) -> Result<()> {
    if dalam > BATAS_DALAM || hasil.len() >= BATAS_BERKAS {
        *dipotong = true;
        return Ok(());
    }
    let isi = match std::fs::read_dir(folder) {
        Ok(isi) => isi,
        Err(err) => return Err(Error::io(folder, err)),
    };
    for entri in isi {
        let entri = entri.map_err(|err| Error::io(folder, err))?;
        let path = entri.path();
        // Symlink tidak diikuti sama sekali: cek ini tidak boleh keluar dari
        // folder situs, dan symlink bisa menunjuk ke mana saja.
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            let nama = entri.file_name().to_string_lossy().to_lowercase();
            if FOLDER_DILEWATI.contains(&nama.as_str()) {
                continue;
            }
            telusuri(&path, dalam + 1, hasil, dipotong)?;
            continue;
        }
        if !meta.is_file() || meta.len() > BATAS_BYTE_BERKAS {
            continue;
        }
        if !berekstensi_teks(&path) {
            continue;
        }
        if hasil.len() >= BATAS_BERKAS {
            *dipotong = true;
            return Ok(());
        }
        hasil.push(path);
    }
    Ok(())
}

fn berekstensi_teks(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    EKSTENSI.contains(&ext.to_lowercase().as_str())
}

fn relatif_ke(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .components()
        .map(|bagian| bagian.as_os_str().to_string_lossy().to_string())
        .collect::<Vec<_>>()
        .join("/")
}

/// Rujukan statis di satu baris: `include`/`require` PHP, atribut `src` dan
/// `href`, serta `url(...)` di CSS.
fn rujukan_dalam_baris(baris: &str) -> Vec<String> {
    let bytes: Vec<u8> = baris.bytes().map(|b| b.to_ascii_lowercase()).collect();
    let mut hasil: Vec<String> = Vec::new();
    for kunci in ["include_once", "require_once", "include", "require"] {
        let mut dari = 0usize;
        while let Some(at) = cari(&bytes, kunci.as_bytes(), dari) {
            let setelah = at + kunci.len();
            let utuh_kiri = at == 0 || !kata(bytes[at - 1]);
            let utuh_kanan = setelah >= bytes.len() || !kata(bytes[setelah]);
            if utuh_kiri && utuh_kanan {
                if let Some(teks) = ambil_kutipan(baris, setelah) {
                    hasil.push(teks);
                } else if let Some(teks) = ambil_setelah_dir(baris, setelah) {
                    // `include __DIR__ . '/app/x.php'`: kutipannya bukan
                    // argumen pertama, tetapi tetap path statis.
                    hasil.push(teks);
                }
            }
            dari = setelah;
        }
    }
    for kunci in ["src", "href"] {
        let mut dari = 0usize;
        while let Some(at) = cari(&bytes, kunci.as_bytes(), dari) {
            let setelah = at + kunci.len();
            let utuh_kiri = at == 0 || !kata(bytes[at - 1]);
            if utuh_kiri {
                let mut posisi = setelah;
                while posisi < bytes.len() && bytes[posisi] == b' ' {
                    posisi += 1;
                }
                if posisi < bytes.len() && bytes[posisi] == b'=' {
                    if let Some(teks) = ambil_kutipan(baris, posisi + 1) {
                        hasil.push(teks);
                    }
                }
            }
            dari = setelah;
        }
    }
    let mut dari = 0usize;
    while let Some(at) = cari(&bytes, b"url", dari) {
        let setelah = at + 3;
        let utuh_kiri = at == 0 || !kata(bytes[at - 1]);
        if utuh_kiri {
            let mut posisi = setelah;
            while posisi < bytes.len() && bytes[posisi] == b' ' {
                posisi += 1;
            }
            if posisi < bytes.len() && bytes[posisi] == b'(' {
                if let Some(teks) = ambil_sampai_tutup(baris, posisi + 1) {
                    hasil.push(teks);
                }
            }
        }
        dari = setelah;
    }
    hasil.truncate(BATAS_RUJUKAN_BERKAS);
    hasil
}

fn kata(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn cari(teks: &[u8], jarum: &[u8], dari: usize) -> Option<usize> {
    if jarum.is_empty() || teks.len() < jarum.len() {
        return None;
    }
    let mut posisi = dari;
    while posisi + jarum.len() <= teks.len() {
        if &teks[posisi..posisi + jarum.len()] == jarum {
            return Some(posisi);
        }
        posisi += 1;
    }
    None
}

/// Isi tanda kutip pertama sesudah `dari`, melewati spasi dan satu kurung buka.
fn ambil_kutipan(baris: &str, dari: usize) -> Option<String> {
    let bytes = baris.as_bytes();
    let mut posisi = dari;
    while posisi < bytes.len() && (bytes[posisi] == b' ' || bytes[posisi] == b'\t') {
        posisi += 1;
    }
    if posisi < bytes.len() && bytes[posisi] == b'(' {
        posisi += 1;
        while posisi < bytes.len() && (bytes[posisi] == b' ' || bytes[posisi] == b'\t') {
            posisi += 1;
        }
    }
    if posisi >= bytes.len() {
        return None;
    }
    let pembuka = bytes[posisi];
    if pembuka != b'\'' && pembuka != b'"' {
        return None;
    }
    let mulai = posisi + 1;
    let mut akhir = mulai;
    while akhir < bytes.len() && bytes[akhir] != pembuka {
        akhir += 1;
    }
    if akhir >= bytes.len() || akhir == mulai || akhir - mulai > 400 {
        return None;
    }
    Some(baris[mulai..akhir].to_string())
}

/// Kutipan yang dirangkai dengan `__DIR__`, `__FILE__`, atau `dirname(...)`.
///
/// Bentuk ini bentuk yang paling sering dipakai di PHP, dan tanpa ini cek
/// hanya melihat `include 'x.php'` yang jarang ditulis orang.
fn ambil_setelah_dir(baris: &str, dari: usize) -> Option<String> {
    let sisa = &baris[dari..];
    let sisa_kecil = sisa.to_ascii_lowercase();
    if !sisa.contains("__DIR__") && !sisa.contains("__FILE__") && !sisa_kecil.contains("dirname") {
        return None;
    }
    let bytes = baris.as_bytes();
    let mut posisi = dari;
    while posisi < bytes.len() {
        let b = bytes[posisi];
        if b == b';' || b == b'?' || b == b'>' {
            return None;
        }
        if b == b'\'' || b == b'"' {
            let mut sebelum = posisi;
            while sebelum > dari && (bytes[sebelum - 1] == b' ' || bytes[sebelum - 1] == b'\t') {
                sebelum -= 1;
            }
            // Kutipan yang berdiri sendiri tanpa rangkaian bukan path statis.
            if sebelum == dari || matches!(bytes[sebelum - 1], b'.' | b'(' | b',') {
                return ambil_kutipan(baris, posisi);
            }
        }
        posisi += 1;
    }
    None
}

/// Isi `url(...)` di CSS: sampai tanda kutip penutup atau kurung tutup.
fn ambil_sampai_tutup(baris: &str, dari: usize) -> Option<String> {
    let bytes = baris.as_bytes();
    let mut posisi = dari;
    while posisi < bytes.len() && (bytes[posisi] == b' ' || bytes[posisi] == b'\t') {
        posisi += 1;
    }
    if posisi >= bytes.len() {
        return None;
    }
    let pembuka = bytes[posisi];
    if pembuka == b'\'' || pembuka == b'"' {
        return ambil_kutipan(baris, posisi);
    }
    let mulai = posisi;
    let mut akhir = mulai;
    while akhir < bytes.len()
        && bytes[akhir] != b')'
        && bytes[akhir] != b'"'
        && bytes[akhir] != b'\''
    {
        akhir += 1;
    }
    if akhir >= bytes.len() || akhir == mulai {
        return None;
    }
    Some(baris[mulai..akhir].trim().to_string())
}

/// Ejaan di disk untuk satu rujukan, kalau ejaannya berbeda. `None` berarti
/// rujukannya tidak bisa dinilai (bukan path lokal, dinamis, atau berkasnya
/// memang tidak ada).
fn periksa_rujukan(root: &Path, folder: &Path, rujukan: &str) -> Option<String> {
    let bersih = bersihkan(rujukan)?;
    let mut sekarang = if bersih.starts_with('/') {
        root.to_path_buf()
    } else {
        folder.to_path_buf()
    };
    let mut ejaan: Vec<String> = Vec::new();
    let mut beda = false;
    for bagian in bersih.split('/') {
        match bagian {
            "" | "." => continue,
            ".." => {
                if !sekarang.pop() {
                    return None;
                }
                ejaan.pop();
                continue;
            }
            nama => {
                let (di_disk, sama) = cari_di(&sekarang, nama)?;
                if !sama {
                    beda = true;
                }
                sekarang = sekarang.join(&di_disk);
                ejaan.push(di_disk);
            }
        }
    }
    if !beda {
        return None;
    }
    Some(ejaan.join("/"))
}

/// Membuang rujukan yang tidak bisa dinilai sebagai path lokal.
fn bersihkan(rujukan: &str) -> Option<String> {
    let teks = rujukan.trim();
    if teks.is_empty() || teks.len() > 300 {
        return None;
    }
    if teks.starts_with('#')
        || teks.starts_with("//")
        || teks.ends_with('/')
        || teks.contains("://")
        || teks.contains(':')
        || teks.contains("${")
        || teks.contains("{{")
        || teks.contains("<?")
        || teks.contains('$')
        || teks.contains('*')
        || teks.contains('%')
        || teks.contains('?')
        || teks.contains('|')
        || teks.contains('\\')
        || teks.contains('<')
        || teks.contains('>')
        || teks.contains('=')
    {
        return None;
    }
    // Titik dua di atas menolak drive Windows dan skema URL sekaligus.
    let teks = teks.trim_start_matches("./");
    if teks.is_empty() {
        return None;
    }
    Some(teks.to_string())
}

/// Nama di `folder` yang cocok dengan `nama`, persis atau hanya huruf
/// besar-kecilnya. Hasil kedua `true` berarti ejaannya persis sama.
fn cari_di(folder: &Path, nama: &str) -> Option<(String, bool)> {
    let isi = std::fs::read_dir(folder).ok()?;
    let kecil = nama.to_lowercase();
    let mut mirip: Option<String> = None;
    for entri in isi.flatten() {
        let nama_disk = entri.file_name().to_string_lossy().to_string();
        if nama_disk == nama {
            return Some((nama_disk, true));
        }
        if mirip.is_none() && nama_disk.to_lowercase() == kecil {
            mirip = Some(nama_disk);
        }
    }
    mirip.map(|nama_disk| (nama_disk, false))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tulis(folder: &Path, jalur: &str, isi: &str) {
        let path = folder.join(jalur);
        if let Some(induk) = path.parent() {
            std::fs::create_dir_all(induk).expect("folder");
        }
        std::fs::write(path, isi).expect("tulis berkas");
    }

    #[test]
    fn rujukan_include_php_yang_hurufnya_beda_dilaporkan() {
        let dir = tempfile::tempdir().expect("tempdir");
        tulis(dir.path(), "app/Model.php", "<?php\n");
        tulis(
            dir.path(),
            "index.php",
            "<?php\nrequire_once __DIR__ . '/app/model.php';\n",
        );
        let laporan = cek(dir.path()).expect("cek");
        // __DIR__ . '...' bukan rujukan statis: yang dinilai hanya isi kutipan,
        // yaitu '/app/model.php', dan itu dibaca dari akar situs.
        assert_eq!(laporan.temuan.len(), 1);
        assert_eq!(laporan.temuan[0].berkas, "index.php");
        assert_eq!(laporan.temuan[0].baris, 2);
        assert_eq!(laporan.temuan[0].rujukan, "/app/model.php");
        assert_eq!(laporan.temuan[0].ejaan_disk, "app/Model.php");
    }

    #[test]
    fn ejaan_yang_sama_tidak_dilaporkan() {
        let dir = tempfile::tempdir().expect("tempdir");
        tulis(dir.path(), "assets/logo.png", "");
        tulis(dir.path(), "index.html", "<img src=\"assets/logo.png\">\n");
        let laporan = cek(dir.path()).expect("cek");
        assert!(laporan.temuan.is_empty());
        assert_eq!(laporan.berkas_diperiksa, 1);
    }

    #[test]
    fn berkas_yang_memang_tidak_ada_tidak_dilaporkan() {
        let dir = tempfile::tempdir().expect("tempdir");
        tulis(
            dir.path(),
            "index.php",
            "<?php\ninclude 'app/tidak-ada.php';\n",
        );
        let laporan = cek(dir.path()).expect("cek");
        assert!(laporan.temuan.is_empty());
    }

    #[test]
    fn css_url_dengan_huruf_beda_dilaporkan() {
        let dir = tempfile::tempdir().expect("tempdir");
        tulis(dir.path(), "css/Hero.JPG", "");
        tulis(
            dir.path(),
            "css/site.css",
            "body {\n  background: url(hero.jpg);\n}\n",
        );
        let laporan = cek(dir.path()).expect("cek");
        assert_eq!(laporan.temuan.len(), 1);
        assert_eq!(laporan.temuan[0].baris, 2);
        assert_eq!(laporan.temuan[0].ejaan_disk, "Hero.JPG");
    }

    #[test]
    fn folder_di_tengah_juga_dinilai() {
        let dir = tempfile::tempdir().expect("tempdir");
        tulis(dir.path(), "Assets/Img/logo.png", "");
        tulis(
            dir.path(),
            "index.html",
            "<link href=\"assets/img/logo.png\" rel=\"icon\">\n",
        );
        let laporan = cek(dir.path()).expect("cek");
        assert_eq!(laporan.temuan.len(), 1);
        assert_eq!(laporan.temuan[0].ejaan_disk, "Assets/Img/logo.png");
    }

    #[test]
    fn alamat_web_dan_rujukan_dinamis_dilewati() {
        let dir = tempfile::tempdir().expect("tempdir");
        tulis(
            dir.path(),
            "index.html",
            concat!(
                "<script src=\"https://cdn.example.com/app.js\"></script>\n",
                "<a href=\"#top\">top</a>\n",
                "<img src=\"{{ asset('logo.png') }}\">\n",
                "<img src=\"logo-<?= $ukuran ?>.png\">\n",
                "<img src=\"logo.png?v=2\">\n",
            ),
        );
        let laporan = cek(dir.path()).expect("cek");
        assert!(laporan.temuan.is_empty(), "{:?}", laporan.temuan);
    }

    #[test]
    fn garis_miring_terbalik_dari_windows_dinilai() {
        let dir = tempfile::tempdir().expect("tempdir");
        tulis(dir.path(), "app/Model.php", "<?php\n");
        tulis(
            dir.path(),
            "index.php",
            "<?php\ninclude \"app\\\\model.php\";\n",
        );
        let laporan = cek(dir.path()).expect("cek");
        // Garis miring terbalik bukan path yang bisa dinilai di Linux: cek ini
        // tidak menebak, jadi tidak ada temuan.
        assert!(laporan.temuan.is_empty(), "{:?}", laporan.temuan);
    }

    #[test]
    fn symlink_tidak_diikuti() {
        #[cfg(unix)]
        {
            let dir = tempfile::tempdir().expect("tempdir");
            let luar = tempfile::tempdir().expect("tempdir luar");
            tulis(luar.path(), "rahasia.php", "<?php\ninclude 'dalam.php';\n");
            std::os::unix::fs::symlink(luar.path(), dir.path().join("tautan")).expect("symlink");
            let laporan = cek(dir.path()).expect("cek");
            assert_eq!(laporan.berkas_diperiksa, 0);
        }
    }

    #[test]
    fn folder_node_modules_dan_git_dilewati() {
        let dir = tempfile::tempdir().expect("tempdir");
        tulis(dir.path(), "node_modules/x/a.js", "import 'y/Z.js'\n");
        tulis(dir.path(), ".git/a.php", "<?php include 'B.php';\n");
        tulis(dir.path(), "index.php", "<?php\n");
        let laporan = cek(dir.path()).expect("cek");
        assert_eq!(laporan.berkas_diperiksa, 1);
        assert!(laporan.temuan.is_empty());
    }

    #[test]
    fn rujukan_ganda_dihitung_sekali_per_baris() {
        let dir = tempfile::tempdir().expect("tempdir");
        tulis(dir.path(), "logo.PNG", "");
        tulis(
            dir.path(),
            "index.html",
            "<img src=\"logo.png\"><img src=\"logo.png\">\n",
        );
        let laporan = cek(dir.path()).expect("cek");
        assert_eq!(laporan.temuan.len(), 1);
    }

    #[test]
    fn rujukan_dari_akar_situs_memakai_folder_situs() {
        let dir = tempfile::tempdir().expect("tempdir");
        tulis(dir.path(), "App/Http/Controller.php", "<?php\n");
        tulis(
            dir.path(),
            "index.php",
            "<?php\nrequire '/app/http/controller.php';\n",
        );
        let laporan = cek(dir.path()).expect("cek");
        assert_eq!(laporan.temuan.len(), 1);
        assert_eq!(laporan.temuan[0].berkas, "index.php");
        assert_eq!(laporan.temuan[0].rujukan, "/app/http/controller.php");
        assert_eq!(laporan.temuan[0].ejaan_disk, "App/Http/Controller.php");
    }

    #[test]
    fn ringkasan_menyebut_jumlah_berkas_dan_temuan() {
        let kosong = LaporanCek {
            temuan: Vec::new(),
            berkas_diperiksa: 7,
            dipotong: false,
        };
        assert_eq!(kosong.ringkas(), "no case mismatch in 7 file(s)");
        let ada = LaporanCek {
            temuan: vec![Temuan {
                berkas: "index.php".to_string(),
                baris: 1,
                rujukan: "App.php".to_string(),
                ejaan_disk: "app.php".to_string(),
            }],
            berkas_diperiksa: 3,
            dipotong: false,
        };
        assert!(ada.ringkas().contains("1 reference(s) in 3 file(s)"));
    }

    #[test]
    fn batas_temuan_menandai_hasil_dipotong() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut isi = String::new();
        for i in 0..(BATAS_TEMUAN + 5) {
            tulis(dir.path(), &format!("Berkas{i}.php"), "<?php\n");
            isi.push_str(&format!("<?php include 'berkas{i}.php';\n"));
        }
        tulis(dir.path(), "index.php", &isi);
        let laporan = cek(dir.path()).expect("cek");
        assert_eq!(laporan.temuan.len(), BATAS_TEMUAN);
        assert!(laporan.dipotong);
        assert!(laporan.ringkas().contains("only the first"));
    }

    #[test]
    fn folder_situs_yang_tidak_ada_ditolak() {
        let dir = tempfile::tempdir().expect("tempdir");
        let salah = cek(&dir.path().join("tidak-ada"));
        assert!(salah.is_err());
    }
}
