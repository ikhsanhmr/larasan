//! Sertifikat lokal dengan mkcert.
//!
//! mkcert membuat CA lokal sendiri dan memasangnya ke trust store sistem.
//! Larasan hanya menyimpan sertifikat di `etc/certs/` dan tidak pernah
//! mengirim apa pun ke luar mesin.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::paths::Layout;
use crate::vhost;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CertPlan {
    pub cert: PathBuf,
    pub key: PathBuf,
    pub commands: Vec<Vec<String>>,
    pub notes: Vec<String>,
}

pub fn cert_paths(layout: &Layout, name: &str) -> (PathBuf, PathBuf) {
    (
        layout.cert_dir().join(format!("{name}.pem")),
        layout.cert_dir().join(format!("{name}-key.pem")),
    )
}

/// Seperti [`cert_paths`], tapi menolak nama yang bisa keluar dari folder
/// `etc/certs`. Semua jalur yang menyusun atau menulis path sertifikat harus
/// lewat sini: nama situs berasal dari nama folder `www`, dan `../../x` akan
/// menulis di luar folder aplikasi.
pub fn cert_paths_checked(layout: &Layout, name: &str) -> Result<(PathBuf, PathBuf)> {
    let name = vhost::validate_name(name)?;
    Ok(cert_paths(layout, &name))
}

pub fn has_cert(layout: &Layout, name: &str) -> bool {
    let Ok((cert, key)) = cert_paths_checked(layout, name) else {
        return false;
    };
    // B-29: berkas yang ada belum tentu sertifikat. Berkas 0 byte (hasil
    // penulisan yang gagal) dulu dilaporkan sebagai "ada", sehingga pengguna
    // mengira HTTPS-nya jalan padahal tidak.
    let (Ok(cert_pem), Ok(key_pem)) = (
        std::fs::read_to_string(&cert),
        std::fs::read_to_string(&key),
    ) else {
        return false;
    };
    if !pem_utuh(&cert_pem, "CERTIFICATE") || !pem_utuh(&key_pem, "PRIVATE KEY") {
        return false;
    }
    // Sertifikat dan kunci yang tertukar (mis. sertifikat situs lain) juga
    // bukan sertifikat yang bisa dipakai.
    pasangan_cocok(&cert_pem, &key_pem).unwrap_or(true)
}

/// Sertifikat yang bisa dipakai: ada, utuh, dan belum kedaluwarsa.
///
/// Sertifikat kedaluwarsa dulu dianggap ada, jadi vhost tetap menyalakan
/// SSLEngine dan browser menolak koneksinya tanpa penjelasan dari Larasan.
/// Sekarang sertifikat seperti itu tidak dipakai untuk HTTPS; situsnya turun ke
/// HTTP dan pengguna diberi tahu tanggal kedaluwarsanya.
pub fn cert_aktif(layout: &Layout, name: &str) -> bool {
    if !has_cert(layout, name) {
        return false;
    }
    match cert_expiry(layout, name) {
        Some(kedaluwarsa) => kedaluwarsa > detik_sekarang(),
        // Tanggalnya tidak terbaca: berkas sah dengan format yang tidak dikenal
        // tidak boleh dianggap kedaluwarsa.
        None => true,
    }
}

/// Apakah sertifikat situs ada tetapi sudah lewat tanggal kedaluwarsanya.
pub fn cert_kedaluwarsa(layout: &Layout, name: &str) -> bool {
    if !has_cert(layout, name) {
        return false;
    }
    matches!(cert_expiry(layout, name), Some(kedaluwarsa) if kedaluwarsa <= detik_sekarang())
}

/// Tanggal kedaluwarsa sertifikat situs, sebagai `YYYY-MM-DD` UTC.
pub fn cert_expiry_date(layout: &Layout, name: &str) -> Option<String> {
    let detik = cert_expiry(layout, name)?;
    let hari = detik.div_euclid(86_400);
    let (tahun, bulan, tanggal) = civil_dari_hari(hari);
    Some(format!("{tahun:04}-{bulan:02}-{tanggal:02}"))
}

