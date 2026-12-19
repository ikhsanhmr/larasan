//! Pencopotan: apa yang Larasan tinggalkan di mesin, dan apa yang boleh
//! dibersihkan saat aplikasi dicopot.
//!
//! Uninstaller NSIS tidak bisa dijalankan di mesin Linux, jadi seluruh aturan
//! di sini hidup di crate ini dan diuji di sini. Uninstaller hanya memanggil
//! aplikasi dengan satu argumen (`--cabut-ca`, `--copot-hosts`, `--hapus-data`)
//! lalu membaca kode keluarnya. Dengan begitu keputusan yang berbahaya
//! (mencabut CA milik salinan lain, menghapus folder pengguna) tidak pernah
//! ditulis sebagai skrip yang tidak bisa dites.
//!
//! Aturan pencabutan CA lokal mkcert, dari antrean main:
//!
//! 1. Hanya CA yang dipasang Larasan sendiri. Penandanya ditulis ke state saat
//!    `mkcert -install` berhasil, jadi CA yang dipasang pengguna dengan mkcert
//!    miliknya tidak pernah dicabut.
//! 2. Tidak dicabut kalau masih ada salinan Larasan lain di mesin: CA itu
//!    dipakai bersama, dan mencabutnya mematikan HTTPS semua salinan. CAROOT
//!    juga tidak dihapus dalam keadaan itu.
//! 3. Kegagalan pencabutan tidak menggagalkan pencopotan. Kegagalan dicatat,
//!    dan pengguna diberi satu kalimat berisi cara mencabutnya sendiri.

use std::path::{Path, PathBuf};

use crate::state::PenandaCa;
use crate::{platform, Error, Result};

/// Folder CAROOT bawaan mkcert: `%LOCALAPPDATA%\mkcert`.
///
/// mkcert memakai `CAROOT` kalau disetel, dan folder ini kalau tidak. Larasan
/// menjalankan mkcert tanpa menyetel `CAROOT`, jadi nilai yang dicatat saat
/// pemasangan adalah nilai yang benar-benar dipakai mkcert.
pub fn caroot_bawaan() -> Option<PathBuf> {
    if let Some(env) = std::env::var_os("CAROOT") {
        if !env.is_empty() {
            return Some(PathBuf::from(env));
        }
    }
    let local = std::env::var_os("LOCALAPPDATA")?;
    Some(PathBuf::from(local).join("mkcert"))
}

/// Apa yang harus dilakukan pada CA lokal mkcert saat pencopotan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Keputusan {
    /// Larasan tidak pernah memasang CA di mesin ini.
    TanpaPenanda,
    /// Masih ada salinan Larasan lain. CA dipakai bersama, jadi tidak disentuh.
    SalinanLain(PathBuf),
    /// Folder CAROOT yang dicatat sudah tidak ada.
    CarootHilang(PathBuf),
    /// Program mkcert sudah tidak ada, jadi CA tidak bisa dicabut dari sini.
    TanpaProgram(PathBuf),
    /// CA dicabut dengan `mkcert -uninstall` dan CAROOT dibersihkan.
    Cabut { program: PathBuf, caroot: PathBuf },
}

/// Memutuskan nasib CA tanpa menjalankan apa pun.
///
/// Urutannya disengaja: penanda lebih dulu (tanpa penanda tidak ada hak
/// menyentuh apa pun), lalu salinan lain, baru keberadaan berkasnya.
pub fn putuskan(
    penanda: Option<&PenandaCa>,
    mkcert: Option<&Path>,
    salinan_lain: &[PathBuf],
) -> Keputusan {
    let Some(penanda) = penanda else {
        return Keputusan::TanpaPenanda;
    };
    if let Some(folder) = salinan_lain.first() {
        return Keputusan::SalinanLain(folder.clone());
    }
    if !penanda.caroot.is_dir() {
        return Keputusan::CarootHilang(penanda.caroot.clone());
    }
    let Some(program) = mkcert else {
        return Keputusan::TanpaProgram(penanda.caroot.clone());
    };
    Keputusan::Cabut {
        program: program.to_path_buf(),
        caroot: penanda.caroot.clone(),
    }
}

/// Hasil satu kali pencabutan. Semua teksnya siap ditulis ke log atau
/// ditampilkan; tidak ada yang berupa kode galat mentah.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HasilCabut {
    /// Tidak ada yang gagal. `false` berarti CA mungkin masih dipercaya sistem.
    pub berhasil: bool,
    pub catatan: Vec<String>,
    /// Satu kalimat berisi cara mencabut sendiri, hanya kalau pencabutan gagal.
    pub manual: Option<String>,
    /// CA sengaja tidak dicabut karena salinan Larasan lain memakainya.
    pub dilewati: bool,
}

impl HasilCabut {
    fn tanpa_gagal(catatan: Vec<String>) -> Self {
        Self {
            berhasil: true,
            catatan,
            manual: None,
            dilewati: false,
        }
    }

    fn gagal(catatan: Vec<String>, caroot: Option<&Path>) -> Self {
        let mut catatan = catatan;
        let manual = caroot.map(kalimat_manual);
        if let Some(kalimat) = &manual {
            catatan.push(kalimat.clone());
        }
        Self {
            berhasil: false,
            catatan,
            manual,
            dilewati: false,
        }
    }
}

