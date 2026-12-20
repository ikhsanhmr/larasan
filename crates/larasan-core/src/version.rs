//! Perbandingan dan pemilihan versi komponen.

use std::cmp::Ordering;
use std::path::Path;

use crate::error::{Error, Result};
use crate::paths::Layout;

/// Mengambil kelompok angka dari sebuah versi, misalnya "8.3.14" -> [8, 3, 14].
pub fn parse_version(text: &str) -> Vec<u64> {
    text.split(|c: char| !c.is_ascii_digit())
        .filter(|part| !part.is_empty())
        // Komponen yang lebih besar dari u64 tetap dihitung sebagai yang
        // terbesar, bukan dibuang. Membuangnya membuat 1.99999999999999999999
        // terbaca sebagai [1] dan kalah dari 1.5.
        .map(|part| part.parse::<u64>().unwrap_or(u64::MAX))
        .collect()
}

/// Perbandingan numerik, bukan alfabet: 8.10 dianggap lebih baru dari 8.9.
pub fn compare_versions(left: &str, right: &str) -> Ordering {
    let a = parse_version(left);
    let b = parse_version(right);
    let len = a.len().max(b.len());
    for index in 0..len {
        let av = a.get(index).copied().unwrap_or(0);
        let bv = b.get(index).copied().unwrap_or(0);
        match av.cmp(&bv) {
            Ordering::Equal => continue,
            other => return other,
        }
    }
    Ordering::Equal
}

/// Perbandingan versi rilis: prarilis selalu di bawah rilis dengan nomor
/// dasar yang sama.
///
/// `compare_versions` membandingkan kelompok angka saja, jadi "5.2.0-rc1"
/// terbaca [5, 2, 0, 1] dan menang atas "5.2.0". Untuk daftar unduhan itu
/// salah: pengguna akan melihat rilis uji di atas rilis stabil dengan nomor
/// yang sama. Di sini akhiran setelah tanda hubung dianggap penanda prarilis.
pub fn compare_rilis(left: &str, right: &str) -> Ordering {
    let (dasar_kiri, prarilis_kiri) = pisah_prarilis(left);
    let (dasar_kanan, prarilis_kanan) = pisah_prarilis(right);
    match compare_versions(dasar_kiri, dasar_kanan) {
        Ordering::Equal => match (prarilis_kiri, prarilis_kanan) {
            (None, None) => Ordering::Equal,
            // Yang tanpa akhiran adalah rilis, jadi lebih baru.
            (None, Some(_)) => Ordering::Greater,
            (Some(_), None) => Ordering::Less,
            // Dua prarilis dengan dasar sama: urutan teksnya yang dipakai,
            // supaya hasilnya tetap pasti.
            (Some(a), Some(b)) => a.cmp(b),
        },
        lain => lain,
    }
}

fn pisah_prarilis(versi: &str) -> (&str, Option<&str>) {
    match versi.split_once('-') {
        Some((dasar, sisa)) => (dasar, Some(sisa)),
        None => (versi, None),
    }
}

/// Apakah tawaran pembaruan dari server boleh ditawarkan dan dipasang.
///
/// Jalur pembaruan dulu memakai tawaran server apa adanya: manifest yang
/// salah unggah, cache CDN yang lama, atau server yang diganti bisa menawarkan
/// versi yang lebih rendah, dan aplikasi akan memasangnya. Versi mundur tidak
/// boleh dipasang: berkas pengaturan dan skema data bisa ikut mundur, dan
/// pengguna tidak pernah memintanya.
///
/// Aturannya satu arah: hanya tawaran yang lebih baru dari versi berjalan yang
/// lolos. Versi yang tidak bisa dibaca angkanya juga ditolak, karena tawaran
/// yang tidak bisa dibandingkan tidak bisa dibuktikan lebih baru.
pub fn boleh_perbarui(berjalan: &str, ditawarkan: &str) -> bool {
    if parse_version(berjalan).is_empty() || parse_version(ditawarkan).is_empty() {
        return false;
    }
    compare_rilis(ditawarkan, berjalan) == Ordering::Greater
}