/// Detik Unix kedaluwarsa sertifikat (`notAfter`), atau `None` kalau tidak
/// terbaca.
pub fn cert_expiry(layout: &Layout, name: &str) -> Option<i64> {
    let (cert, _) = cert_paths_checked(layout, name).ok()?;
    let teks = std::fs::read_to_string(cert).ok()?;
    let der = der_pem(&teks, "CERTIFICATE")?;
    expiry_dari_der(&der)
}

fn detik_sekarang() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|delta| delta.as_secs() as i64)
        .unwrap_or(0)
}

/// Satu elemen DER: isi dan sisa data sesudahnya.
fn tlv(data: &[u8], tag: u8) -> Option<(&[u8], &[u8])> {
    if data.first().copied()? != tag {
        return None;
    }
    let pertama = *data.get(1)? as usize;
    let (panjang, awal) = if pertama < 0x80 {
        (pertama, 2)
    } else {
        let jumlah = pertama & 0x7f;
        if jumlah == 0 || jumlah > 4 {
            return None;
        }
        let mut nilai = 0usize;
        for i in 0..jumlah {
            nilai = (nilai << 8) | *data.get(2 + i)? as usize;
        }
        (nilai, 2 + jumlah)
    };
    let akhir = awal.checked_add(panjang)?;
    if akhir > data.len() {
        return None;
    }
    Some((&data[awal..akhir], &data[akhir..]))
}

/// `notAfter` dari DER sebuah sertifikat X.509.
///
/// Yang dibaca hanya jalan menuju medan `validity`: Certificate, TBSCertificate,
/// version (opsional), serialNumber, signature, issuer, lalu validity. Tidak
/// ada pustaka kriptografi di proyek ini, dan untuk tanggal tidak perlu tanda
/// tangan diperiksa.
fn expiry_dari_der(der: &[u8]) -> Option<i64> {
    let (cert, _) = tlv(der, 0x30)?;
    let (tbs, _) = tlv(cert, 0x30)?;
    let mut sisa = tbs;
    if let Some((_, setelah_versi)) = tlv(sisa, 0xa0) {
        sisa = setelah_versi;
    }
    let (_, setelah_seri) = tlv(sisa, 0x02)?;
    let (_, setelah_alg) = tlv(setelah_seri, 0x30)?;
    let (_, setelah_issuer) = tlv(setelah_alg, 0x30)?;
    let (validity, _) = tlv(setelah_issuer, 0x30)?;
    let (_, setelah_mulai) = waktu(validity)?;
    let (kedaluwarsa, _) = waktu(setelah_mulai)?;
    Some(kedaluwarsa)
}

/// Satu medan `Time` (UTCTime atau GeneralizedTime) menjadi detik Unix.
fn waktu(data: &[u8]) -> Option<(i64, &[u8])> {
    let (isi, sisa) = match data.first().copied()? {
        0x17 => tlv(data, 0x17)?,
        0x18 => tlv(data, 0x18)?,
        _ => return None,
    };
    let teks = std::str::from_utf8(isi).ok()?;
    let angka: String = teks.chars().take_while(|c| c.is_ascii_digit()).collect();
    let (tahun, posisi) = if angka.len() >= 14 {
        (angka.get(0..4)?.parse::<i64>().ok()?, 4)
    } else {
        let dua = angka.get(0..2)?.parse::<i64>().ok()?;
        // UTCTime dua digit: 50-99 adalah 1950-1999, 00-49 adalah 2000-2049.
        (if dua >= 50 { 1900 + dua } else { 2000 + dua }, 2)
    };
    let bulan: i64 = angka.get(posisi..posisi + 2)?.parse().ok()?;
    let tanggal: i64 = angka.get(posisi + 2..posisi + 4)?.parse().ok()?;
    let jam: i64 = angka.get(posisi + 4..posisi + 6)?.parse().ok()?;
    let menit: i64 = angka.get(posisi + 6..posisi + 8)?.parse().ok()?;
    let detik: i64 = angka.get(posisi + 8..posisi + 10)?.parse().ok()?;
    if !(1..=12).contains(&bulan) || !(1..=31).contains(&tanggal) || jam > 23 || menit > 59 {
        return None;
    }
    let hari = hari_sejak_epoch(tahun, bulan, tanggal);
    Some((hari * 86_400 + jam * 3600 + menit * 60 + detik, sisa))
}