/// Satu kalimat berisi cara mencabut CA sendiri, untuk keadaan ketika Larasan
/// tidak bisa melakukannya. Sengaja tidak menyebut berkas mkcert: pada saat
/// kalimat ini dibaca, folder pemasangan sudah dihapus.
pub fn kalimat_manual(caroot: &Path) -> String {
    format!(
        "The local certificate authority that Larasan installed is still trusted by Windows: to remove it yourself, open certmgr.msc, open Trusted Root Certification Authorities > Certificates, and delete the mkcert entry (its files were in {})",
        caroot.display()
    )
}

/// Perintah yang dijalankan untuk mencabut CA. Dipisah sebagai trait supaya
/// tes bisa memeriksa perintah yang benar tanpa memasang mkcert.
pub trait Penjalan {
    fn jalankan(&self, program: &Path, args: &[&str], caroot: &Path) -> Result<()>;
}

/// Penjalan sungguhan: `mkcert -uninstall` dengan `CAROOT` disetel ke folder
/// yang dicatat saat pemasangan, supaya yang dicabut benar-benar CA Larasan
/// dan bukan CA lain di folder lain.
pub struct PenjalanSistem;

impl Penjalan for PenjalanSistem {
    fn jalankan(&self, program: &Path, args: &[&str], caroot: &Path) -> Result<()> {
        let mut command = std::process::Command::new(program);
        command
            .args(args)
            .env("CAROOT", caroot)
            .stdin(std::process::Stdio::null());
        platform::hide_console(&mut command);
        let output = command.output().map_err(|err| {
            Error::process(format!("{} could not be started: {err}", program.display()))
        })?;
        if !output.status.success() {
            return Err(Error::process(format!(
                "{} {} exited with {}: {}",
                program.display(),
                args.join(" "),
                output.status,
                String::from_utf8_lossy(&output.stderr).trim()
            )));
        }
        Ok(())
    }
}

/// Menjalankan keputusan di atas. Tidak pernah mengembalikan galat: pencopotan
/// tidak boleh gagal karena CA.
pub fn cabut(
    penanda: Option<&PenandaCa>,
    mkcert: Option<&Path>,
    salinan_lain: &[PathBuf],
    penjalan: &dyn Penjalan,
) -> HasilCabut {
    match putuskan(penanda, mkcert, salinan_lain) {
        Keputusan::TanpaPenanda => HasilCabut::tanpa_gagal(vec![
            "no local certificate authority was installed by Larasan on this machine, so none was revoked"
                .to_string(),
        ]),
        Keputusan::SalinanLain(folder) => HasilCabut {
            berhasil: true,
            catatan: vec![format!(
                "the local certificate authority was left in place because another copy of Larasan is still installed ({}), and that copy uses the same authority; its files were not removed either",
                folder.display()
            )],
            manual: None,
            dilewati: true,
        },
        Keputusan::CarootHilang(caroot) => HasilCabut::gagal(
            vec![format!(
                "the local certificate authority could not be revoked: its folder {} is gone, so mkcert cannot name the certificate that is still trusted by Windows",
                caroot.display()
            )],
            Some(&caroot),
        ),
        Keputusan::TanpaProgram(caroot) => HasilCabut::gagal(
            vec![format!(
                "the local certificate authority could not be revoked: the mkcert program is no longer installed, and the certificate is still trusted by Windows (its files are in {})",
                caroot.display()
            )],
            Some(&caroot),
        ),
        Keputusan::Cabut { program, caroot } => {
            if let Err(err) = penjalan.jalankan(&program, &["-uninstall"], &caroot) {
                return HasilCabut::gagal(
                    vec![format!(
                        "the local certificate authority could not be revoked: {err}"
                    )],
                    Some(&caroot),
                );
            }
            let mut catatan = vec![format!(
                "the local certificate authority that Larasan installed was revoked with {} -uninstall (folder {})",
                program.display(),
                caroot.display()
            )];
            match hapus_caroot(&caroot) {
                Ok(true) => catatan.push(format!(
                    "the certificate authority folder {} was removed",
                    caroot.display()
                )),
                Ok(false) => {}
                Err(err) => catatan.push(format!(
                    "the certificate authority folder {} could not be removed: {err}",
                    caroot.display()
                )),
            }
            HasilCabut::tanpa_gagal(catatan)
        }
    }
}

/// Menghapus folder CAROOT, hanya kalau folder itu memang folder mkcert.
///
/// Penjaga ini yang membuat `--cabut-ca` tidak pernah menghapus folder lain
/// kalau penanda di state berisi jalur yang salah: yang dihapus hanya folder
/// yang namanya `mkcert` dan bukan akar drive.
pub fn hapus_caroot(caroot: &Path) -> Result<bool> {
    let nama = caroot
        .file_name()
        .map(|nama| nama.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    if nama != "mkcert" {
        return Ok(false);
    }
    if !caroot.is_dir() {
        return Ok(false);
    }
    match std::fs::remove_dir_all(caroot) {
        Ok(()) => Ok(true),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(err) => Err(Error::io(caroot, err)),
    }
}

/// Hasil satu kali pencopotan blok hosts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HasilHosts {
    /// Tidak ada yang gagal. `false` berarti berkas hosts masih memuat blok
    /// Larasan untuk salinan ini.
    pub berhasil: bool,
    /// Blok benar-benar dibuang dari berkas.
    pub dihapus: bool,
    pub catatan: Vec<String>,
}

