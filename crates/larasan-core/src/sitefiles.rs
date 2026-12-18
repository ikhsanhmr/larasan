//! Berkas dan catatan satu situs, untuk halaman detail situs.
//!
//! Semua batas di sini disengaja: halaman detail hanya perlu melihat isi satu
//! folder situs, bukan menelusuri seluruh disk. Symlink yang menunjuk keluar
//! folder situs tidak pernah diikuti, nama situs tidak boleh mengandung
//! pemisah path, dan ukuran yang dibaca/ditulis dibatasi.

use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

/// Batas ukuran catatan yang dibaca dan ditulis.
pub const BATAS_CATATAN: u64 = 1024 * 1024;

/// Batas jumlah entri yang dikirim ke UI.
pub const BATAS_ENTRI: usize = 500;

/// Nama berkas catatan di dalam folder situs.
pub const NAMA_CATATAN: &str = ".larasan-notes.txt";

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
pub fn baca_catatan(root: &Path) -> Result<String> {
    let path = root.join(NAMA_CATATAN);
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
pub fn tulis_catatan(root: &Path, teks: &str) -> Result<()> {
    if teks.len() as u64 > BATAS_CATATAN {
        return Err(Error::config(format!(
            "the notes are {} bytes, more than the {} byte limit",
            teks.len(),
            BATAS_CATATAN
        )));
    }
    let path = root.join(NAMA_CATATAN);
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
    std::fs::write(&path, teks).map_err(|err| Error::io(&path, err))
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
        let (_dir, www) = www_uji();
        let root = root_situs(&www, "blog").expect("root");
        assert_eq!(baca_catatan(&root).expect("baca"), "");
    }

    #[test]
    fn catatan_ditulis_lalu_dibaca() {
        let (_dir, www) = www_uji();
        let root = root_situs(&www, "blog").expect("root");
        tulis_catatan(&root, "domain lama: blog.test\n").expect("tulis");
        assert_eq!(
            baca_catatan(&root).expect("baca"),
            "domain lama: blog.test\n"
        );
        assert!(root.join(NAMA_CATATAN).is_file());
    }

    #[test]
    fn catatan_lebih_dari_satu_megabyte_ditolak() {
        let (_dir, www) = www_uji();
        let root = root_situs(&www, "blog").expect("root");
        let besar = "x".repeat(BATAS_CATATAN as usize + 1);
        let pesan = tulis_catatan(&root, &besar)
            .expect_err("harus ditolak")
            .to_string();
        assert!(pesan.contains("more than the"), "{pesan}");

        // Berkas besar yang sudah ada juga tidak dibaca.
        std::fs::write(root.join(NAMA_CATATAN), besar).expect("berkas besar");
        assert!(baca_catatan(&root).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn catatan_berupa_symlink_ditolak() {
        let (_dir, www) = www_uji();
        let root = root_situs(&www, "blog").expect("root");
        let luar = root.parent().expect("induk").join("luar.txt");
        std::fs::write(&luar, "isi lain").expect("berkas");
        std::os::unix::fs::symlink(&luar, root.join(NAMA_CATATAN)).expect("symlink");

        assert!(
            baca_catatan(&root).is_err(),
            "membaca symlink harus ditolak"
        );
        assert!(
            tulis_catatan(&root, "baru").is_err(),
            "menulis lewat symlink harus ditolak"
        );
        assert_eq!(std::fs::read_to_string(&luar).expect("isi"), "isi lain");
    }
}