/// Jumlah hari sejak 1970-01-01 untuk tanggal kalender Gregorian.
fn hari_sejak_epoch(tahun: i64, bulan: i64, tanggal: i64) -> i64 {
    let tahun = if bulan <= 2 { tahun - 1 } else { tahun };
    let era = if tahun >= 0 { tahun } else { tahun - 399 } / 400;
    let tahun_di_era = tahun - era * 400;
    let bulan_geser = if bulan > 2 { bulan - 3 } else { bulan + 9 };
    let hari_di_tahun = (153 * bulan_geser + 2) / 5 + tanggal - 1;
    let hari_di_era = tahun_di_era * 365 + tahun_di_era / 4 - tahun_di_era / 100 + hari_di_tahun;
    era * 146_097 + hari_di_era - 719_468
}

/// Kebalikan [`hari_sejak_epoch`].
fn civil_dari_hari(hari: i64) -> (i64, i64, i64) {
    let z = hari + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let hari_di_era = z - era * 146_097;
    let tahun_di_era =
        (hari_di_era - hari_di_era / 1460 + hari_di_era / 36_524 - hari_di_era / 146_096) / 365;
    let tahun = tahun_di_era + era * 400;
    let hari_di_tahun = hari_di_era - (365 * tahun_di_era + tahun_di_era / 4 - tahun_di_era / 100);
    let bulan_geser = (5 * hari_di_tahun + 2) / 153;
    let tanggal = hari_di_tahun - (153 * bulan_geser + 2) / 5 + 1;
    let bulan = if bulan_geser < 10 {
        bulan_geser + 3
    } else {
        bulan_geser - 9
    };
    (if bulan <= 2 { tahun + 1 } else { tahun }, bulan, tanggal)
}

/// Apakah teks ini memuat satu blok PEM utuh dengan isi yang tidak kosong.
fn pem_utuh(teks: &str, label: &str) -> bool {
    der_pem(teks, label)
        .map(|der| !der.is_empty())
        .unwrap_or(false)
}

/// Isi DER dari satu blok PEM, atau `None` kalau bloknya tidak utuh.
fn der_pem(teks: &str, label: &str) -> Option<Vec<u8>> {
    let awal = format!("-----BEGIN {label}-----");
    let akhir = format!("-----END {label}-----");
    let mulai = teks.find(&awal)? + awal.len();
    let selesai = teks[mulai..].find(&akhir)? + mulai;
    let badan: String = teks[mulai..selesai]
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    dekode_base64(&badan)
}

/// Base64 standar tanpa ketergantungan pustaka luar.
fn dekode_base64(teks: &str) -> Option<Vec<u8>> {
    let mut hasil = Vec::with_capacity(teks.len() * 3 / 4);
    let mut buf: u32 = 0;
    let mut bit: u32 = 0;
    for c in teks.bytes() {
        let nilai = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            _ => return None,
        } as u32;
        buf = (buf << 6) | nilai;
        bit += 6;
        if bit >= 8 {
            bit -= 8;
            hasil.push((buf >> bit) as u8);
            buf &= (1u32 << bit) - 1;
        }
    }
    if hasil.is_empty() {
        return None;
    }
    Some(hasil)
}

/// Apakah sertifikat dan kunci ini satu pasangan.
///
/// Kunci publik ada di dalam kedua berkas DER: modulus untuk RSA, titik EC
/// untuk ECDSA (mkcert menulis kunci EC lengkap dengan titik publiknya). Jadi
/// pasangan yang cocok berbagi potongan panjang, dan pasangan yang tertukar
/// tidak. `None` kalau salah satu berkas tidak bisa dibaca, supaya berkas sah
/// dengan format yang tidak dikenal tidak pernah dilaporkan hilang.
fn pasangan_cocok(cert_pem: &str, key_pem: &str) -> Option<bool> {
    const JENDELA: usize = 24;
    let cert = der_pem(cert_pem, "CERTIFICATE")?;
    let kunci = der_pem(key_pem, "PRIVATE KEY")
        .or_else(|| der_pem(key_pem, "RSA PRIVATE KEY"))
        .or_else(|| der_pem(key_pem, "EC PRIVATE KEY"))?;
    if cert.len() < JENDELA || kunci.len() < JENDELA {
        return Some(false);
    }
    let potongan_cert: Vec<&[u8]> = cert.windows(JENDELA).collect();
    Some(
        kunci
            .windows(JENDELA)
            .any(|jendela| potongan_cert.contains(&jendela)),
    )
}