/// Membuang blok hosts milik salinan ini saat pencopotan.
///
/// Hanya blok dengan identitas yang tercatat di state yang disentuh: blok itu
/// yang ditulis salinan ini. Salinan Larasan lain di mesin yang sama punya
/// identitas lain (sidik jari folder datanya), jadi bloknya tidak ikut hilang,
/// dan baris hosts milik pengguna tidak pernah disentuh. Tanpa identitas di
/// state tidak ada yang bisa diklaim sebagai milik salinan ini, jadi berkasnya
/// dibiarkan apa adanya.
///
/// Blok versi lama (tanpa identitas) juga dibiarkan: bentuk itu dipakai
/// bersama oleh semua salinan versi lama, jadi tidak ada cara tahu salinan mana
/// pemiliknya.
pub fn copot_hosts(path: &Path, identitas: Option<&str>) -> HasilHosts {
    let Some(identitas) = identitas else {
        return HasilHosts {
            berhasil: true,
            dihapus: false,
            catatan: vec![
                "no hosts block was recorded for this copy of Larasan, so the hosts file was left as it is"
                    .to_string(),
            ],
        };
    };
    match crate::hosts::hapus_blok(path, identitas) {
        Ok(true) => HasilHosts {
            berhasil: true,
            dihapus: true,
            catatan: vec![format!(
                "the hosts block written by this copy of Larasan was removed from {}",
                path.display()
            )],
        },
        Ok(false) => HasilHosts {
            berhasil: true,
            dihapus: false,
            catatan: vec![format!(
                "the hosts file {} has no block for this copy of Larasan, so nothing was removed",
                path.display()
            )],
        },
        Err(err) => HasilHosts {
            berhasil: false,
            dihapus: false,
            catatan: vec![format!(
                "the hosts block written by this copy of Larasan could not be removed from {}: {err}",
                path.display()
            )],
        },
    }
}

/// Satu baris daftar "apa yang akan dihapus" yang dibaca pengguna sebelum
/// kotak "Delete app data" dicentang.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemHapus {
    /// Kalimat yang dibaca pengguna: apa isinya, bukan nama variabel.
    pub label: String,
    pub path: PathBuf,
}

/// Daftar yang dihapus kotak "Delete app data", dihitung dari folder yang
/// benar-benar dipakai salinan ini (folder data bisa dipindah lewat home.txt).
///
/// Daftar ini yang ditampilkan lebih dulu; penghapusannya memakai daftar yang
/// sama (`hapus_data`), jadi yang dijanjikan dan yang dihapus tidak bisa
/// berbeda.
pub fn daftar_hapus_data(layout: &crate::Layout, state: &crate::State) -> Vec<ItemHapus> {
    let mut item = vec![
        ItemHapus {
            label: "Settings, data, site certificates and logs".to_string(),
            path: layout.data(),
        },
        ItemHapus {
            label: "Projects".to_string(),
            path: layout.www(),
        },
    ];
    if let Some(penanda) = &state.mkcert_ca {
        item.push(ItemHapus {
            label: "The local certificate authority that Larasan installed".to_string(),
            path: penanda.caroot.clone(),
        });
    }
    item
}

/// Hasil kotak "Delete app data".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HasilHapus {
    pub berhasil: bool,
    pub catatan: Vec<String>,
}

/// Menghapus data aplikasi seperti yang dijanjikan `daftar_hapus_data`, plus
/// sisa paket pembaruan di folder temp.
///
/// Penjaganya sengaja ketat: folder data hanya dihapus kalau namanya `Larasan`
/// atau isinya benar-benar folder data Larasan (`state.json`), folder proyek
/// hanya kalau namanya `www` di dalam folder bernama `Larasan`, dan CAROOT
/// hanya lewat `hapus_caroot` (folder bernama `mkcert`). Tanpa penjaga itu,
/// home.txt yang salah isi akan membuat pencopotan menghapus folder pengguna.
pub fn hapus_data(layout: &crate::Layout, state: &crate::State) -> HasilHapus {
    let mut catatan = Vec::new();
    let mut berhasil = true;

    let data = layout.data();
    if terlihat_seperti_data_larasan(&data) {
        match std::fs::remove_dir_all(&data) {
            Ok(()) => catatan.push(format!("removed {}", data.display())),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                catatan.push(format!("{} was already gone", data.display()))
            }
            Err(err) => {
                berhasil = false;
                catatan.push(format!("could not remove {}: {err}", data.display()));
            }
        }
    } else {
        berhasil = false;
        catatan.push(format!(
            "{} does not look like a Larasan data folder (no state.json and not named Larasan), so it was not removed",
            data.display()
        ));
    }

    let www = layout.www();
    let proyek_sah = www
        .file_name()
        .map(|nama| nama.to_string_lossy().eq_ignore_ascii_case("www"))
        .unwrap_or(false)
        && www
            .parent()
            .and_then(|induk| induk.file_name())
            .map(|nama| nama.to_string_lossy().eq_ignore_ascii_case("larasan"))
            .unwrap_or(false);
    if proyek_sah {
        match std::fs::remove_dir_all(&www) {
            Ok(()) => catatan.push(format!("removed {}", www.display())),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                catatan.push(format!("{} was already gone", www.display()))
            }
            Err(err) => {
                berhasil = false;
                catatan.push(format!("could not remove {}: {err}", www.display()));
            }
        }
        // Folder Documents\Larasan dibiarkan: pengguna bisa menyimpan berkas
        // lain di sana, dan folder kosong tidak mengganggu siapa pun.
    } else {
        catatan.push(format!(
            "{} is not a Larasan projects folder, so it was left in place",
            www.display()
        ));
    }

    if let Some(penanda) = &state.mkcert_ca {
        match hapus_caroot(&penanda.caroot) {
            Ok(true) => catatan.push(format!(
                "removed the certificate authority folder {}",
                penanda.caroot.display()
            )),
            Ok(false) => catatan.push(format!(
                "{} was already gone or is not an mkcert folder",
                penanda.caroot.display()
            )),
            Err(err) => {
                berhasil = false;
                catatan.push(format!(
                    "could not remove the certificate authority folder {}: {err}",
                    penanda.caroot.display()
                ));
            }
        }
    }

    let sisa = crate::cleanup::bersihkan_updater(&std::env::temp_dir());
    if !sisa.is_empty() {
        catatan.push(format!(
            "removed {} leftover update package(s) from {}",
            sisa.len(),
            std::env::temp_dir().display()
        ));
    }

    HasilHapus { berhasil, catatan }
}

