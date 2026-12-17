//! Sertifikat lokal dengan mkcert.
//!
//! mkcert membuat CA lokal sendiri dan memasangnya ke trust store sistem.
//! Larasan hanya menyimpan sertifikat di `etc/certs/` dan tidak pernah
//! mengirim apa pun ke luar mesin.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::paths::Layout;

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

pub fn has_cert(layout: &Layout, name: &str) -> bool {
    let (cert, key) = cert_paths(layout, name);
    cert.exists() && key.exists()
}

/// Rencana perintah mkcert untuk satu domain. `-install` dipanggil sekali
/// supaya CA lokal dipercaya sistem; setelah itu sertifikat per domain.
pub fn plan(layout: &Layout, mkcert_exe: &Path, tld: &str, name: &str) -> Result<CertPlan> {
    if !mkcert_exe.exists() {
        return Err(Error::process(format!(
            "mkcert is not installed ({} is missing). Install it with Quick Add first",
            mkcert_exe.display()
        )));
    }
    let (cert, key) = cert_paths(layout, name);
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
        assert!(plan.commands[1]
            .iter()
            .any(|arg| arg == "blog.test"));
        assert!(plan.cert.ends_with("blog.pem"));
        assert!(!has_cert(&layout, "blog"));
    }
}