/// Rencana perintah mkcert untuk satu domain. `-install` dipanggil sekali
/// supaya CA lokal dipercaya sistem; setelah itu sertifikat per domain.
pub fn plan(layout: &Layout, mkcert_exe: &Path, tld: &str, name: &str) -> Result<CertPlan> {
    let name = vhost::validate_name(name)?;
    if !mkcert_exe.exists() {
        return Err(Error::process(format!(
            "mkcert is not installed ({} is missing). Install it from Tools > Components... first",
            mkcert_exe.display()
        )));
    }
    let (cert, key) = cert_paths(layout, &name);
    std::fs::create_dir_all(layout.cert_dir()).map_err(|e| Error::io(layout.cert_dir(), e))?;

    let host = format!("{name}.{tld}");
    let wildcard = format!("*.{name}.{tld}");
    let mkcert = mkcert_exe.to_string_lossy().to_string();
    let commands = vec![
        vec![mkcert.clone(), "-install".to_string()],
        vec![
            mkcert,
            format!("-cert-file={}", cert.to_string_lossy()),
            format!("-key-file={}", key.to_string_lossy()),
            host.clone(),
            format!("www.{host}"),
            wildcard,
        ],
    ];

    Ok(CertPlan {
        cert,
        key,
        commands,
        notes: vec![
            "mkcert -install adds a local CA to the Windows trust store, so browsers will trust this certificate."
                .to_string(),
            "The certificate is only valid on this machine.".to_string(),
        ],
    })
}

/// Menjaga berkas hasil mkcert supaya hanya pemilik yang bisa membacanya.
///
/// mkcert menulis kunci privat dengan izin bawaan sistem (644 di POSIX), jadi
/// pengguna lain di mesin yang sama bisa membacanya. Kunci itu setara sandi
/// untuk semua sertifikat Larasan, jadi izinnya disamakan dengan berkas
/// rahasia lain: 600 untuk berkas, 700 untuk foldernya.
pub fn amankan_berkas(plan: &CertPlan) -> Result<()> {
    let folder = plan
        .key
        .parent()
        .ok_or_else(|| Error::config("certificate file has no folder".to_string()))?;
    crate::secret::restrict_acl_folder(folder)?;
    for path in [&plan.key, &plan.cert] {
        if path.exists() {
            crate::secret::restrict_acl(path).map_err(|err| {
                Error::process(format!(
                    "the certificate file {} could not be restricted to this user: {err}",
                    path.display()
                ))
            })?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mkcert_belum_terpasang_ditolak() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        let result = plan(&layout, &dir.path().join("mkcert.exe"), "test", "blog");
        assert!(matches!(result, Err(Error::Process(_))));
    }

    #[test]
    fn rencana_berisi_install_dan_sertifikat() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        let mkcert = dir.path().join("mkcert.exe");
        std::fs::write(&mkcert, "binari palsu").expect("tulis");

        let plan = plan(&layout, &mkcert, "test", "blog").expect("plan");
        assert_eq!(plan.commands.len(), 2);
        assert!(plan.commands[0].contains(&"-install".to_string()));
        assert!(plan.commands[1].iter().any(|arg| arg == "blog.test"));
        assert!(plan.cert.ends_with("blog.pem"));
        assert!(!has_cert(&layout, "blog"));
    }
}

#[cfg(test)]
mod temuan_review {
    use super::*;

