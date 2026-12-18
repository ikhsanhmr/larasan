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

fn cert_paths(layout: &Layout, name: &str) -> (PathBuf, PathBuf) {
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
    cert.exists() && key.exists()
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
}