/// Apakah folder ini benar-benar folder data Larasan.
fn terlihat_seperti_data_larasan(path: &Path) -> bool {
    if path.join("state.json").is_file() {
        return true;
    }
    path.file_name()
        .map(|nama| nama.to_string_lossy().eq_ignore_ascii_case("larasan"))
        .unwrap_or(false)
        && path.is_dir()
}

/// Mencari program mkcert di folder komponen tanpa membuka engine.
///
/// Bentuk foldernya `bin/mkcert/<versi>/mkcert-<versi>-windows-amd64.exe`
/// (nama berkasnya dari halaman rilis mkcert, jadi dicari dengan pola). Versi
/// yang dipakai adalah yang terakhir menurut urutan nama: pada pencopotan yang
/// penting adalah menemukan satu program yang bisa menjalankan `-uninstall`.
pub fn cari_mkcert(layout: &crate::Layout) -> Option<PathBuf> {
    let folder = layout.component_dir("mkcert");
    let mut calon: Vec<PathBuf> = Vec::new();
    let versi = std::fs::read_dir(&folder).ok()?;
    for entri in versi.flatten() {
        let jalur = entri.path();
        if !jalur.is_dir() {
            continue;
        }
        let isi = match std::fs::read_dir(&jalur) {
            Ok(isi) => isi,
            Err(_) => continue,
        };
        for berkas in isi.flatten() {
            let path = berkas.path();
            if !path.is_file() {
                continue;
            }
            let nama = path
                .file_name()
                .map(|nama| nama.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            if nama.starts_with("mkcert") && nama.ends_with(".exe") {
                calon.push(path);
            }
        }
    }
    calon.sort();
    calon.pop()
}

/// Folder pemasangan setiap Larasan yang terdaftar di daftar program Windows,
/// dibaca dari keluaran `reg query ... /s /v InstallLocation`.
///
/// Keluarannya berbentuk:
///
/// ```text
/// HKEY_LOCAL_MACHINE\Software\Microsoft\Windows\CurrentVersion\Uninstall\Larasan
///     InstallLocation    REG_SZ    C:\Program Files\Larasan
/// ```
///
/// Baris yang tidak berbentuk itu diabaikan. Nilai kosong juga diabaikan:
/// kunci tanpa InstallLocation tidak bisa dipakai sebagai bukti salinan lain.
pub fn folder_terpasang(keluaran: &str) -> Vec<PathBuf> {
    let mut hasil = Vec::new();
    for baris in keluaran.lines() {
        let Some(posisi) = baris.find("InstallLocation") else {
            continue;
        };
        let sesudah = &baris[posisi + "InstallLocation".len()..];
        let Some(jenis) = sesudah
            .find("REG_EXPAND_SZ")
            .or_else(|| sesudah.find("REG_SZ"))
        else {
            continue;
        };
        let nilai = sesudah[jenis..]
            .split_once(char::is_whitespace)
            .map(|(_, sisa)| sisa)
            .unwrap_or("")
            .trim()
            .trim_matches('"')
            .trim();
        if nilai.is_empty() {
            continue;
        }
        hasil.push(PathBuf::from(nilai));
    }
    hasil
}

/// Salinan Larasan lain di mesin ini: folder terpasang yang bukan folder
/// aplikasi yang sedang dicopot.
///
/// Perbandingan jalurnya dinormalkan dulu (pemisah dan huruf besar-kecil),
/// karena daftar program Windows menyimpan jalur seperti yang ditulis installer
/// dan bisa berbeda bentuk dari jalur yang dipakai uninstaller.
pub fn salinan_lain(folder: &[PathBuf], instdir: &Path) -> Vec<PathBuf> {
    folder
        .iter()
        .filter(|jalur| !jalur.as_os_str().is_empty())
        .filter(|jalur| !sama_folder(jalur, instdir))
        .cloned()
        .collect()
}

/// Perbandingan folder: pemisah disamakan, huruf besar-kecil diabaikan di
/// Windows, dan awalan jalur verbatim `\\?\` dibuang.
fn sama_folder(kiri: &Path, kanan: &Path) -> bool {
    let normal = |path: &Path| {
        let mut teks = path.to_string_lossy().replace('\\', "/");
        for awalan in ["//?/UNC/", "//?/"] {
            if let Some(sisa) = teks.strip_prefix(awalan) {
                teks = sisa.to_string();
                break;
            }
        }
        while teks.len() > 1 && teks.ends_with('/') {
            teks.pop();
        }
        if cfg!(windows) {
            teks.to_ascii_lowercase()
        } else {
            teks
        }
    };
    normal(kiri) == normal(kanan)
}

/// Salinan Larasan lain yang terdaftar di Windows, dibaca lewat `reg query`.
///
/// Di sistem lain selalu kosong: tidak ada daftar program yang bisa dibaca,
/// dan tidak ada CA Windows yang perlu dijaga.
pub fn salinan_lain_di_mesin(instdir: &Path) -> Vec<PathBuf> {
    #[cfg(not(windows))]
    {
        let _ = instdir;
        Vec::new()
    }
    #[cfg(windows)]
    {
        let mut keluaran = String::new();
        for kunci in [
            "HKLM\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall",
            "HKLM\\Software\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall",
            "HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall",
        ] {
            let mut command = std::process::Command::new("reg");
            command.args(["query", kunci, "/s", "/v", "InstallLocation"]);
            platform::hide_console(&mut command);
            if let Ok(output) = command.output() {
                keluaran.push_str(&String::from_utf8_lossy(&output.stdout));
            }
        }
        salinan_lain(&folder_terpasang(&keluaran), instdir)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::sama_path;

    /// mkcert tiruan: mencatat perintah yang dijalankan dan hasilnya.
    struct PenjalanUji {
        berhasil: bool,
        dipanggil: std::cell::RefCell<Vec<(PathBuf, Vec<String>, PathBuf)>>,
    }

    impl PenjalanUji {
        fn baru(berhasil: bool) -> Self {
            Self {
                berhasil,
                dipanggil: std::cell::RefCell::new(Vec::new()),
            }
        }
    }

    impl Penjalan for PenjalanUji {
        fn jalankan(&self, program: &Path, args: &[&str], caroot: &Path) -> Result<()> {
            self.dipanggil.borrow_mut().push((
                program.to_path_buf(),
                args.iter().map(|arg| arg.to_string()).collect(),
                caroot.to_path_buf(),
            ));
            if self.berhasil {
                Ok(())
            } else {
                Err(Error::process("mkcert gagal (tiruan)".to_string()))
            }
        }
    }

    fn penanda(caroot: &Path) -> PenandaCa {
        PenandaCa {
            caroot: caroot.to_path_buf(),
            dipasang_pada: "2026-12-19T00:00:00Z".to_string(),
        }
    }

    #[test]
    fn tanpa_penanda_tidak_menyentuh_apa_pun() {
        // CA yang dipasang orang lain (mkcert milik pengguna) tidak boleh
        // dicabut hanya karena Larasan dipasang di mesin yang sama.
        let dir = crate::testutil::tempdir_aman();
        let caroot = dir.path().join("mkcert");
        std::fs::create_dir_all(&caroot).expect("caroot");
        let program = dir.path().join("mkcert.exe");
        let penjalan = PenjalanUji::baru(true);

        let hasil = cabut(None, Some(&program), &[], &penjalan);

        assert!(hasil.berhasil, "tidak ada yang gagal: {:?}", hasil.catatan);
        assert!(
            hasil.manual.is_none(),
            "tidak ada yang perlu dicabut manual"
        );
        assert!(
            penjalan.dipanggil.borrow().is_empty(),
            "mkcert tidak dijalankan"
        );
        assert!(caroot.is_dir(), "CAROOT tanpa penanda tidak boleh dihapus");
    }

    #[test]
    fn salinan_lain_menghalangi_pencabutan_dan_caroot_dibiarkan() {
        // CA dipakai bersama semua salinan Larasan di mesin. Mencabutnya
        // mematikan HTTPS salinan lain yang masih terpasang.
        let dir = crate::testutil::tempdir_aman();
        let caroot = dir.path().join("mkcert");
        std::fs::create_dir_all(&caroot).expect("caroot");
        let program = dir.path().join("mkcert.exe");
        let salinan = vec![dir.path().join("Larasan-lain")];
        let penanda = penanda(&caroot);
        let penjalan = PenjalanUji::baru(true);

        let hasil = cabut(Some(&penanda), Some(&program), &salinan, &penjalan);

        assert!(hasil.berhasil, "dilewati bukan gagal: {:?}", hasil.catatan);
        assert!(
            hasil.dilewati,
            "uninstaller perlu tahu CA sengaja dibiarkan, bukan dicabut"
        );
        assert!(
            penjalan.dipanggil.borrow().is_empty(),
            "mkcert tidak dijalankan"
        );
        assert!(
            caroot.is_dir(),
            "CAROOT tidak boleh dihapus saat salinan lain ada"
        );
        assert!(
            hasil
                .catatan
                .iter()
                .any(|baris| baris.contains("another copy of Larasan")),
            "catatan harus menyebut salinan lain: {:?}",
            hasil.catatan
        );
    }

    #[test]
    fn cabut_menjalankan_mkcert_uninstall_dengan_caroot_yang_dicatat() {
        let dir = crate::testutil::tempdir_aman();
        let caroot = dir.path().join("mkcert");
        std::fs::create_dir_all(&caroot).expect("caroot");
        std::fs::write(caroot.join("rootCA.pem"), "palsu").expect("tulis");
        let program = dir.path().join("mkcert-v1.4.4-windows-amd64.exe");
        let penanda = penanda(&caroot);
        let penjalan = PenjalanUji::baru(true);

        let hasil = cabut(Some(&penanda), Some(&program), &[], &penjalan);

        assert!(hasil.berhasil, "{:?}", hasil.catatan);
        assert!(!hasil.dilewati, "pencabutan sungguhan bukan pelewatian");
        let dipanggil = penjalan.dipanggil.borrow();
        assert_eq!(dipanggil.len(), 1, "mkcert dipanggil satu kali");
        assert!(
            sama_path(&dipanggil[0].0, &program),
            "program yang dijalankan harus mkcert yang ditemukan"
        );
        assert_eq!(dipanggil[0].1, vec!["-uninstall".to_string()]);
        assert!(
            sama_path(&dipanggil[0].2, &caroot),
            "CAROOT harus folder yang dicatat saat pemasangan, bukan bawaan mkcert"
        );
        assert!(!caroot.exists(), "CAROOT dibersihkan sesudah CA dicabut");
    }

    #[test]
    fn kegagalan_pencabutan_tidak_menggagalkan_pencopotan_dan_menyebut_cara_manual() {
        // Syarat ketiga main: kegagalan tidak boleh menggagalkan pencopotan,
        // tetapi harus tercatat dan pengguna diberi cara mencabutnya sendiri.
        let dir = crate::testutil::tempdir_aman();
        let caroot = dir.path().join("mkcert");
        std::fs::create_dir_all(&caroot).expect("caroot");
        let program = dir.path().join("mkcert.exe");
        let penanda = penanda(&caroot);
        let penjalan = PenjalanUji::baru(false);

        let hasil = cabut(Some(&penanda), Some(&program), &[], &penjalan);

        assert!(!hasil.berhasil, "pencabutan gagal harus dilaporkan gagal");
        let manual = hasil.manual.clone().expect("kalimat manual wajib ada");
        assert!(
            manual.contains("certmgr.msc") && manual.contains("mkcert"),
            "kalimat manual harus bisa diikuti tanpa mkcert: {manual}"
        );
        assert!(
            hasil
                .catatan
                .iter()
                .any(|baris| baris.contains("could not be revoked")),
            "kegagalan harus tercatat: {:?}",
            hasil.catatan
        );
        assert!(
            caroot.is_dir(),
            "CAROOT tidak boleh dihapus kalau CA-nya tidak benar-benar dicabut"
        );
    }

    #[test]
    fn caroot_yang_sudah_hilang_dilaporkan_bukan_dianggap_berhasil() {
        // CA bisa saja masih dipercaya Windows walaupun foldernya hilang.
        // Menganggapnya berhasil berarti pengguna tidak pernah diberi tahu.
        let dir = crate::testutil::tempdir_aman();
        let caroot = dir.path().join("mkcert");
        let program = dir.path().join("mkcert.exe");
        let penanda = penanda(&caroot);
        let penjalan = PenjalanUji::baru(true);

        let hasil = cabut(Some(&penanda), Some(&program), &[], &penjalan);

        assert!(!hasil.berhasil);
        assert!(hasil.manual.is_some(), "harus ada jalan keluar manual");
        assert!(penjalan.dipanggil.borrow().is_empty());
    }

    #[test]
    fn folder_terpasang_dibaca_dari_keluaran_reg() {
        let keluaran = "\r\nHKEY_LOCAL_MACHINE\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Larasan\r\n    InstallLocation    REG_SZ    C:\\Program Files\\Larasan\r\n\r\nHKEY_CURRENT_USER\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Larasan\r\n    InstallLocation    REG_SZ    C:\\Users\\bob\\AppData\\Local\\Programs\\Larasan\r\n\r\nHKEY_LOCAL_MACHINE\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Tanpa Lokasi\r\n    DisplayName    REG_SZ    Sesuatu\r\n\r\nHKEY_LOCAL_MACHINE\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Kosong\r\n    InstallLocation    REG_SZ    \r\n";
        let folder = folder_terpasang(keluaran);
        assert_eq!(
            folder.len(),
            2,
            "hanya nilai yang berisi yang dihitung: {folder:?}"
        );
        assert!(
            sama_path(&folder[0], Path::new("C:\\Program Files\\Larasan")),
            "jalur dengan spasi harus utuh: {:?}",
            folder[0]
        );
        assert!(
            sama_path(
                &folder[1],
                Path::new("C:\\Users\\bob\\AppData\\Local\\Programs\\Larasan")
            ),
            "jalur pengguna harus terbaca: {:?}",
            folder[1]
        );
    }

    #[test]
    fn salinan_lain_mengabaikan_folder_yang_sama() {
        // Folder aplikasi yang sedang dicopot bukan salinan lain, walaupun
        // bentuk jalurnya berbeda (huruf besar-kecil, pemisah ganda).
        let dir = crate::testutil::tempdir_aman();
        let instdir = dir.path().join("Larasan");
        std::fs::create_dir_all(&instdir).expect("instdir");
        let lain = dir.path().join("Larasan-lama");
        let daftar = vec![instdir.clone(), lain.clone(), PathBuf::new()];

        let hasil = salinan_lain(&daftar, &instdir);

        assert_eq!(hasil.len(), 1, "hanya folder lain yang dihitung: {hasil:?}");
        assert!(sama_path(&hasil[0], &lain));
    }

    #[test]
    fn hapus_caroot_hanya_menyentuh_folder_bernama_mkcert() {
        // Penanda berisi jalur yang salah tidak boleh membuat pencopotan
        // menghapus folder pengguna.
        let dir = crate::testutil::tempdir_aman();
        let lain = dir.path().join("Documents");
        std::fs::create_dir_all(lain.join("penting")).expect("folder");

        let dihapus = hapus_caroot(&lain).expect("tidak galat");

        assert!(!dihapus, "folder yang bukan mkcert tidak dihapus");
        assert!(lain.join("penting").is_dir(), "isi folder harus utuh");
    }

    #[test]
    fn copot_hosts_hanya_membuang_blok_milik_salinan_ini() {
        // Dua salinan Larasan menulis blok ke berkas hosts yang sama. Yang
        // dicopot hanya satu, jadi hanya bloknya yang boleh hilang: blok
        // salinan lain masih dipakai Apache-nya yang hidup.
        let dir = crate::testutil::tempdir_aman();
        let hosts = dir.path().join("hosts");
        let milik_kita = "aaaa1111";
        let milik_lain = "bbbb2222";
        let awal = format!(
            "# hosts milik pengguna\r\n127.0.0.1\tlocalhost\r\n\r\n{}\r\n127.0.0.1\tblog.test\r\n{}\r\n\r\n{}\r\n127.0.0.1\ttoko.test\r\n{}\r\n\r\n# baris pengguna di akhir\r\n",
            crate::hosts::begin_penanda(milik_kita),
            crate::hosts::end_penanda(milik_kita),
            crate::hosts::begin_penanda(milik_lain),
            crate::hosts::end_penanda(milik_lain),
        );
        std::fs::write(&hosts, &awal).expect("tulis hosts");

        let hasil = copot_hosts(&hosts, Some(milik_kita));

        assert!(hasil.berhasil, "{:?}", hasil.catatan);
        assert!(hasil.dihapus, "blok salinan ini harus benar-benar dibuang");
        let sesudah = std::fs::read(&hosts).expect("baca hosts");
        let teks = String::from_utf8(sesudah).expect("utf8");
        assert!(
            !teks.contains("blog.test"),
            "blok salinan ini masih ada: {teks}"
        );
        assert!(
            teks.contains("toko.test"),
            "blok salinan lain ikut terhapus: {teks}"
        );
        assert!(
            teks.contains(&crate::hosts::begin_penanda(milik_lain)),
            "penanda salinan lain harus utuh: {teks}"
        );
        assert!(
            teks.contains("# hosts milik pengguna\r\n127.0.0.1\tlocalhost\r\n"),
            "baris pengguna harus utuh byte demi byte: {teks:?}"
        );
        assert!(
            teks.contains("# baris pengguna di akhir\r\n"),
            "baris pengguna di akhir harus utuh: {teks:?}"
        );
    }

    #[test]
    fn copot_hosts_tanpa_identitas_tidak_menyentuh_berkas() {
        // State lama tidak mencatat identitas. Menebak berarti menghapus blok
        // yang mungkin milik salinan lain.
        let dir = crate::testutil::tempdir_aman();
        let hosts = dir.path().join("hosts");
        let awal = "127.0.0.1\tlocalhost\n";
        std::fs::write(&hosts, awal).expect("tulis hosts");

        let hasil = copot_hosts(&hosts, None);

        assert!(hasil.berhasil, "tidak ada yang gagal");
        assert!(!hasil.dihapus);
        assert_eq!(
            std::fs::read_to_string(&hosts).expect("baca"),
            awal,
            "berkas hosts tidak boleh berubah"
        );
    }

    #[test]
    fn copot_hosts_tanpa_blok_bukan_kegagalan() {
        // Berkas hosts yang tidak pernah memuat blok salinan ini (mis. pengguna
        // sudah membersihkannya sendiri) bukan kegagalan pencopotan.
        let dir = crate::testutil::tempdir_aman();
        let hosts = dir.path().join("hosts");
        std::fs::write(&hosts, "127.0.0.1\tlocalhost\n").expect("tulis");

        let hasil = copot_hosts(&hosts, Some("cccc3333"));

        assert!(hasil.berhasil);
        assert!(!hasil.dihapus);
    }

    #[test]
    fn copot_hosts_berkas_hilang_bukan_kegagalan() {
        let dir = crate::testutil::tempdir_aman();
        let hasil = copot_hosts(&dir.path().join("tidak-ada"), Some("dddd4444"));
        assert!(hasil.berhasil, "{:?}", hasil.catatan);
        assert!(!hasil.dihapus);
    }

    #[cfg(unix)]
    #[test]
    fn copot_hosts_yang_tidak_bisa_ditulis_dilaporkan_gagal() {
        // Tanpa Administrator berkas hosts tidak bisa ditulis. Itu harus
        // dilaporkan, bukan dianggap berhasil: pengguna perlu tahu nama
        // situsnya masih menunjuk ke mesin lokal.
        use std::os::unix::fs::PermissionsExt;
        let dir = crate::testutil::tempdir_aman();
        let folder = dir.path().join("etc");
        std::fs::create_dir_all(&folder).expect("folder");
        let hosts = folder.join("hosts");
        let id = "eeee5555";
        let isi = format!(
            "{}\n127.0.0.1\tblog.test\n{}\n",
            crate::hosts::begin_penanda(id),
            crate::hosts::end_penanda(id)
        );
        std::fs::write(&hosts, isi).expect("tulis");
        let mut izin = std::fs::metadata(&folder).expect("metadata").permissions();
        izin.set_mode(0o555);
        std::fs::set_permissions(&folder, izin).expect("izin folder");

        let hasil = copot_hosts(&hosts, Some(id));

        let mut izin = std::fs::metadata(&folder).expect("metadata").permissions();
        izin.set_mode(0o755);
        std::fs::set_permissions(&folder, izin).expect("izin kembali");

        assert!(!hasil.berhasil, "kegagalan menulis harus dilaporkan");
        assert!(
            hasil
                .catatan
                .iter()
                .any(|baris| baris.contains("could not be removed")),
            "catatan harus menyebut kegagalannya: {:?}",
            hasil.catatan
        );
    }

    #[test]
    fn hapus_data_menghapus_yang_dijanjikan_daftar() {
        // Daftar yang dibaca pengguna dan yang benar-benar dihapus harus sama.
        let dir = crate::testutil::tempdir_aman();
        let layout = crate::Layout::new(dir.path().join("Larasan"));
        layout.ensure().expect("folder");
        let mut state = crate::State::default();
        state.save(&layout.state_file()).expect("state");
        std::fs::create_dir_all(layout.cert_dir()).expect("certs");
        std::fs::write(layout.cert_dir().join("blog.pem"), "palsu").expect("cert");
        std::fs::create_dir_all(layout.logs()).expect("logs");
        std::fs::write(layout.logs().join("larasan.log"), "baris").expect("log");
        std::fs::create_dir_all(layout.www().join("blog")).expect("situs");
        let caroot = dir.path().join("mkcert");
        std::fs::create_dir_all(&caroot).expect("caroot");
        state.mkcert_ca = Some(PenandaCa {
            caroot: caroot.clone(),
            dipasang_pada: "2026-12-19T00:00:00Z".to_string(),
        });

        let daftar = daftar_hapus_data(&layout, &state);
        assert_eq!(daftar.len(), 3, "data, proyek, dan CA: {daftar:?}");
        assert!(
            daftar
                .iter()
                .any(|item| sama_path(&item.path, &layout.data())),
            "data aplikasi harus ada di daftar"
        );
        assert!(
            daftar
                .iter()
                .any(|item| sama_path(&item.path, &layout.www())),
            "folder proyek harus ada di daftar"
        );

        let hasil = hapus_data(&layout, &state);

        assert!(hasil.berhasil, "{:?}", hasil.catatan);
        assert!(!layout.data().exists(), "data aplikasi harus terhapus");
        assert!(!layout.www().exists(), "folder proyek harus terhapus");
        assert!(!caroot.exists(), "CAROOT harus terhapus");
    }

    #[test]
    fn hapus_data_menolak_folder_yang_bukan_data_larasan() {
        // home.txt yang salah isi tidak boleh membuat pencopotan menghapus
        // folder pengguna yang bukan milik Larasan.
        let dir = crate::testutil::tempdir_aman();
        let lain = dir.path().join("Dokumen");
        std::fs::create_dir_all(lain.join("penting")).expect("folder");
        let layout = crate::Layout::new(lain.clone());
        let state = crate::State::default();

        let hasil = hapus_data(&layout, &state);

        assert!(!hasil.berhasil, "folder yang ditolak harus dilaporkan");
        assert!(lain.join("penting").is_dir(), "isi folder pengguna utuh");
        assert!(
            hasil
                .catatan
                .iter()
                .any(|baris| baris.contains("does not look like a Larasan data folder")),
            "sebab penolakan harus terbaca: {:?}",
            hasil.catatan
        );
    }

    #[test]
    fn daftar_hapus_data_tanpa_ca_tidak_menyebut_ca() {
        let dir = crate::testutil::tempdir_aman();
        let layout = crate::Layout::new(dir.path().join("Larasan"));
        layout.ensure().expect("folder");
        let state = crate::State::default();

        let daftar = daftar_hapus_data(&layout, &state);

        assert_eq!(
            daftar.len(),
            2,
            "tanpa penanda tidak ada CAROOT: {daftar:?}"
        );
        assert!(
            !daftar
                .iter()
                .any(|item| item.label.to_lowercase().contains("certificate authority")),
            "CA tidak boleh dijanjikan kalau tidak ada penandanya"
        );
    }

    #[test]
    fn cari_mkcert_menemukan_program_dengan_nama_berversi() {
        // Katalog mengunduh mkcert dengan nama asli dari halaman rilis, jadi
        // nama berkasnya memuat versi, bukan "mkcert.exe".
        let dir = crate::testutil::tempdir_aman();
        let layout = crate::Layout::new(dir.path());
        layout.ensure().expect("folder");
        let versi = layout.component_version_dir("mkcert", "v1.4.4");
        std::fs::create_dir_all(&versi).expect("folder versi");
        let program = versi.join("mkcert-v1.4.4-windows-amd64.exe");
        std::fs::write(&program, "biner palsu").expect("tulis");

        let ketemu = cari_mkcert(&layout).expect("mkcert harus ketemu");

        assert!(sama_path(&ketemu, &program), "yang dipakai: {ketemu:?}");
    }
}