    #[test]
    fn nama_situs_tidak_valid_ditolak_sebelum_menyusun_path() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        let mkcert = dir.path().join("mkcert.exe");
        std::fs::write(&mkcert, "x").expect("tulis");
        for bad in ["../../x", "..", "a/b", "a\\b", "", "blog!", "blog.test"] {
            assert!(
                plan(&layout, &mkcert, "test", bad).is_err(),
                "nama {bad:?} harus ditolak"
            );
            assert!(cert_paths_checked(&layout, bad).is_err(), "path {bad:?}");
            assert!(!has_cert(&layout, bad), "has_cert {bad:?}");
        }
    }

    #[test]
    fn nama_situs_valid_dinormalkan() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        let mkcert = dir.path().join("mkcert.exe");
        std::fs::write(&mkcert, "x").expect("tulis");
        let cert = plan(&layout, &mkcert, "test", " Blog ").expect("plan");
        assert!(
            cert.cert.ends_with("blog.pem"),
            "dapat {}",
            cert.cert.display()
        );
    }

    #[test]
    fn nama_tidak_valid_tidak_menulis_di_luar_cert_dir() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        let mkcert = dir.path().join("mkcert.exe");
        std::fs::write(&mkcert, "x").expect("tulis");
        assert!(plan(&layout, &mkcert, "test", "../../x").is_err());
        assert!(!dir.path().join("etc").join("x.pem").exists());
        assert!(!dir.path().join("x.pem").exists());
    }

    /// Base64 untuk membuat berkas PEM palsu di tes.
    fn ke_base64(data: &[u8]) -> String {
        const TABEL: &[u8; 64] =
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut hasil = String::new();
        for potong in data.chunks(3) {
            let b = [
                potong[0],
                *potong.get(1).unwrap_or(&0),
                *potong.get(2).unwrap_or(&0),
            ];
            let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
            hasil.push(TABEL[(n >> 18) as usize & 63] as char);
            hasil.push(TABEL[(n >> 12) as usize & 63] as char);
            hasil.push(if potong.len() > 1 {
                TABEL[(n >> 6) as usize & 63] as char
            } else {
                '='
            });
            hasil.push(if potong.len() > 2 {
                TABEL[n as usize & 63] as char
            } else {
                '='
            });
        }
        hasil
    }

    fn pem(label: &str, data: &[u8]) -> String {
        format!(
            "-----BEGIN {label}-----\n{}\n-----END {label}-----\n",
            ke_base64(data)
        )
    }

    /// B-29: berkas yang ada belum tentu sertifikat. 0 byte dan pasangan yang
    /// tidak cocok bukan sertifikat yang bisa dipakai.
    #[test]
    fn b29_sertifikat_kosong_atau_tidak_cocok_bukan_sertifikat() {
        let dir = crate::testutil::tempdir_aman();
        let root = dir.path().join("app");
        let home = dir.path().join("AppData/Larasan");
        let www = dir.path().join("Documents/Larasan/www");
        let layout = crate::paths::Layout::with_home(&root, &home, &www);
        let (cert, key) = cert_paths_checked(&layout, "blog").expect("jalur sertifikat");
        std::fs::create_dir_all(cert.parent().expect("folder")).expect("folder");
        // Berkas 0 byte: ada, tetapi bukan sertifikat.
        std::fs::write(&cert, "").expect("cert");
        std::fs::write(&key, "").expect("key");
        assert!(!has_cert(&layout, "blog"), "berkas 0 byte bukan sertifikat");
        // PEM utuh tetapi sertifikat dan kuncinya bukan pasangan.
        std::fs::write(&cert, pem("CERTIFICATE", &[7u8; 96])).expect("cert");
        std::fs::write(&key, pem("PRIVATE KEY", &[9u8; 96])).expect("key");
        assert!(!has_cert(&layout, "blog"), "pasangan tidak cocok");
        // Pasangan yang cocok: kunci publiknya sama.
        std::fs::write(&key, pem("PRIVATE KEY", &[7u8; 96])).expect("key");
        assert!(
            has_cert(&layout, "blog"),
            "pasangan cocok harus dianggap ada"
        );
    }

    /// Kunci yang tidak bisa dibaca tidak boleh membuat sertifikat sah
    /// dilaporkan hilang.
    #[test]
    fn b29_berkas_tak_terbaca_tidak_menghapus_sertifikat_sah() {
        assert!(!pem_utuh("", "CERTIFICATE"));
        assert!(!pem_utuh(
            "-----BEGIN CERTIFICATE-----\n\n-----END CERTIFICATE-----\n",
            "CERTIFICATE"
        ));
        assert!(pasangan_cocok("bukan pem", "bukan pem").is_none());
    }

    /// Kunci privat hasil mkcert tidak boleh terbaca pengguna lain: berkas 600,
    /// folder 700.
    #[cfg(unix)]
    #[test]
    fn amankan_berkas_mengecilkan_izin_kunci_dan_sertifikat() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().expect("tempdir");
        let folder = dir.path().join("certs");
        std::fs::create_dir_all(&folder).expect("folder");
        let key = folder.join("toko.key.pem");
        let cert = folder.join("toko.crt.pem");
        std::fs::write(&key, "KEY").expect("kunci");
        std::fs::write(&cert, "CERT").expect("sertifikat");
        for path in [&key, &cert] {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o644)).expect("chmod");
        }
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o755)).expect("chmod");

        let plan = CertPlan {
            cert: cert.clone(),
            key: key.clone(),
            commands: Vec::new(),
            notes: Vec::new(),
        };
        amankan_berkas(&plan).expect("amankan");

        for path in [&key, &cert] {
            let mode = std::fs::metadata(path)
                .expect("metadata")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600, "{} harus 600, bukan {mode:o}", path.display());
        }
        let mode_folder = std::fs::metadata(&folder)
            .expect("metadata")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode_folder, 0o700, "folder sertifikat harus 700");
    }
}