pub fn sort_versions(versions: &mut [String]) {
    versions.sort_by(|a, b| compare_versions(a, b));
}

/// Versi yang terpasang di `bin/<id>/`. Folder yang namanya bukan versi
/// diabaikan.
pub fn installed_versions(layout: &Layout, component: &str) -> Result<Vec<String>> {
    let dir = layout.component_dir(component);
    let entries = match std::fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(Error::io(&dir, err)),
    };
    let mut versions = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| Error::io(&dir, e))?;
        if !entry.path().is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if parse_version(&name).is_empty() {
            continue;
        }
        versions.push(name);
    }
    sort_versions(&mut versions);
    Ok(versions)
}

/// Versi aktif: pilihan pengguna kalau masih terpasang, kalau tidak versi
/// terbaru yang terpasang.
pub fn resolve_active<'a>(versions: &'a [String], active: Option<&str>) -> Option<&'a str> {
    if let Some(wanted) = active {
        if let Some(found) = versions.iter().find(|v| v.as_str() == wanted) {
            return Some(found.as_str());
        }
    }
    versions.last().map(|v| v.as_str())
}

pub fn component_installed(layout: &Layout, component: &str) -> bool {
    let dir = layout.component_dir(component);
    dir.is_dir()
        && std::fs::read_dir(&dir)
            .map(|mut it| it.next().is_some())
            .unwrap_or(false)
}

