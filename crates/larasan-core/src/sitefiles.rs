//! Berkas dan catatan satu situs, untuk halaman detail situs.
//!
//! Semua batas di sini disengaja: halaman detail hanya perlu melihat isi satu
//! folder situs, bukan menelusuri seluruh disk. Symlink yang menunjuk keluar
//! folder situs tidak pernah diikuti, nama situs tidak boleh mengandung
//! pemisah path, dan ukuran yang dibaca/ditulis dibatasi.

use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::paths::Layout;

/// Batas ukuran catatan yang dibaca dan ditulis.
pub const BATAS_CATATAN: u64 = 1024 * 1024;

/// Batas jumlah entri yang dikirim ke UI.
pub const BATAS_ENTRI: usize = 500;

/// Nama berkas catatan LAMA, di dalam folder situs.
///
/// Catatan tidak lagi disimpan di sini: folder situs disajikan web server, jadi
/// berkas apa pun di dalamnya bisa dibaca siapa pun yang menjangkau situs itu -
/// dan dengan tunnel ngrok, siapa pun di internet. Berkas ini hanya dibaca
/// sekali untuk dipindahkan ke folder data aplikasi.
pub const NAMA_CATATAN_LAMA: &str = ".larasan-notes.txt";

/// Satu entri di folder situs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SiteFile {
    pub name: String,
    pub is_dir: bool,
    pub byte_size: u64,
    /// Waktu ubah dalam detik sejak epoch. 0 kalau tidak terbaca.
    pub modified_at: u64,
}

/// Folder satu situs, kalau namanya memang nama situs yang sah.
///
/// Nama dengan pemisah path, `..`, atau titik saja ditolak lebih dulu: itu
/// bukan nama situs, dan meneruskannya ke `join` berarti keluar dari folder
/// situs.
pub fn root_situs(www: &Path, nama: &str) -> Result<PathBuf> {
    let nama = nama.trim();
    if nama.is_empty() {
        return Err(Error::config("the site name is empty".to_string()));
    }
    if nama == "."
        || nama == ".."
        || nama.contains('/')
        || nama.contains('\\')
        || Path::new(nama)
            .components()
            .any(|bagian| !matches!(bagian, Component::Normal(_)))
    {
        return Err(Error::config(format!(
            "{nama} is not a site name: it contains a path separator or .."
        )));
    }
    let root = www.join(nama);
    let meta = std::fs::symlink_metadata(&root)
        .map_err(|_| Error::config(format!("there is no site named {nama}")))?;
    if !meta.is_dir() || meta.file_type().is_symlink() {
        return Err(Error::config(format!("there is no site named {nama}")));
    }
    Ok(root)
}

/// Isi folder situs, satu tingkat, urut nama.
///
/// Hasil kedua adalah jumlah entri yang tidak dikirim karena melewati
/// `BATAS_ENTRI`; UI bisa menyebutkan itu apa adanya alih-alih berpura-pura
/// folder situs hanya berisi sedikit berkas.
pub fn daftar(root: &Path) -> Result<(Vec<SiteFile>, usize)> {
    let entries = std::fs::read_dir(root).map_err(|err| Error::io(root, err))?;
    let kanonik_root = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let mut hasil: Vec<SiteFile> = Vec::new();
    let mut dilewati = 0usize;
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(_) => {
                dilewati += 1;
                continue;
            }
        };
        let path = entry.path();
        let nama = entry.file_name().to_string_lossy().to_string();
        let meta = match std::fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(_) => {
                dilewati += 1;
                continue;
            }
        };
        let is_dir;
        let mut byte_size = meta.len();
        if meta.file_type().is_symlink() {
            // Tautan ke luar folder situs tidak ditampilkan: isinya bukan milik
            // situs ini, dan membacanya berarti keluar dari batas.
            let target = match std::fs::canonicalize(&path) {
                Ok(target) => target,
                Err(_) => {
                    dilewati += 1;
                    continue;
                }
            };
            if !target.starts_with(&kanonik_root) {
                dilewati += 1;
                continue;
            }
            is_dir = target.is_dir();
            byte_size = std::fs::metadata(&target)
                .map(|meta| meta.len())
                .unwrap_or(0);
        } else {
            is_dir = meta.is_dir();
        }
        if hasil.len() >= BATAS_ENTRI {
            dilewati += 1;
            continue;
        }
        hasil.push(SiteFile {
            name: nama,
            is_dir,
            byte_size,
            modified_at: meta
                .modified()
                .ok()
                .and_then(|waktu| waktu.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|delta| delta.as_secs())
                .unwrap_or(0),
        });
    }
    hasil.sort_by_key(|berkas| berkas.name.to_lowercase());
    Ok((hasil, dilewati))
}