/// Sertifikat X.509 tiruan untuk uji: strukturnya cukup untuk membaca
/// `validity`, dan kunci publik tiruannya sama di sertifikat dan kunci privat
/// supaya `has_cert` menerima pasangan itu.
#[cfg(test)]
pub(crate) mod uji_kedaluwarsa {
    use super::*;

    fn der(tag: u8, isi: &[u8]) -> Vec<u8> {
        let mut out = vec![tag];
        let n = isi.len();
        if n < 0x80 {
            out.push(n as u8);
        } else if n < 0x100 {
            out.push(0x81);
            out.push(n as u8);
        } else {
            out.push(0x82);
            out.push((n >> 8) as u8);
            out.push((n & 0xff) as u8);
        }
        out.extend_from_slice(isi);
        out
    }

    fn waktu(teks: &str) -> Vec<u8> {
        der(0x17, teks.as_bytes())
    }

    fn sertifikat(not_after: &str) -> Vec<u8> {
        let validity = der(0x30, &[waktu("200101000000Z"), waktu(not_after)].concat());
        let serial = der(0x02, &[0x01, 0x02, 0x03]);
        let alg = der(0x30, &[]);
        let issuer = der(0x30, &[]);
        let kunci_publik = der(0x04, &[0xAAu8; 32]);
        let tbs = der(
            0x30,
            &[serial, alg.clone(), issuer, validity, kunci_publik].concat(),
        );
        der(0x30, &[tbs, alg].concat())
    }

    fn b64(data: &[u8]) -> String {
        const ABJAD: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        for potong in data.chunks(3) {
            let b = [
                potong[0],
                potong.get(1).copied().unwrap_or(0),
                potong.get(2).copied().unwrap_or(0),
            ];
            let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
            out.push(ABJAD[(n >> 18) as usize & 63] as char);
            out.push(ABJAD[(n >> 12) as usize & 63] as char);
            out.push(if potong.len() > 1 {
                ABJAD[(n >> 6) as usize & 63] as char
            } else {
                '='
            });
            out.push(if potong.len() > 2 {
                ABJAD[n as usize & 63] as char
            } else {
                '='
            });
        }
        out
    }

