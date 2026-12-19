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
            "mkcert is not installed ({} is missing). Install it with Quick Add first",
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