/// Membaca catatan situs. Berkas yang belum ada berarti catatan kosong, bukan
/// galat: setiap situs baru dimulai tanpa catatan.
/// Berkas catatan satu situs, di folder data aplikasi.
///
/// Di luar folder situs dengan sengaja: apa pun yang ada di folder situs
/// disajikan web server, dan catatan situs berisi hal-hal yang bukan untuk
/// umum ("klien minta salinan staging sebelum Jumat").
pub fn path_catatan(layout: &Layout, nama: &str) -> PathBuf {
    layout.data().join("site-notes").join(format!("{nama}.txt"))
}

/// Memindahkan catatan lama dari folder situs ke folder data.
///
/// Hanya kalau catatan baru belum ada dan berkas lama memang berkas biasa
/// (bukan symlink). Berkas lama dihapus sesudah isinya tersimpan, karena
/// membiarkannya berarti membiarkan kebocoran yang sama tetap terbuka.
fn pindahkan_catatan_lama(layout: &Layout, nama: &str, root: &Path) -> Option<String> {
    let lama = root.join(NAMA_CATATAN_LAMA);
    let meta = std::fs::symlink_metadata(&lama).ok()?;
    if !meta.is_file() || meta.file_type().is_symlink() {
        return None;
    }
    let isi = std::fs::read_to_string(&lama).ok()?;
    let baru = path_catatan(layout, nama);
    if let Some(induk) = baru.parent() {
        let _ = std::fs::create_dir_all(induk);
    }
    // Salin dulu, baca ulang untuk memastikan isinya benar-benar sampai, baru
    // hapus berkas lama. Kalau salah satu langkah gagal, berkas lama TIDAK
    // dihapus dan catatannya tetap terbaca dari sana: kehilangan tulisan
    // pengguna jauh lebih buruk daripada kebocoran yang sedang diperbaiki.
    let tersalin = crate::paths::write_atomic(&baru, isi.as_bytes()).is_ok()
        && std::fs::read_to_string(&baru)
            .map(|kembali| kembali == isi)
            .unwrap_or(false);
    if tersalin {
        let _ = std::fs::remove_file(&lama);
    } else {
        // Salinan yang tidak utuh tidak boleh tertinggal: ia akan dibaca
        // sebagai catatan yang benar pada pembukaan berikutnya.
        let _ = std::fs::remove_file(&baru);
    }
    Some(isi)
}

/// Memindahkan catatan lama dari folder SEMUA situs ke folder data.
///
/// Dulu pemindahan hanya terjadi saat catatan satu situs dibaca, jadi situs
/// yang panelnya tidak pernah dibuka masih menyimpan `.larasan-notes.txt` di
/// foldernya - dan folder situs disajikan web server. Start all memanggil ini
/// supaya lapis kedua (vhost) bukan satu-satunya penahan.
///
/// Mengembalikan jumlah catatan yang benar-benar berpindah (berkas baru ada
/// dan isinya terbaca). Situs yang foldernya tidak ada atau namanya tidak sah
/// dilewati tanpa galat: satu situs bermasalah tidak boleh menahan yang lain.
pub fn pindahkan_catatan_lama_semua(layout: &Layout, nama_situs: &[String]) -> usize {
    let mut dipindah = 0;
    for nama in nama_situs {
        let Ok(root) = root_situs(&layout.www(), nama) else {
            continue;
        };
        if !root.is_dir() || path_catatan(layout, nama).is_file() {
            continue;
        }
        pindahkan_catatan_lama(layout, nama, &root);
        // Dihitung dari hasilnya, bukan dari nilai kembalian: pemindahan yang
        // gagal menyalin tetap mengembalikan isi lama untuk dibaca, dan
        // menghitungnya sebagai berhasil akan menutupi kebocoran yang tersisa.
        if path_catatan(layout, nama).is_file() {
            dipindah += 1;
        }
    }
    dipindah
}

pub fn baca_catatan(layout: &Layout, nama: &str, root: &Path) -> Result<String> {
    let path = path_catatan(layout, nama);
    if !path.exists() {
        if let Some(isi) = pindahkan_catatan_lama(layout, nama, root) {
            return Ok(isi);
        }
    }
    let meta = match std::fs::symlink_metadata(&path) {
        Ok(meta) => meta,
        Err(_) => return Ok(String::new()),
    };
    if meta.file_type().is_symlink() {
        return Err(Error::config(format!(
            "{} is a symlink, so it is not read",
            path.display()
        )));
    }
    if !meta.is_file() {
        return Ok(String::new());
    }
    if meta.len() > BATAS_CATATAN {
        return Err(Error::config(format!(
            "the notes file is {} bytes, more than the {} byte limit",
            meta.len(),
            BATAS_CATATAN
        )));
    }
    std::fs::read_to_string(&path).map_err(|err| Error::io(&path, err))
}