    fn pasang(layout: &Layout, name: &str, not_after: &str) {
        let (cert_path, key_path) = cert_paths(layout, name);
        std::fs::create_dir_all(layout.cert_dir()).expect("folder sertifikat");
        let cert = sertifikat(not_after);
        let kunci = der(
            0x30,
            &[der(0x02, &[0x01]), der(0x04, &[0xAAu8; 32])].concat(),
        );
        std::fs::write(
            &cert_path,
            format!(
                "-----BEGIN CERTIFICATE-----\n{}\n-----END CERTIFICATE-----\n",
                b64(&cert)
            ),
        )
        .expect("cert");
        std::fs::write(
            &key_path,
            format!(
                "-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----\n",
                b64(&kunci)
            ),
        )
        .expect("key");
    }

    /// PEM sertifikat dan kunci tiruan dengan `notAfter` tertentu, untuk uji di
    /// crate ini. Bukan sertifikat sungguhan: hanya strukturnya yang dipakai.
    pub(crate) fn sertifikat_uji(not_after: &str) -> (String, String) {
        let cert = sertifikat(not_after);
        let kunci = der(
            0x30,
            &[der(0x02, &[0x01]), der(0x04, &[0xAAu8; 32])].concat(),
        );
        (
            format!(
                "-----BEGIN CERTIFICATE-----\n{}\n-----END CERTIFICATE-----\n",
                b64(&cert)
            ),
            format!(
                "-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----\n",
                b64(&kunci)
            ),
        )
    }

    fn layout_uji() -> (tempfile::TempDir, Layout) {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::with_home(
            dir.path(),
            dir.path().join("home"),
            dir.path().join("home/www"),
        );
        (dir, layout)
    }

    /// Sertifikat kedaluwarsa bukan sertifikat yang bisa dipakai untuk HTTPS,
    /// dan tanggalnya terbaca supaya bisa disebut ke pengguna.
    #[test]
    fn sertifikat_kedaluwarsa_tidak_aktif_dan_tanggalnya_terbaca() {
        let (_dir, layout) = layout_uji();
        pasang(&layout, "blog", "200101000000Z");
        assert!(has_cert(&layout, "blog"), "prasyarat: berkasnya utuh");
        assert!(
            cert_kedaluwarsa(&layout, "blog"),
            "sertifikat 2020 harus terbaca kedaluwarsa"
        );
        assert!(
            !cert_aktif(&layout, "blog"),
            "tidak boleh dipakai untuk HTTPS"
        );
        assert_eq!(
            cert_expiry_date(&layout, "blog").as_deref(),
            Some("2020-01-01")
        );
    }

    /// Sertifikat yang masih berlaku tetap dipakai.
    #[test]
    fn sertifikat_masih_berlaku_tetap_aktif() {
        let (_dir, layout) = layout_uji();
        // UTCTime dua digit: 49 berarti 2049, masih jauh di depan.
        pasang(&layout, "blog", "490101000000Z");
        assert!(has_cert(&layout, "blog"));
        assert!(!cert_kedaluwarsa(&layout, "blog"));
        assert!(cert_aktif(&layout, "blog"));
        assert_eq!(
            cert_expiry_date(&layout, "blog").as_deref(),
            Some("2049-01-01")
        );
    }

    /// Sertifikat yang tanggalnya tidak terbaca tidak dianggap kedaluwarsa:
    /// berkas sah dengan format lain tidak boleh mematikan HTTPS diam-diam.
    #[test]
    fn sertifikat_tanpa_tanggal_tetap_dianggap_aktif() {
        let (_dir, layout) = layout_uji();
        let (cert_path, key_path) = cert_paths(&layout, "blog");
        std::fs::create_dir_all(layout.cert_dir()).expect("folder");
        let badan = "BwcH".repeat(32);
        std::fs::write(
            &cert_path,
            format!("-----BEGIN CERTIFICATE-----\n{badan}\n-----END CERTIFICATE-----\n"),
        )
        .expect("cert");
        std::fs::write(
            &key_path,
            format!("-----BEGIN PRIVATE KEY-----\n{badan}\n-----END PRIVATE KEY-----\n"),
        )
        .expect("key");
        assert!(has_cert(&layout, "blog"));
        assert!(!cert_kedaluwarsa(&layout, "blog"));
        assert!(cert_aktif(&layout, "blog"));
    }
}