pub fn is_dir(path: &Path) -> bool {
    path.is_dir()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prarilis_di_bawah_rilis_dengan_nomor_dasar_sama() {
        assert_eq!(compare_rilis("5.2.0", "5.2.0-rc1"), Ordering::Greater);
        assert_eq!(compare_rilis("5.2.0-rc1", "5.2.0"), Ordering::Less);
        assert_eq!(compare_rilis("5.2.3", "5.2.0-rc1"), Ordering::Greater);
        assert_eq!(compare_rilis("5.2.3", "5.2.3"), Ordering::Equal);
        let mut daftar = vec![
            "5.2.0-rc1".to_string(),
            "5.2.0".to_string(),
            "5.2.3".to_string(),
        ];
        daftar.sort_by(|a, b| compare_rilis(b, a));
        assert_eq!(daftar, vec!["5.2.3", "5.2.0", "5.2.0-rc1"]);
    }

    #[test]
    fn perbandingan_numerik_bukan_alfabet() {
        assert_eq!(compare_versions("8.10.0", "8.9.0"), Ordering::Greater);
        assert_eq!(compare_versions("8.3.14", "8.3.14"), Ordering::Equal);
        assert_eq!(compare_versions("10.11.6", "10.11.10"), Ordering::Less);
    }

    /// Versi mundur dan versi yang sama tidak boleh ditawarkan; versi yang
    /// lebih baru boleh. Uji ini merah kalau jalur pembaruan kembali memakai
    /// tawaran server apa adanya.
    #[test]
    fn hanya_versi_lebih_baru_yang_boleh_ditawarkan() {
        assert!(!boleh_perbarui("0.1.19", "0.1.18"));
        assert!(!boleh_perbarui("0.1.19", "0.1.19"));
        assert!(boleh_perbarui("0.1.19", "0.1.20"));
        assert!(boleh_perbarui("0.1.19", "0.2.0"));
        assert!(!boleh_perbarui("0.2.0", "0.1.99"));
        // Nomor dibandingkan sebagai angka, bukan teks.
        assert!(boleh_perbarui("0.1.9", "0.1.10"));
        assert!(!boleh_perbarui("0.1.10", "0.1.9"));
    }

    /// Prarilis diperlakukan sebagai rilis uji: 0.1.20-rc1 bukan pengganti
    /// 0.1.20, tetapi 0.1.20 tetap pengganti 0.1.20-rc1.
    #[test]
    fn prarilis_tidak_menggantikan_rilis() {
        assert!(!boleh_perbarui("0.1.20", "0.1.20-rc1"));
        assert!(boleh_perbarui("0.1.20-rc1", "0.1.20"));
        assert!(boleh_perbarui("0.1.19", "0.1.20-rc1"));
    }

    /// Tawaran yang angkanya tidak terbaca ditolak: tawaran seperti itu tidak
    /// bisa dibuktikan lebih baru, dan dulu justru terbaca lebih baru dari
    /// versi apa pun.
    #[test]
    fn tawaran_tanpa_angka_ditolak() {
        assert!(!boleh_perbarui("0.1.19", "terbaru"));
        assert!(!boleh_perbarui("0.1.19", ""));
        assert!(!boleh_perbarui("", "0.1.20"));
        assert!(!boleh_perbarui("", ""));
        // Awalan "v" dan metadata build tidak mengubah angkanya.
        assert!(boleh_perbarui("0.1.19", "v0.1.20"));
        assert!(boleh_perbarui("0.1.19", "0.1.20+build7"));
    }

    #[test]
    fn sort_versions_berurutan() {
        let mut versions = vec![
            "8.10.0".to_string(),
            "8.2.1".to_string(),
            "8.9.0".to_string(),
        ];
        sort_versions(&mut versions);
        assert_eq!(versions, vec!["8.2.1", "8.9.0", "8.10.0"]);
    }

    #[test]
    fn resolve_active_memilih_terbaru_kalau_pilihan_hilang() {
        let versions = vec!["8.2.1".to_string(), "8.3.14".to_string()];
        assert_eq!(resolve_active(&versions, Some("8.2.1")), Some("8.2.1"));
        assert_eq!(resolve_active(&versions, Some("7.0.0")), Some("8.3.14"));
        assert_eq!(resolve_active(&[], None), None);
    }

    #[test]
    fn installed_versions_mengabaikan_folder_bukan_versi() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        std::fs::create_dir_all(layout.component_version_dir("php", "8.3.14")).expect("mkdir");
        std::fs::create_dir_all(layout.component_dir("php").join("catatan")).expect("mkdir");

        let versions = installed_versions(&layout, "php").expect("list");
        assert_eq!(versions, vec!["8.3.14".to_string()]);
    }

    #[test]
    fn versi_nol_sepuluh_lebih_baru_dari_nol_sembilan() {
        assert_eq!(compare_versions("0.10", "0.9"), Ordering::Greater);
        assert_eq!(compare_versions("0.9", "0.10"), Ordering::Less);
        let mut versions = vec!["0.10".to_string(), "0.9".to_string()];
        sort_versions(&mut versions);
        assert_eq!(versions, vec!["0.9".to_string(), "0.10".to_string()]);
    }

    #[test]
    fn versi_dua_empat_tujuh_puluh_dua_lebih_baru_dari_dua_empat_sembilan() {
        assert_eq!(compare_versions("2.4.9", "2.4.72"), Ordering::Less);
        assert_eq!(compare_versions("2.4.72", "2.4.9"), Ordering::Greater);
        let mut versions = vec!["2.4.9".to_string(), "2.4.72".to_string()];
        sort_versions(&mut versions);
        assert_eq!(resolve_active(&versions, None), Some("2.4.72"));
    }

    #[test]
    fn versi_terpasang_diurutkan_numerik() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        for version in ["2.4.72", "2.4.9", "2.4.10"] {
            std::fs::create_dir_all(layout.component_version_dir("apache", version))
                .expect("mkdir");
        }
        let versions = installed_versions(&layout, "apache").expect("list");
        assert_eq!(
            versions,
            vec![
                "2.4.9".to_string(),
                "2.4.10".to_string(),
                "2.4.72".to_string()
            ]
        );
        assert_eq!(resolve_active(&versions, None), Some("2.4.72"));
    }

    #[test]
    fn komponen_versi_sangat_besar_tidak_hilang() {
        assert_eq!(
            compare_versions("1.99999999999999999999", "1.5"),
            Ordering::Greater
        );
        assert_eq!(parse_version("1.99999999999999999999").len(), 2);
    }
}