/// Menulis catatan situs. Hanya berkas catatan di dalam folder situs ini yang
/// disentuh, dan target yang berupa symlink ditolak.
pub fn tulis_catatan(layout: &Layout, nama: &str, teks: &str) -> Result<()> {
    if teks.len() as u64 > BATAS_CATATAN {
        return Err(Error::config(format!(
            "the notes are {} bytes, more than the {} byte limit",
            teks.len(),
            BATAS_CATATAN
        )));
    }
    let path = path_catatan(layout, nama);
    if let Some(induk) = path.parent() {
        std::fs::create_dir_all(induk).map_err(|err| Error::io(induk, err))?;
    }
    if let Ok(meta) = std::fs::symlink_metadata(&path) {
        if meta.file_type().is_symlink() {
            return Err(Error::config(format!(
                "{} is a symlink, so it is not written",
                path.display()
            )));
        }
        if meta.is_dir() {
            return Err(Error::config(format!(
                "{} is a folder, so the notes cannot be written",
                path.display()
            )));
        }
    }
    // Berkas sementara lalu ganti nama: hard link ke berkas catatan tidak bisa
    // memotong berkas lain, dan catatan tidak pernah setengah tertulis.
    crate::paths::write_atomic(&path, teks.as_bytes())
        .map_err(|err| Error::io(&path, std::io::Error::other(err.to_string())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::tempdir_aman;

    fn www_uji() -> (tempfile::TempDir, PathBuf) {
        let dir = tempdir_aman();
        let www = dir.path().join("www");
        std::fs::create_dir_all(www.join("blog")).expect("www");
        (dir, www)
    }

    /// Layout untuk tes catatan: catatan disimpan di folder data, bukan di www.
    fn layout_uji(dir: &std::path::Path) -> crate::paths::Layout {
        let layout = crate::paths::Layout::new(dir);
        layout.ensure().expect("folder layout");
        layout
    }

    #[test]
    fn nama_situs_tidak_dikenal_ditolak() {
        let (_dir, www) = www_uji();
        let pesan = root_situs(&www, "tidak-ada")
            .expect_err("harus ditolak")
            .to_string();
        assert!(pesan.contains("no site named tidak-ada"), "{pesan}");
    }

    #[test]
    fn nama_dengan_pemisah_path_dan_titik_dua_ditolak() {
        let (_dir, www) = www_uji();
        for nama in ["../blog", "blog/..", r"..\blog", "..", ".", "blog/"] {
            let hasil = root_situs(&www, nama);
            assert!(hasil.is_err(), "{nama:?} harus ditolak");
        }
    }

    #[test]
    fn daftar_memuat_berkas_dan_folder() {
        let (_dir, www) = www_uji();
        let root = root_situs(&www, "blog").expect("root");
        std::fs::write(root.join("index.php"), "<?php").expect("berkas");
        std::fs::create_dir_all(root.join("uploads")).expect("folder");

        let (daftar, dilewati) = daftar(&root).expect("daftar");
        assert_eq!(dilewati, 0);
        assert_eq!(daftar.len(), 2);
        assert_eq!(daftar[0].name, "index.php");
        assert!(!daftar[0].is_dir);
        assert_eq!(daftar[0].byte_size, 5);
        assert_eq!(daftar[1].name, "uploads");
        assert!(daftar[1].is_dir);
    }

    #[cfg(unix)]
    #[test]
    fn symlink_keluar_folder_situs_tidak_ditampilkan() {
        let (_dir, www) = www_uji();
        let root = root_situs(&www, "blog").expect("root");
        std::fs::create_dir_all(root.join("uploads")).expect("folder");
        std::os::unix::fs::symlink("/etc", root.join("luar")).expect("symlink");

        let (daftar, dilewati) = daftar(&root).expect("daftar");
        assert!(
            !daftar.iter().any(|berkas| berkas.name == "luar"),
            "symlink keluar folder situs tidak boleh tampil: {daftar:?}"
        );
        assert_eq!(dilewati, 1, "yang dilewati harus dihitung");
    }

    #[test]
    fn catatan_yang_belum_ada_berarti_kosong() {
        let (dir, www) = www_uji();
        let layout = layout_uji(dir.path());
        let root = root_situs(&www, "blog").expect("root");
        assert_eq!(baca_catatan(&layout, "blog", &root).expect("baca"), "");
    }

    #[test]
    fn catatan_ditulis_lalu_dibaca() {
        let (dir, www) = www_uji();
        let layout = layout_uji(dir.path());
        let root = root_situs(&www, "blog").expect("root");
        tulis_catatan(&layout, "blog", "domain lama: blog.test\n").expect("tulis");
        assert_eq!(
            baca_catatan(&layout, "blog", &root).expect("baca"),
            "domain lama: blog.test\n"
        );
        // Catatan TIDAK ditulis di folder situs: folder itu disajikan web server.
        assert!(path_catatan(&layout, "blog").is_file());
        assert!(!root.join(NAMA_CATATAN_LAMA).exists());
    }

    /// Catatan lama di folder situs dipindahkan sekali, dan berkas lamanya
    /// dihapus: membiarkannya berarti kebocoran yang sama tetap terbuka.
    #[test]
    fn catatan_lama_dipindahkan_dari_folder_situs() {
        let (dir, www) = www_uji();
        let layout = layout_uji(dir.path());
        let root = root_situs(&www, "blog").expect("root");
        std::fs::write(root.join(NAMA_CATATAN_LAMA), "isi lama\n").expect("berkas lama");

        assert_eq!(
            baca_catatan(&layout, "blog", &root).expect("baca"),
            "isi lama\n"
        );
        assert!(
            !root.join(NAMA_CATATAN_LAMA).exists(),
            "berkas lama harus hilang"
        );
        assert!(
            path_catatan(&layout, "blog").is_file(),
            "catatan pindah ke folder data"
        );
        // Membaca lagi memakai berkas baru, bukan migrasi ulang.
        assert_eq!(
            baca_catatan(&layout, "blog", &root).expect("baca"),
            "isi lama\n"
        );
    }

    /// Kalau salinan gagal, berkas lama tetap ada dan catatannya tetap
    /// terbaca - pengguna tidak kehilangan tulisannya karena perbaikan
    /// keamanan.
    #[test]
    fn migrasi_catatan_yang_gagal_tidak_menghapus_berkas_lama() {
        let (dir, www) = www_uji();
        let layout = layout_uji(dir.path());
        let root = root_situs(&www, "blog").expect("root");
        std::fs::write(root.join(NAMA_CATATAN_LAMA), "isi lama\n").expect("berkas lama");
        // Folder data dibuat tidak bisa ditulisi dengan menaruh berkas di
        // tempat folder catatan seharusnya berada.
        let catatan_dir = layout.data().join("site-notes");
        std::fs::write(&catatan_dir, b"bukan folder").expect("penghalang");

        assert_eq!(
            baca_catatan(&layout, "blog", &root).expect("baca"),
            "isi lama\n",
            "catatan lama tetap terbaca walau migrasi gagal"
        );
        assert!(
            root.join(NAMA_CATATAN_LAMA).is_file(),
            "berkas lama tidak boleh dihapus kalau salinan gagal"
        );
    }

    #[test]
    fn catatan_lebih_dari_satu_megabyte_ditolak() {
        let (dir, www) = www_uji();
        let layout = layout_uji(dir.path());
        let root = root_situs(&www, "blog").expect("root");
        let besar = "x".repeat(BATAS_CATATAN as usize + 1);
        let pesan = tulis_catatan(&layout, "blog", &besar)
            .expect_err("harus ditolak")
            .to_string();
        assert!(pesan.contains("more than the"), "{pesan}");

        // Berkas besar yang sudah ada juga tidak dibaca.
        let besar_path = path_catatan(&layout, "blog");
        std::fs::create_dir_all(besar_path.parent().expect("induk")).expect("folder catatan");
        std::fs::write(&besar_path, besar).expect("berkas besar");
        assert!(baca_catatan(&layout, "blog", &root).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn catatan_berupa_symlink_ditolak() {
        let (dir, www) = www_uji();
        let layout = layout_uji(dir.path());
        let root = root_situs(&www, "blog").expect("root");
        let luar = root.parent().expect("induk").join("luar.txt");
        std::fs::write(&luar, "isi lain").expect("berkas");
        let target = path_catatan(&layout, "blog");
        std::fs::create_dir_all(target.parent().expect("induk")).expect("folder catatan");
        std::os::unix::fs::symlink(&luar, &target).expect("symlink");

        assert!(
            baca_catatan(&layout, "blog", &root).is_err(),
            "membaca symlink harus ditolak"
        );
        assert!(
            tulis_catatan(&layout, "blog", "baru").is_err(),
            "menulis lewat symlink harus ditolak"
        );
        assert_eq!(std::fs::read_to_string(&luar).expect("isi"), "isi lain");
    }
}
