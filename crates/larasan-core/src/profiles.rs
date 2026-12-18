//! Profil multi-stack: kumpulan service yang dinyalakan bersama.

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Profile {
    pub name: String,
    pub description: String,
    /// ID service yang dinyalakan, urut sesuai kebutuhan start.
    pub services: Vec<String>,
}

impl Profile {
    pub fn new(
        name: impl Into<String>,
        description: impl Into<String>,
        services: Vec<String>,
    ) -> Self {
        Self {
            name: name.into(),
            description: description.into(),
            services,
        }
    }
}

/// Profil bawaan. Service yang not installed akan dilaporkan sebagai
/// "dilewati" saat profil dijalankan, bukan dianggap berhasil.
pub fn default_profiles() -> Vec<Profile> {
    vec![
        Profile::new(
            "Web klasik",
            "Apache, PHP, MySQL",
            vec!["apache".into(), "php".into(), "mysql".into()],
        ),
        Profile::new(
            "Web modern",
            "Nginx, PHP, PostgreSQL",
            vec!["nginx".into(), "php".into(), "postgres".into()],
        ),
        Profile::new(
            "Node",
            "Nginx sebagai proxy, Node.js, PostgreSQL",
            vec!["nginx".into(), "node".into(), "postgres".into()],
        ),
        Profile::new(
            "Python",
            "Nginx sebagai proxy, Python, PostgreSQL",
            vec!["nginx".into(), "python".into(), "postgres".into()],
        ),
        Profile::new("Minimal", "MySQL saja", vec!["mysql".into()]),
    ]
}

pub fn validate_profile(profile: &Profile) -> Result<()> {
    if profile.name.trim().is_empty() {
        return Err(Error::config("profile name must not be empty"));
    }
    if profile.services.is_empty() {
        return Err(Error::config(format!(
            "profile '{}' has no services",
            profile.name
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profil_bawaan_valid() {
        for profile in default_profiles() {
            validate_profile(&profile).expect("profil bawaan harus valid");
        }
    }

    #[test]
    fn profil_kosong_ditolak() {
        let profile = Profile::new("Kosong", "", vec![]);
        assert!(validate_profile(&profile).is_err());
    }

    #[test]
    fn profil_bisa_disimpan_sebagai_json() {
        let profile = Profile::new("Web klasik", "Apache, PHP, MySQL", vec!["apache".into()]);
        let text = serde_json::to_string(&profile).expect("serialize");
        let back: Profile = serde_json::from_str(&text).expect("deserialize");
        assert_eq!(profile, back);
    }
}
