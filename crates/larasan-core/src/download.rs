//! Unduh, verifikasi checksum, dan ekstrak komponen.
//!
//! Tidak ada TLS stack di dalam binary Larasan: unduhan memakai `curl.exe`
//! bawaan Windows 10/11. Efeknya installer kecil dan RAM idle rendah, dan
//! tidak ada dependensi kriptografi besar yang harus ikut dibangun.

use std::fs::File;
use std::io::BufReader;
#[cfg(test)]
use std::io::Write;
use std::path::{Component as PathComponent, Path, PathBuf};
use std::process::{Command, Stdio};

use serde::{Deserialize, Serialize};

use crate::catalog::{self, Component, InstallKind};
use crate::checksum;
use crate::error::{Error, Result};
use crate::paths::Layout;
use crate::platform;

/// Alamat yang boleh diunduh Larasan.
///
/// Pengunduh meneruskan alamat ke `curl` apa adanya, jadi tanpa pemeriksaan
/// ini katalog atau berkas konfigurasi yang disunting bisa menyuruh Larasan
/// mengunduh apa saja: `file://` untuk membaca berkas lokal, `http://` tanpa
/// TLS, atau alamat di dalam jaringan sendiri (loopback, IP privat, nama mesin
/// lokal) yang tidak pernah dimaksudkan sebagai sumber komponen.
///
/// Aturannya: hanya `https`, dan host harus nama publik. Cermin lokal tidak
/// dikecualikan: komponen yang benar-benar perlu diunduh dari mesin sendiri
/// dipasang lewat Quick Add dari berkas, bukan lewat pengunduh ini.
pub fn periksa_url(url: &str) -> Result<()> {
    let (skema, sisa) = url.split_once("://").ok_or_else(|| {
        Error::Download(format!(
            "{url} has no scheme. Larasan only downloads over https"
        ))
    })?;
    if !skema.eq_ignore_ascii_case("https") {
        return Err(Error::Download(format!(
            "{url} uses {skema}, and Larasan only downloads over https"
        )));
    }
    let otoritas = sisa.split(['/', '?', '#']).next().unwrap_or("");
    // Buang bagian pengguna: https://user@host/ tetap milik host itu.
    let otoritas = otoritas.rsplit('@').next().unwrap_or(otoritas);
    let host = if otoritas.starts_with('[') {
        // Alamat IPv6 dalam tanda kurung siku.
        otoritas
            .split(']')
            .next()
            .unwrap_or(otoritas)
            .trim_start_matches('[')
            .to_string()
    } else {
        otoritas.split(':').next().unwrap_or("").to_string()
    };
    if host.is_empty() {
        return Err(Error::Download(format!("{url} has no host")));
    }
    if alamat_dalam(&host) {
        return Err(Error::Download(format!(
            "{url} points inside this machine or the local network, and component downloads only come from public hosts"
        )));
    }
    Ok(())
}

/// Apakah host ini menunjuk mesin sendiri atau jaringan lokal.
fn alamat_dalam(host: &str) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    if host == "localhost" || host.ends_with(".localhost") || host == "local" {
        return true;
    }
    // Nama mesin ini sendiri.
    if let Ok(nama) = std::env::var("COMPUTERNAME").or_else(|_| std::env::var("HOSTNAME")) {
        if !nama.is_empty() && host == nama.to_ascii_lowercase() {
            return true;
        }
    }
    let tanpa_kurung = host.trim_start_matches('[').trim_end_matches(']');
    if let Ok(ip) = tanpa_kurung.parse::<std::net::IpAddr>() {
        return match ip {
            std::net::IpAddr::V4(v4) => {
                v4.is_loopback() || v4.is_private() || v4.is_link_local() || v4.is_unspecified()
            }
            std::net::IpAddr::V6(v6) => {
                v6.is_loopback()
                    || v6.is_unspecified()
                    || v6.is_unique_local()
                    || v6.is_unicast_link_local()
            }
        };
    }
    false
}

pub trait Fetcher {
    fn fetch(&self, url: &str, dest: &Path) -> Result<()>;
    fn fetch_text(&self, url: &str) -> Result<String>;

    /// Mengunduh ke `dest`, melanjutkan berkas yang sudah ada di sana kalau
    /// pengunduhnya bisa.
    ///
    /// Bawaannya mengunduh ulang dari nol, karena pengunduh yang tidak tahu
    /// cara melanjutkan lebih baik mengulang daripada menyambung berkas
    /// setengah dengan cara yang salah. `CurlFetcher` memakai `-C -`.
    fn fetch_resume(&self, url: &str, dest: &Path) -> Result<()> {
        self.fetch(url, dest)
    }
}

/// Pengunduh berbasis `curl` sistem.
pub struct CurlFetcher {
    program: PathBuf,
}

impl Default for CurlFetcher {
    fn default() -> Self {
        Self::system()
    }
}

impl CurlFetcher {
    pub fn system() -> Self {
        Self {
            program: PathBuf::from(platform::exe_name("curl")),
        }
    }

    pub fn with_program(program: impl Into<PathBuf>) -> Self {
        Self {
            program: program.into(),
        }
    }
}

impl CurlFetcher {
    /// Satu pemanggilan curl. `lanjut` menambahkan `-C -`, yang menyambung ke
    /// berkas tujuan kalau sudah ada isinya.
    fn unduh(&self, url: &str, dest: &Path, lanjut: bool) -> Result<()> {
        let mut command = Command::new(&self.program);
        command.args([
            "-fsSL",
            "--retry",
            "2",
            "--connect-timeout",
            "20",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--max-redirs",
            "5",
        ]);
        if lanjut {
            command.arg("-C").arg("-");
        }
        command.arg("-o").arg(dest).arg(url).stdin(Stdio::null());
        platform::hide_console(&mut command);
        let output = command
            .output()
            .map_err(|e| Error::Download(format!("could not run curl: {e}")))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(Error::Download(format!(
                "download of {url} failed ({}): {}",
                output.status,
                stderr.trim()
            )));
        }
        Ok(())
    }
}

/// Apakah kegagalan curl berarti servernya tidak bisa melanjutkan unduhan.
///
/// curl keluar dengan kode 33 kalau permintaan rentang ditolak. Kegagalan
/// jaringan biasa (kode 18, 28, 56) bukan ini: sisa unduhannya harus
/// dipertahankan supaya percobaan berikutnya melanjutkan, bukan mulai dari nol.
fn range_tidak_didukung(pesan: &str) -> bool {
    pesan.contains("exit status: 33") || pesan.contains("exit code: 33")
}

impl Fetcher for CurlFetcher {
    fn fetch(&self, url: &str, dest: &Path) -> Result<()> {
        periksa_url(url)?;
        self.unduh(url, dest, false)
    }

    /// Melanjutkan unduhan yang terputus.
    ///
    /// Ini yang membuat jaringan yang putus di tengah tidak memaksa pengguna
    /// mengunduh 35 MB dari awal. Kalau servernya menolak melanjutkan, sisa
    /// berkas dibuang dan arsip diambil dari awal; kalau jaringannya yang
    /// putus, sisa berkas dibiarkan dan percobaan berikutnya menyambung lagi.
    fn fetch_resume(&self, url: &str, dest: &Path) -> Result<()> {
        periksa_url(url)?;
        let ada_sisa = dest.metadata().map(|meta| meta.len() > 0).unwrap_or(false);
        if !ada_sisa {
            return self.unduh(url, dest, false);
        }
        match self.unduh(url, dest, true) {
            Ok(()) => Ok(()),
            Err(err) if range_tidak_didukung(&err.to_string()) => {
                let _ = std::fs::remove_file(dest);
                self.unduh(url, dest, false)
            }
            Err(err) => Err(err),
        }
    }

    fn fetch_text(&self, url: &str) -> Result<String> {
        periksa_url(url)?;
        let mut command = Command::new(&self.program);
        command
            .args([
                "-fsSL",
                "--retry",
                "2",
                "--connect-timeout",
                "20",
                "--proto",
                "=https",
                "--proto-redir",
                "=https",
                "--max-redirs",
                "5",
            ])
            .arg(url)
            .stdin(Stdio::null());
        platform::hide_console(&mut command);
        let output = command
            .output()
            .map_err(|e| Error::Download(format!("could not run curl: {e}")))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(Error::Download(format!(
                "could not fetch {url} ({}): {}",
                output.status,
                stderr.trim()
            )));
        }
        Ok(String::from_utf8_lossy(&output.stdout).to_string())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct InstallReport {
    pub id: String,
    pub version: String,
    pub dir: PathBuf,
    pub files: usize,
    pub checksum: String,
}

fn safe_join(base: &Path, relative: &Path) -> Result<PathBuf> {
    let mut out = base.to_path_buf();
    for part in relative.components() {
        match part {
            PathComponent::Normal(name) => out.push(name),
            PathComponent::CurDir => {}
            _ => {
                return Err(Error::Archive {
                    path: base.to_path_buf(),
                    reason: format!("archive contains an unsafe path: {}", relative.display()),
                })
            }
        }
    }
    Ok(out)
}

pub fn extract_zip(archive: &Path, dest: &Path) -> Result<usize> {
    let file = File::open(archive).map_err(|e| Error::io(archive, e))?;
    let mut zip = zip::ZipArchive::new(BufReader::new(file)).map_err(|e| Error::Archive {
        path: archive.to_path_buf(),
        reason: e.to_string(),
    })?;
    std::fs::create_dir_all(dest).map_err(|e| Error::io(dest, e))?;

    let mut count = 0usize;
    for index in 0..zip.len() {
        let mut entry = zip.by_index(index).map_err(|e| Error::Archive {
            path: archive.to_path_buf(),
            reason: e.to_string(),
        })?;
        let name = entry.name().to_string();
        if name.ends_with('/') {
            let dir = safe_join(dest, Path::new(&name))?;
            std::fs::create_dir_all(&dir).map_err(|e| Error::io(&dir, e))?;
            continue;
        }
        let out_path = safe_join(dest, Path::new(&name))?;
        if let Some(parent) = out_path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| Error::io(parent, e))?;
        }
        // Batas ukuran per entri: arsip vendor terbesar (MariaDB) berisi
        // mysqld.exe puluhan MB, jadi 512 MB jauh di atas kebutuhan wajar dan
        // menandakan arsip yang tidak masuk akal.
        const MAX_ENTRY_BYTES: u64 = 512 * 1024 * 1024;
        if entry.size() > MAX_ENTRY_BYTES {
            return Err(Error::Archive {
                path: archive.to_path_buf(),
                reason: format!("{name} is larger than the 512 MB limit"),
            });
        }
        let mut out = File::create(&out_path).map_err(|e| Error::io(&out_path, e))?;
        // Streaming, bukan read_to_end: puncak memori tidak lagi mengikuti
        // entri terbesar di dalam arsip.
        std::io::copy(&mut entry, &mut out).map_err(|e| Error::Archive {
            path: archive.to_path_buf(),
            reason: format!("failed to extract {name}: {e}"),
        })?;
        count += 1;
    }
    Ok(count)
}

pub fn extract_tar_gz(archive: &Path, dest: &Path) -> Result<usize> {
    let file = File::open(archive).map_err(|e| Error::io(archive, e))?;
    let decoder = flate2::read::GzDecoder::new(BufReader::new(file));
    let mut tar = tar::Archive::new(decoder);
    std::fs::create_dir_all(dest).map_err(|e| Error::io(dest, e))?;
    let mut count = 0usize;
    let entries = tar.entries().map_err(|e| Error::Archive {
        path: archive.to_path_buf(),
        reason: e.to_string(),
    })?;
    for entry in entries {
        let mut entry = entry.map_err(|e| Error::Archive {
            path: archive.to_path_buf(),
            reason: e.to_string(),
        })?;
        let path = entry
            .path()
            .map_err(|e| Error::Archive {
                path: archive.to_path_buf(),
                reason: e.to_string(),
            })?
            .to_path_buf();
        // Hanya berkas biasa dan folder yang boleh diekstrak. Entri tautan
        // (symlink/hardlink) bisa menunjuk keluar folder tujuan, jadi ditolak
        // sebelum apa pun ditulis.
        let jenis = entry.header().entry_type();
        if !matches!(jenis, tar::EntryType::Regular | tar::EntryType::Directory) {
            return Err(Error::Archive {
                path: archive.to_path_buf(),
                reason: format!(
                    "entry {} is a {:?} entry and is not allowed in a component archive",
                    path.display(),
                    jenis
                ),
            });
        }
        let out_path = safe_join(dest, &path)?;
        if let Some(parent) = out_path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| Error::io(parent, e))?;
        }
        entry.unpack(&out_path).map_err(|e| Error::Archive {
            path: archive.to_path_buf(),
            reason: format!("failed to extract {}: {e}", path.display()),
        })?;
        count += 1;
    }
    Ok(count)
}

fn copy_dir_recursive(from: &Path, to: &Path) -> Result<()> {
    std::fs::create_dir_all(to).map_err(|e| Error::io(to, e))?;
    let entries = std::fs::read_dir(from).map_err(|e| Error::io(from, e))?;
    for entry in entries {
        let entry = entry.map_err(|e| Error::io(from, e))?;
        let path = entry.path();
        let target = to.join(entry.file_name());
        if path.is_dir() {
            copy_dir_recursive(&path, &target)?;
        } else {
            std::fs::copy(&path, &target).map_err(|e| Error::io(&target, e))?;
        }
    }
    Ok(())
}

fn count_files(dir: &Path) -> usize {
    let mut total = 0;
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                total += count_files(&path);
            } else {
                total += 1;
            }
        }
    }
    total
}

/// Memindahkan hasil ekstrak ke folder versi lewat nama `.part`. Nama akhir
/// hanya muncul setelah isinya lengkap, jadi kegagalan di tengah penyalinan
/// tidak pernah terlihat sebagai komponen yang sudah terpasang.
fn install_tree(source: &Path, target: &Path) -> Result<()> {
    let mut nama = target
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_default();
    nama.push(".part");
    let part = target.with_file_name(nama);
    if part.exists() {
        std::fs::remove_dir_all(&part).map_err(|e| Error::io(&part, e))?;
    }

    let hasil = (|| -> Result<()> {
        if std::fs::rename(source, &part).is_err() {
            copy_dir_recursive(source, &part)?;
            verify_tree(source, &part)?;
        }
        std::fs::rename(&part, target).map_err(|e| Error::io(target, e))
    })();

    if hasil.is_err() {
        let _ = std::fs::remove_dir_all(&part);
    }
    hasil
}

/// Membandingkan jumlah berkas dan total ukuran antara sumber dan salinan,
/// supaya salinan yang berhenti di tengah tidak pernah dianggap lengkap.
fn verify_tree(source: &Path, copy: &Path) -> Result<()> {
    let (jumlah_asli, ukuran_asli) = tree_stats(source)?;
    let (jumlah_salin, ukuran_salin) = tree_stats(copy)?;
    if jumlah_asli != jumlah_salin || ukuran_asli != ukuran_salin {
        return Err(Error::Archive {
            path: source.to_path_buf(),
            reason: format!(
                "copy is incomplete: {jumlah_salin} of {jumlah_asli} files, {ukuran_salin} of {ukuran_asli} bytes"
            ),
        });
    }
    Ok(())
}

fn tree_stats(dir: &Path) -> Result<(usize, u64)> {
    let mut jumlah = 0;
    let mut ukuran = 0u64;
    let entries = std::fs::read_dir(dir).map_err(|e| Error::io(dir, e))?;
    for entry in entries {
        let entry = entry.map_err(|e| Error::io(dir, e))?;
        let path = entry.path();
        if path.is_dir() {
            let (sub_jumlah, sub_ukuran) = tree_stats(&path)?;
            jumlah += sub_jumlah;
            ukuran += sub_ukuran;
        } else {
            jumlah += 1;
            ukuran += entry.metadata().map_err(|e| Error::io(&path, e))?.len();
        }
    }
    Ok((jumlah, ukuran))
}

/// Hasil fase unduh: berkas di `tmp/` yang checksum-nya sudah diperiksa.
///
/// Fase ini yang memakan waktu (jaringan), jadi bisa dijalankan tanpa memegang
/// kunci state aplikasi.
#[derive(Debug)]
pub struct Prepared {
    pub path: PathBuf,
    pub file_name: String,
    pub checksum: String,
    /// URL yang akhirnya dipakai. Vendor memindahkan arsip rilis lama ke
    /// folder `archives/`, jadi URL katalog tidak selalu yang berhasil; yang
    /// berhasil dicatat supaya pemasangan ulang memakai jalur yang sama.
    pub url: String,
}

/// URL cadangan untuk arsip yang sudah dipindahkan vendor.
///
/// windows.php.net memindahkan rilis lama dari `/downloads/releases/` ke
/// `/downloads/releases/archives/`. Polanya satu tingkat, jadi URL cadangan
/// bisa dihitung tanpa daftar khusus.
pub fn url_cadangan(url: &str) -> Option<String> {
    let (depan, berkas) = url.rsplit_once('/')?;
    if depan.ends_with("/releases") {
        Some(format!("{depan}/archives/{berkas}"))
    } else {
        None
    }
}

/// Mengunduh arsip komponen, mencoba URL cadangan kalau URL katalog gagal.
/// Mengembalikan URL yang berhasil dipakai.
pub fn ambil_arsip(component: &Component, dest: &Path, fetcher: &dyn Fetcher) -> Result<String> {
    match fetcher.fetch(&component.url, dest) {
        Ok(()) => Ok(component.url.clone()),
        Err(pertama) => match url_cadangan(&component.url) {
            Some(cadangan) => match fetcher.fetch(&cadangan, dest) {
                Ok(()) => Ok(cadangan),
                Err(kedua) => Err(Error::Download(format!(
                    "{pertama}; the archive was also tried from {cadangan}: {kedua}"
                ))),
            },
            None => Err(pertama),
        },
    }
}

/// Memasang satu komponen: unduh, verifikasi checksum, ekstrak, pindahkan ke
/// `bin/<id>/<versi>/`.
///
/// Untuk pemanggil yang harus melepas kunci state selama unduhan (B-32),
/// gunakan `prepare_component` lalu `install_prepared` secara terpisah.
pub fn install_component(
    component: &Component,
    layout: &Layout,
    fetcher: &dyn Fetcher,
) -> Result<InstallReport> {
    let prepared = prepare_component(component, layout, fetcher)?;
    install_prepared(component, layout, &prepared)
}

/// Fase unduh: tentukan checksum yang diharapkan, unduh, lalu periksa.
///
/// Tidak menyentuh state aplikasi dan tidak mengubah folder komponen, jadi
/// aman dijalankan tanpa kunci.
pub fn prepare_component(
    component: &Component,
    layout: &Layout,
    fetcher: &dyn Fetcher,
) -> Result<Prepared> {
    let file_name = catalog::file_name_from_url(&component.url)?;

    let expected = match (&component.checksum, &component.checksum_url) {
        (Some(value), _) => value.clone(),
        (None, Some(url)) => {
            let text = fetcher.fetch_text(url)?;
            checksum::parse_manifest(&text, Some(&file_name)).ok_or_else(|| {
                Error::ChecksumMissing(format!(
                    "{} {} (the checksum file {url} has no hash for {file_name})",
                    component.display, component.version
                ))
            })?
        }
        (None, None) => {
            return Err(Error::ChecksumMissing(format!(
                "{} {}. The vendor does not publish a checksum file for this component, so Larasan refuses to install it without one. Fill in the checksum field with the SHA-256 value from the vendor's own page.",
                component.display, component.version
            )))
        }
    };

    layout.ensure()?;

    // Paket yang sudah pernah diunduh dipakai lagi tanpa menyentuh jaringan.
    // Arsipnya disimpan di folder DATA aplikasi, bukan di folder program:
    // pembaruan aplikasi mengganti folder program, dan pengguna tidak boleh
    // mengunduh ulang 35 MB karena itu.
    let cache = cache_arsip(layout, &file_name);
    if cache.is_file() {
        if checksum::verify_file(&cache, &expected).is_ok() {
            return Ok(Prepared {
                path: cache,
                file_name,
                checksum: expected,
                url: component.url.clone(),
            });
        }
        // Berkas di cache yang rusak tidak dipakai dan tidak "dilanjutkan":
        // menyambung ke berkas yang salah hanya menghasilkan hash yang salah.
        let _ = std::fs::remove_file(&cache);
    }

    let sisa = berkas_sisa(&cache);
    if let Some(induk) = cache.parent() {
        std::fs::create_dir_all(induk).map_err(|e| Error::io(induk, e))?;
    }
    let url = ambil_arsip_ulang(component, &sisa, fetcher)?;
    if let Err(err) = checksum::verify_file(&sisa, &expected) {
        // Berkas yang hash-nya tidak cocok dibuang supaya percobaan berikutnya
        // tidak menyambung ke berkas yang salah.
        let _ = std::fs::remove_file(&sisa);
        return Err(err);
    }
    std::fs::rename(&sisa, &cache).map_err(|e| Error::io(&cache, e))?;
    Ok(Prepared {
        path: cache,
        file_name,
        checksum: expected,
        url,
    })
}

/// Folder arsip yang sudah diunduh, di dalam folder data aplikasi.
///
/// Isinya dipakai ulang oleh pemasangan berikutnya, dan tidak dihapus saat
/// komponen dipasang atau saat aplikasi diperbarui.
pub fn cache_arsip(layout: &Layout, file_name: &str) -> PathBuf {
    layout.data().join("unduhan").join(file_name)
}

/// Berkas sementara untuk unduhan yang belum selesai.
///
/// Namanya sengaja tetap sama untuk arsip yang sama: itulah yang membuat
/// unduhan yang terputus bisa dilanjutkan pada percobaan berikutnya.
pub fn berkas_sisa(cache: &Path) -> PathBuf {
    let mut nama = cache.file_name().unwrap_or_default().to_os_string();
    nama.push(".part");
    cache.with_file_name(nama)
}

/// Mengunduh arsip ke `dest`, melanjutkan sisa unduhan kalau ada, dan
/// mencoba URL cadangan vendor kalau URL katalog gagal.
///
/// Pesan galatnya menyebut berapa byte yang sudah tersimpan, karena itulah
/// yang dilanjutkan pada percobaan berikutnya - bukan diunduh dari nol.
fn ambil_arsip_ulang(component: &Component, dest: &Path, fetcher: &dyn Fetcher) -> Result<String> {
    let sisa = dest.metadata().map(|meta| meta.len()).unwrap_or(0);
    let hasil = match fetcher.fetch_resume(&component.url, dest) {
        Ok(()) => Ok(component.url.clone()),
        Err(pertama) => match url_cadangan(&component.url) {
            Some(cadangan) => match fetcher.fetch_resume(&cadangan, dest) {
                Ok(()) => Ok(cadangan),
                Err(kedua) => Err(Error::Download(format!(
                    "{pertama}; the archive was also tried from {cadangan}: {kedua}"
                ))),
            },
            None => Err(pertama),
        },
    };
    match hasil {
        Ok(url) => Ok(url),
        // Server yang menolak melanjutkan unduhan (curl keluar dengan kode 33)
        // tidak bisa disambung: sisa berkas dibuang lalu arsip diambil dari
        // awal. Penanganan ini ada di sini, bukan hanya di CurlFetcher, supaya
        // pengunduh lain (mis. yang melaporkan kemajuan ke UI) mendapat
        // perilaku yang sama.
        Err(err) if range_tidak_didukung(&err.to_string()) => {
            let _ = std::fs::remove_file(dest);
            ambil_arsip(component, dest, fetcher).map_err(|kedua| {
                Error::Download(format!(
                    "{err}. The server could not continue the download, so the archive was fetched from the start, and that failed too: {kedua}"
                ))
            })
        }
        Err(err) => {
            let tersimpan = dest.metadata().map(|meta| meta.len()).unwrap_or(0);
            if tersimpan > 0 {
                Err(Error::Download(format!(
                    "{err}. {tersimpan} bytes are saved at {} (the download had {sisa} before this attempt), so the next attempt continues from there instead of starting over",
                    dest.display()
                )))
            } else {
                Err(err)
            }
        }
    }
}

/// Fase pasang: ekstrak berkas yang sudah diunduh dan pindahkan ke folder
/// versi komponen. Cepat, dan inilah bagian yang mengubah folder aplikasi.
pub fn install_prepared(
    component: &Component,
    layout: &Layout,
    prepared: &Prepared,
) -> Result<InstallReport> {
    let target = layout.component_version_dir(&component.id, &component.version);
    if target.exists() {
        return Err(Error::msg(format!(
            "{} {} is already installed at {}",
            component.display,
            component.version,
            target.display()
        )));
    }
    install_ke(component, layout, prepared, &target)
}

/// Fase pasang ke folder tujuan yang belum ada.
///
/// Dipakai pemasangan biasa dan jalur repair: repair memasang ke folder
/// sementara dulu, memeriksa hasilnya (`verifikasi_paket`), baru menukarnya
/// dengan folder versi lama. Folder tujuan yang sudah ada ditolak, supaya
/// pemanggil yang lupa menyiapkan folder kosong tidak menimpa apa pun.
pub fn install_ke(
    component: &Component,
    layout: &Layout,
    prepared: &Prepared,
    target: &Path,
) -> Result<InstallReport> {
    let download_path = prepared.path.clone();
    let file_name = prepared.file_name.clone();
    let expected = prepared.checksum.clone();
    if target.exists() {
        return Err(Error::msg(format!(
            "the folder {} already exists, so nothing can be installed into it",
            target.display()
        )));
    }
    let target = target.to_path_buf();

    let staging = layout
        .tmp()
        .join(format!("ekstrak-{}-{}", component.id, component.version));
    if staging.exists() {
        std::fs::remove_dir_all(&staging).map_err(|e| Error::io(&staging, e))?;
    }

    let hasil = (|| -> Result<InstallReport> {
        match component.install {
            InstallKind::Zip => {
                extract_zip(&download_path, &staging)?;
            }
            InstallKind::TarGz => {
                extract_tar_gz(&download_path, &staging)?;
            }
            InstallKind::SingleFile => {
                std::fs::create_dir_all(&staging).map_err(|e| Error::io(&staging, e))?;
                let target_file = staging.join(&file_name);
                std::fs::copy(&download_path, &target_file)
                    .map_err(|e| Error::io(&target_file, e))?;
            }
        }

        let source = match &component.strip_prefix {
            Some(prefix) => staging.join(prefix),
            None => staging.clone(),
        };
        if !source.exists() {
            return Err(Error::Archive {
                path: download_path.clone(),
                reason: format!(
                    "folder '{}' is missing from the archive; the archive layout may have changed",
                    component
                        .strip_prefix
                        .clone()
                        .unwrap_or_else(|| "(root)".to_string())
                ),
            });
        }

        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|e| Error::io(parent, e))?;
        }
        install_tree(&source, &target)?;

        Ok(InstallReport {
            id: component.id.clone(),
            version: component.version.clone(),
            dir: target.clone(),
            files: count_files(&target),
            checksum: expected.clone(),
        })
    })();

    // Folder ekstrak selalu dibersihkan, termasuk saat ekstraksi atau
    // pemasangan gagal di tengah. Arsipnya hanya dibuang kalau ia berkas
    // sementara di `tmp/`; arsip di folder data disimpan supaya pemasangan
    // berikutnya tidak mengunduh ulang.
    let _ = std::fs::remove_dir_all(&staging);
    if download_path.starts_with(layout.tmp()) {
        let _ = std::fs::remove_file(&download_path);
    }
    hasil
}

/// Jumlah berkas `.so` di folder `modules/` sebuah arsip zip.
///
/// `None` kalau arsipnya bukan zip yang bisa dibaca (tar.gz, satu berkas) atau
/// tidak punya folder modules: di situ tidak ada angka pembanding yang jujur.
pub fn hitung_so_arsip(arsip: &Path) -> Option<usize> {
    let file = File::open(arsip).ok()?;
    let mut zip = zip::ZipArchive::new(BufReader::new(file)).ok()?;
    let mut jumlah = 0usize;
    for index in 0..zip.len() {
        let Ok(entry) = zip.by_index_raw(index) else {
            continue;
        };
        let nama = entry.name().replace('\\', "/").to_ascii_lowercase();
        if nama.contains("/modules/") && nama.ends_with(".so") {
            jumlah += 1;
        }
    }
    if jumlah == 0 {
        None
    } else {
        Some(jumlah)
    }
}

/// Memeriksa bahwa hasil pasang benar-benar lengkap sebelum folder versi lama
/// ditukar dengan folder baru.
///
/// Pemeriksaan ini yang mencegah keadaan paling buruk: folder versi lama sudah
/// dihapus, lalu pemasangan penggantinya ternyata tidak lengkap, sehingga
/// pengguna kehilangan komponen yang tadinya masih bisa dipakai. Karena itu
/// setiap galat di sini berbunyi bahwa folder lama tidak disentuh.
///
/// `harapan_so` adalah jumlah `.so` di arsip sumber (`hitung_so_arsip`);
/// `None` berarti tidak ada pembanding, dan pemeriksaan jumlah dilewati.
pub fn verifikasi_paket(
    component: &Component,
    dir: &Path,
    harapan_so: Option<usize>,
) -> Result<()> {
    let tidak_dipakai = "so it was not swapped in; the previous installation is unchanged";
    if !dir.is_dir() {
        return Err(Error::msg(format!(
            "the new {} folder {} was not created, {tidak_dipakai}",
            component.display,
            dir.display()
        )));
    }
    if count_files(dir) == 0 {
        return Err(Error::msg(format!(
            "the new {} folder {} is empty, {tidak_dipakai}",
            component.display,
            dir.display()
        )));
    }
    // Berkas utama tiap komponen yang namanya sudah diketahui: "folder tidak
    // kosong" saja tidak membuktikan paketnya bisa dipakai.
    if let Some(relatif) = berkas_utama(&component.id) {
        if !dir.join(relatif).is_file() {
            return Err(Error::msg(format!(
                "the new {} folder {} has no {}, {tidak_dipakai}",
                component.display,
                dir.display(),
                relatif
            )));
        }
    }
    if component.id != "apache" {
        return Ok(());
    }
    if !dir.join("bin").join("httpd.exe").is_file() {
        return Err(Error::msg(format!(
            "the new Apache folder {} has no bin/httpd.exe, so Apache would not start from it; {tidak_dipakai}",
            dir.display()
        )));
    }
    let jumlah_so = jumlah_so_folder(&dir.join("modules"));
    if jumlah_so == 0 {
        return Err(Error::msg(format!(
            "the new Apache folder {} has no module files in modules/, {tidak_dipakai}",
            dir.display()
        )));
    }
    if let Some(harapan) = harapan_so {
        if jumlah_so != harapan {
            return Err(Error::msg(format!(
                "the new Apache folder {} has {jumlah_so} of {harapan} module files, so the extraction stopped early; {tidak_dipakai}",
                dir.display()
            )));
        }
    }
    Ok(())
}

/// Berkas yang harus ada sesudah sebuah komponen dipasang. `None` untuk
/// komponen yang tidak punya berkas utama yang kita kenal.
fn berkas_utama(id: &str) -> Option<&'static str> {
    match id {
        "apache" => Some("bin/httpd.exe"),
        "nginx" => Some("nginx.exe"),
        "php" => Some("php.exe"),
        "mariadb" => Some("bin/mariadbd.exe"),
        "node" => Some("node.exe"),
        "python" => Some("python.exe"),
        "ngrok" => Some("ngrok.exe"),
        "phpmyadmin" => Some("index.php"),
        "composer" => Some("composer.phar"),
        _ => None,
    }
}

/// Jumlah berkas `.so` di bawah folder `modules/`, termasuk subfolder.
/// Sama dengan `hitung_so_arsip`, yang juga menghitung dari subfolder mana pun:
/// kalau keduanya berbeda, paket utuh bisa ditolak "extraction stopped early".
fn jumlah_so_folder(dir: &Path) -> usize {
    fn jalan(dir: &Path, jumlah: &mut usize) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                jalan(&path, jumlah);
            } else if path
                .file_name()
                .map(|nama| nama.to_string_lossy().to_ascii_lowercase().ends_with(".so"))
                .unwrap_or(false)
            {
                *jumlah += 1;
            }
        }
    }
    let mut jumlah = 0;
    jalan(dir, &mut jumlah);
    jumlah
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FakeFetcher {
        payload: Vec<u8>,
        manifest: String,
        calls: std::cell::RefCell<Vec<String>>,
    }

    impl FakeFetcher {
        fn new(payload: Vec<u8>, manifest: &str) -> Self {
            Self {
                payload,
                manifest: manifest.to_string(),
                calls: std::cell::RefCell::new(Vec::new()),
            }
        }
    }

    impl Fetcher for FakeFetcher {
        fn fetch(&self, url: &str, dest: &Path) -> Result<()> {
            self.calls.borrow_mut().push(url.to_string());
            let mut file = File::create(dest).map_err(|e| Error::io(dest, e))?;
            file.write_all(&self.payload)
                .map_err(|e| Error::io(dest, e))?;
            Ok(())
        }

        fn fetch_text(&self, url: &str) -> Result<String> {
            self.calls.borrow_mut().push(url.to_string());
            Ok(self.manifest.clone())
        }
    }

    fn zip_bytes(entries: &[(&str, &str)]) -> Vec<u8> {
        let mut buffer = std::io::Cursor::new(Vec::new());
        {
            let mut writer = zip::ZipWriter::new(&mut buffer);
            let options = zip::write::SimpleFileOptions::default();
            for (name, content) in entries {
                writer.start_file(*name, options).expect("start_file");
                writer.write_all(content.as_bytes()).expect("tulis");
            }
            writer.finish().expect("finish");
        }
        buffer.into_inner()
    }

    fn component(
        url: &str,
        checksum: Option<&str>,
        install: InstallKind,
        prefix: Option<&str>,
    ) -> Component {
        Component {
            id: "uji".to_string(),
            display: "Uji".to_string(),
            kind: catalog::ComponentKind::Tool,
            version: "1.0.0".to_string(),
            url: url.to_string(),
            checksum_url: None,
            checksum: checksum.map(str::to_string),
            install,
            strip_prefix: prefix.map(str::to_string),
            homepage: "https://example.invalid".to_string(),
        }
    }

    /// Pengunduh yang menolak dipanggil: dipakai membuktikan arsip di cache
    /// benar-benar dipakai tanpa menyentuh jaringan.
    struct TanpaJaringan {
        calls: std::cell::RefCell<Vec<String>>,
    }

    impl Fetcher for TanpaJaringan {
        fn fetch(&self, url: &str, _dest: &Path) -> Result<()> {
            self.calls.borrow_mut().push(url.to_string());
            Err(Error::Download(format!("{url} tidak boleh diunduh")))
        }
        fn fetch_text(&self, url: &str) -> Result<String> {
            self.calls.borrow_mut().push(url.to_string());
            Err(Error::Download(format!("{url} tidak boleh diunduh")))
        }
    }

    /// Pengunduh yang menyambung ke berkas yang sudah ada, seperti curl -C -.
    struct Sambung {
        payload: Vec<u8>,
        calls: std::cell::RefCell<Vec<String>>,
        /// Panjang berkas tujuan saat fetch_resume dipanggil.
        dilihat: std::cell::RefCell<Vec<u64>>,
    }

    impl Sambung {
        fn new(payload: Vec<u8>) -> Self {
            Self {
                payload,
                calls: std::cell::RefCell::new(Vec::new()),
                dilihat: std::cell::RefCell::new(Vec::new()),
            }
        }
    }

    impl Fetcher for Sambung {
        fn fetch(&self, url: &str, dest: &Path) -> Result<()> {
            self.calls.borrow_mut().push(url.to_string());
            std::fs::write(dest, &self.payload).map_err(|e| Error::io(dest, e))
        }
        fn fetch_text(&self, _url: &str) -> Result<String> {
            Ok(String::new())
        }
        fn fetch_resume(&self, url: &str, dest: &Path) -> Result<()> {
            self.calls.borrow_mut().push(url.to_string());
            let sudah = std::fs::metadata(dest).map(|meta| meta.len()).unwrap_or(0);
            self.dilihat.borrow_mut().push(sudah);
            let sisa = if (sudah as usize) <= self.payload.len() {
                &self.payload[sudah as usize..]
            } else {
                &[][..]
            };
            let mut berkas = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(dest)
                .map_err(|e| Error::io(dest, e))?;
            berkas.write_all(sisa).map_err(|e| Error::io(dest, e))
        }
    }

    fn layout_uji(dir: &Path) -> Layout {
        let layout = Layout::new(dir);
        layout.ensure().expect("layout");
        layout
    }

    /// Arsip yang sudah ada di cache dipakai tanpa menyentuh jaringan, dan
    /// letaknya di folder data aplikasi, bukan di folder program.
    #[test]
    fn arsip_di_cache_dipakai_tanpa_jaringan() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = layout_uji(dir.path());
        let payload = zip_bytes(&[("app/file.txt", "isi")]);
        let hash = checksum::sha256_bytes(&payload);
        let cache = cache_arsip(&layout, "uji-1.0.0.zip");
        std::fs::create_dir_all(cache.parent().expect("induk")).expect("folder cache");
        std::fs::write(&cache, &payload).expect("tulis cache");

        assert!(
            cache.starts_with(layout.data()),
            "cache harus di folder data: {}",
            cache.display()
        );
        assert!(
            !cache.starts_with(layout.tmp()) && !cache.starts_with(layout.root().join("bin")),
            "cache tidak boleh di folder sementara atau folder program: {}",
            cache.display()
        );

        let fetcher = TanpaJaringan {
            calls: std::cell::RefCell::new(Vec::new()),
        };
        let comp = component(
            "https://example.invalid/uji-1.0.0.zip",
            Some(&hash),
            InstallKind::Zip,
            None,
        );
        let prepared = prepare_component(&comp, &layout, &fetcher).expect("cache dipakai");
        assert_eq!(prepared.path, cache);
        assert!(
            fetcher.calls.borrow().is_empty(),
            "tidak boleh ada unduhan: {:?}",
            fetcher.calls.borrow()
        );
    }

    /// Unduhan yang terputus disambung dari sisa berkas, bukan diulang dari
    /// nol, dan sisa itu ada di folder data.
    #[test]
    fn unduhan_terputus_dilanjutkan_bukan_diulang() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = layout_uji(dir.path());
        let payload = zip_bytes(&[("app/file.txt", "isi yang cukup panjang")]);
        let hash = checksum::sha256_bytes(&payload);
        let cache = cache_arsip(&layout, "uji-1.0.0.zip");
        std::fs::create_dir_all(cache.parent().expect("induk")).expect("folder cache");
        let sisa = berkas_sisa(&cache);
        std::fs::write(&sisa, &payload[..payload.len() / 2]).expect("sisa unduhan");

        let fetcher = Sambung::new(payload.clone());
        let comp = component(
            "https://example.invalid/uji-1.0.0.zip",
            Some(&hash),
            InstallKind::Zip,
            None,
        );
        let prepared = prepare_component(&comp, &layout, &fetcher).expect("sisa disambung");
        assert_eq!(prepared.path, cache);
        assert_eq!(
            fetcher.dilihat.borrow().as_slice(),
            &[(payload.len() / 2) as u64],
            "pengunduh harus menerima berkas sisa, bukan berkas kosong"
        );
        assert_eq!(std::fs::read(&cache).expect("cache"), payload);
        assert!(!sisa.exists(), "berkas sisa harus hilang sesudah lengkap");
    }

    /// Sisa unduhan yang isinya tidak cocok dengan checksum dibuang, bukan
    /// disambung, dan galatnya menyebut checksum.
    #[test]
    fn sisa_unduhan_yang_salah_dibuang() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = layout_uji(dir.path());
        let payload = zip_bytes(&[("app/file.txt", "isi")]);
        let hash = checksum::sha256_bytes(&payload);
        let cache = cache_arsip(&layout, "uji-1.0.0.zip");
        std::fs::create_dir_all(cache.parent().expect("induk")).expect("folder cache");
        let sisa = berkas_sisa(&cache);
        std::fs::write(&sisa, b"bukan isi arsip yang benar").expect("sisa salah");

        let fetcher = Sambung::new(payload.clone());
        let comp = component(
            "https://example.invalid/uji-1.0.0.zip",
            Some(&hash),
            InstallKind::Zip,
            None,
        );
        let pesan = prepare_component(&comp, &layout, &fetcher)
            .expect_err("hash salah harus gagal")
            .to_string();
        assert!(pesan.to_lowercase().contains("checksum"), "{pesan}");
        assert!(!sisa.exists(), "berkas sisa yang salah harus dibuang");
        assert!(!cache.exists(), "arsip yang salah tidak boleh masuk cache");
    }

    /// Pengunduh yang tidak bisa melanjutkan (curl keluar kode 33) membuat
    /// inti mengambil arsip dari awal, bukan gagal.
    struct TidakBisaLanjut {
        payload: Vec<u8>,
        jumlah_lanjut: std::cell::RefCell<usize>,
        jumlah_penuh: std::cell::RefCell<usize>,
    }

    impl Fetcher for TidakBisaLanjut {
        fn fetch(&self, _url: &str, dest: &Path) -> Result<()> {
            *self.jumlah_penuh.borrow_mut() += 1;
            std::fs::write(dest, &self.payload).map_err(|e| Error::io(dest, e))
        }
        fn fetch_text(&self, _url: &str) -> Result<String> {
            Ok(String::new())
        }
        fn fetch_resume(&self, url: &str, _dest: &Path) -> Result<()> {
            *self.jumlah_lanjut.borrow_mut() += 1;
            Err(Error::Download(format!(
                "download of {url} failed (exit status: 33): server does not support byte ranges"
            )))
        }
    }

    #[test]
    fn pengunduh_yang_tidak_bisa_lanjut_mengambil_ulang_dari_awal() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = layout_uji(dir.path());
        let payload = zip_bytes(&[("app/file.txt", "isi")]);
        let hash = checksum::sha256_bytes(&payload);
        let cache = cache_arsip(&layout, "uji-1.0.0.zip");
        std::fs::create_dir_all(cache.parent().expect("induk")).expect("folder cache");
        std::fs::write(berkas_sisa(&cache), &payload[..payload.len() / 2]).expect("sisa");
        let fetcher = TidakBisaLanjut {
            payload: payload.clone(),
            jumlah_lanjut: std::cell::RefCell::new(0),
            jumlah_penuh: std::cell::RefCell::new(0),
        };
        let comp = component(
            "https://example.invalid/uji-1.0.0.zip",
            Some(&hash),
            InstallKind::Zip,
            None,
        );
        let prepared = prepare_component(&comp, &layout, &fetcher).expect("ambil dari awal");
        assert_eq!(prepared.path, cache);
        assert_eq!(*fetcher.jumlah_lanjut.borrow(), 1);
        assert_eq!(*fetcher.jumlah_penuh.borrow(), 1);
        assert_eq!(std::fs::read(&cache).expect("cache"), payload);
    }

    /// Arsip di cache tetap ada sesudah dipasang, supaya pemasangan berikutnya
    /// (versi lain, atau pasang ulang) tidak mengunduh lagi.
    #[test]
    fn arsip_di_cache_tetap_ada_sesudah_dipasang() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = layout_uji(dir.path());
        let payload = zip_bytes(&[("app/file.txt", "isi")]);
        let hash = checksum::sha256_bytes(&payload);
        let fetcher = Sambung::new(payload.clone());
        let comp = component(
            "https://example.invalid/uji-1.0.0.zip",
            Some(&hash),
            InstallKind::Zip,
            None,
        );
        let prepared = prepare_component(&comp, &layout, &fetcher).expect("unduh");
        let cache = prepared.path.clone();
        assert!(cache.is_file());
        install_prepared(&comp, &layout, &prepared).expect("pasang");
        assert!(
            cache.is_file(),
            "arsip di cache tidak boleh dihapus sesudah dipasang"
        );
        assert!(layout.component_version_dir("uji", "1.0.0").is_dir());
    }

    #[test]
    fn arsip_yang_dipindahkan_vendor_diambil_dari_url_cadangan() {
        let dir = tempfile::tempdir().expect("tempdir");
        let payload = zip_bytes(&[("app/file.txt", "isi")]);
        // Fetcher yang menolak URL /releases/ tetapi menerima /releases/archives/.
        struct Pindah {
            payload: Vec<u8>,
            dicoba: std::cell::RefCell<Vec<String>>,
        }
        impl Fetcher for Pindah {
            fn fetch(&self, url: &str, dest: &Path) -> Result<()> {
                self.dicoba.borrow_mut().push(url.to_string());
                if !url.contains("/archives/") {
                    return Err(Error::Download(format!("download of {url} failed (404)")));
                }
                std::fs::write(dest, &self.payload).map_err(|e| Error::io(dest, e))
            }
            fn fetch_text(&self, _url: &str) -> Result<String> {
                Ok(String::new())
            }
        }
        let fetcher = Pindah {
            payload: payload.clone(),
            dicoba: std::cell::RefCell::new(Vec::new()),
        };
        let berkas = dir.path().join("arsip.zip");
        let comp = component(
            "https://example.invalid/downloads/releases/php-8.3.14-nts-Win32-vs16-x64.zip",
            Some(&"0".repeat(64)),
            InstallKind::Zip,
            None,
        );
        let url = ambil_arsip(&comp, &berkas, &fetcher).expect("cadangan dipakai");
        assert_eq!(
            url,
            "https://example.invalid/downloads/releases/archives/php-8.3.14-nts-Win32-vs16-x64.zip"
        );
        assert_eq!(fetcher.dicoba.borrow().len(), 2);
        assert!(berkas.is_file());
    }

    #[test]
    fn url_cadangan_hanya_untuk_folder_releases() {
        assert_eq!(
            url_cadangan("https://x/downloads/releases/a.zip").as_deref(),
            Some("https://x/downloads/releases/archives/a.zip")
        );
        assert_eq!(url_cadangan("https://x/downloads/other/a.zip"), None);
    }

    #[test]
    fn pasang_zip_dengan_checksum_benar() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        let payload = zip_bytes(&[("app/file.txt", "isi")]);
        let hash = {
            let path = dir.path().join("hash-input.bin");
            std::fs::write(&path, &payload).expect("tulis");
            checksum::sha256_file(&path).expect("hash")
        };
        let fetcher = FakeFetcher::new(payload, "");
        let comp = component(
            "https://example.invalid/app.zip",
            Some(&hash),
            InstallKind::Zip,
            Some("app"),
        );

        let report = install_component(&comp, &layout, &fetcher).expect("pasang");
        assert_eq!(report.files, 1);
        assert!(report.dir.join("file.txt").exists());
    }

    #[test]
    fn checksum_salah_membatalkan_pemasangan() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        let payload = zip_bytes(&[("app/file.txt", "isi")]);
        let fetcher = FakeFetcher::new(payload, "");
        let comp = component(
            "https://example.invalid/app.zip",
            Some(&"0".repeat(64)),
            InstallKind::Zip,
            None,
        );

        let result = install_component(&comp, &layout, &fetcher);
        assert!(matches!(result, Err(Error::ChecksumMismatch { .. })));
        assert!(!layout.component_version_dir("uji", "1.0.0").exists());
    }

    #[test]
    fn tanpa_checksum_ditolak() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        let fetcher = FakeFetcher::new(zip_bytes(&[]), "");
        let comp = component(
            "https://example.invalid/app.zip",
            None,
            InstallKind::Zip,
            None,
        );
        let result = install_component(&comp, &layout, &fetcher);
        assert!(matches!(result, Err(Error::ChecksumMissing(_))));
    }

    #[test]
    fn checksum_dari_berkas_resmi_vendor() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        let payload = zip_bytes(&[("app/file.txt", "isi")]);
        let hash = {
            let path = dir.path().join("hash-input2.bin");
            std::fs::write(&path, &payload).expect("tulis");
            checksum::sha256_file(&path).expect("hash")
        };
        let manifest = format!("{hash}  app.zip\n");
        let fetcher = FakeFetcher::new(payload, &manifest);
        let mut comp = component(
            "https://example.invalid/app.zip",
            None,
            InstallKind::Zip,
            Some("app"),
        );
        comp.checksum_url = Some("https://example.invalid/app.zip.sha256".to_string());

        let report = install_component(&comp, &layout, &fetcher).expect("pasang");
        assert_eq!(report.checksum, hash);
    }

    #[test]
    fn zip_dengan_path_berbahaya_ditolak() {
        let dir = tempfile::tempdir().expect("tempdir");
        let archive = dir.path().join("jahat.zip");
        std::fs::write(&archive, zip_bytes(&[("../keluar.txt", "x")])).expect("tulis");
        let dest = dir.path().join("keluar");
        let result = extract_zip(&archive, &dest);
        assert!(matches!(result, Err(Error::Archive { .. })));
        assert!(!dir.path().join("keluar.txt").exists());
    }

    #[test]
    fn ekstrak_tar_gz() {
        let dir = tempfile::tempdir().expect("tempdir");
        let archive = dir.path().join("contoh.tar.gz");
        {
            let file = File::create(&archive).expect("buat");
            let encoder = flate2::write::GzEncoder::new(file, flate2::Compression::fast());
            let mut builder = tar::Builder::new(encoder);
            let mut header = tar::Header::new_gnu();
            let data = b"isi tar";
            header.set_size(data.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            builder
                .append_data(&mut header, "folder/file.txt", &data[..])
                .expect("append");
            builder.finish().expect("finish");
        }
        let dest = dir.path().join("hasil");
        let count = extract_tar_gz(&archive, &dest).expect("ekstrak");
        assert_eq!(count, 1);
        assert!(dest.join("folder").join("file.txt").exists());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn gagal_menyalin_tidak_meninggalkan_komponen_setengah_jadi() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        layout.ensure().expect("ensure");
        // Folder tmp di filesystem lain, supaya rename lintas device gagal dan
        // jalur salin yang dulu bisa berhenti di tengah benar-benar dipakai.
        std::fs::remove_dir_all(layout.tmp()).expect("hapus tmp");
        std::os::unix::fs::symlink("/dev/shm", layout.tmp()).expect("symlink tmp");

        let payload = {
            let mut buffer = Vec::new();
            {
                let encoder =
                    flate2::write::GzEncoder::new(&mut buffer, flate2::Compression::fast());
                let mut builder = tar::Builder::new(encoder);
                for (nama, data, mode) in [
                    ("app/awal.txt", &b"satu"[..], 0o644u32),
                    ("app/terkunci.txt", &b"dua"[..], 0o000u32),
                ] {
                    let mut header = tar::Header::new_gnu();
                    header.set_size(data.len() as u64);
                    header.set_mode(mode);
                    header.set_cksum();
                    builder
                        .append_data(&mut header, nama, data)
                        .expect("append");
                }
                builder.finish().expect("finish");
            }
            buffer
        };
        let hash = {
            let path = dir.path().join("hash-tar.bin");
            std::fs::write(&path, &payload).expect("tulis");
            checksum::sha256_file(&path).expect("hash")
        };
        let fetcher = FakeFetcher::new(payload, "");
        let comp = component(
            "https://example.invalid/app.tar.gz",
            Some(&hash),
            InstallKind::TarGz,
            Some("app"),
        );

        let result = install_component(&comp, &layout, &fetcher);
        let _ = std::fs::remove_dir_all(layout.tmp().join("ekstrak-uji-1.0.0"));

        assert!(
            result.is_err(),
            "penyalinan yang gagal di tengah harus menjadi galat"
        );
        assert!(
            !layout.component_version_dir("uji", "1.0.0").exists(),
            "komponen setengah jadi tidak boleh memakai nama akhir"
        );
        let sisa: Vec<String> = std::fs::read_dir(layout.component_dir("uji"))
            .map(|entries| {
                entries
                    .filter_map(|entry| entry.ok())
                    .map(|entry| entry.file_name().to_string_lossy().to_string())
                    .collect()
            })
            .unwrap_or_default();
        assert!(
            sisa.iter().all(|nama| !nama.contains("part")),
            "sisa berkas sementara tidak dibersihkan: {sisa:?}"
        );
    }
    #[test]
    fn tar_dengan_symlink_ditolak() {
        let dir = tempfile::tempdir().expect("tempdir");
        let archive = dir.path().join("tautan.tar.gz");
        {
            let file = File::create(&archive).expect("buat");
            let encoder = flate2::write::GzEncoder::new(file, flate2::Compression::fast());
            let mut builder = tar::Builder::new(encoder);
            let mut header = tar::Header::new_gnu();
            header.set_entry_type(tar::EntryType::Symlink);
            header.set_size(0);
            header.set_mode(0o777);
            builder
                .append_link(&mut header, "keluar", "/etc/passwd")
                .expect("append link");
            builder.finish().expect("finish");
        }
        let dest = dir.path().join("hasil");

        let result = extract_tar_gz(&archive, &dest);
        assert!(
            matches!(result, Err(Error::Archive { .. })),
            "entri symlink harus ditolak: {result:?}"
        );
        assert!(!dest.join("keluar").exists());
    }

    #[test]
    fn ekstraksi_gagal_membersihkan_sisa_sementara() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        let payload = zip_bytes(&[("../keluar.txt", "x")]);
        let hash = {
            let path = dir.path().join("hash-zip.bin");
            std::fs::write(&path, &payload).expect("tulis");
            checksum::sha256_file(&path).expect("hash")
        };
        let fetcher = FakeFetcher::new(payload, "");
        let comp = component(
            "https://example.invalid/app.zip",
            Some(&hash),
            InstallKind::Zip,
            None,
        );

        let result = install_component(&comp, &layout, &fetcher);
        assert!(result.is_err(), "arsip dengan path berbahaya harus ditolak");
        assert!(
            !layout.tmp().join("ekstrak-uji-1.0.0").exists(),
            "folder ekstrak harus dibersihkan"
        );
        assert!(
            !layout.tmp().join("uji-1.0.0-app.zip").exists(),
            "arsip unduhan harus dibersihkan"
        );
        assert!(!layout.component_version_dir("uji", "1.0.0").exists());
    }

    /// Pengunduh hanya menerima https ke host publik, dan argumen curl yang
    /// benar-benar dijalankan memuat pembatas skema serta batas pengalihan.
    #[cfg(unix)]
    #[test]
    fn unduhan_hanya_https_dan_argumen_curl_dibatasi() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().expect("tempdir");
        let catatan = dir.path().join("argumen.txt");
        let curl = dir.path().join("curl-tiruan");
        std::fs::write(
            &curl,
            format!(
                "#!/bin/sh\nprintf '%s\\n' \"$@\" > {}\nexit 0\n",
                catatan.display()
            ),
        )
        .expect("tulis curl tiruan");
        std::fs::set_permissions(&curl, std::fs::Permissions::from_mode(0o755)).expect("chmod");

        let tujuan = dir.path().join("unduhan.zip");
        let fetcher = CurlFetcher::with_program(&curl);
        fetcher
            .fetch(
                "https://nodejs.org/dist/v22.11.0/node-v22.11.0-win-x64.zip",
                &tujuan,
            )
            .expect("unduhan https ke host publik harus jalan");
        let argumen = std::fs::read_to_string(&catatan).expect("argumen");
        let baris: Vec<&str> = argumen.lines().collect();
        assert!(baris.contains(&"--proto"), "harus ada --proto: {baris:?}");
        assert!(
            baris.contains(&"=https"),
            "skema dibatasi ke https: {baris:?}"
        );
        assert!(
            baris.contains(&"--proto-redir"),
            "pengalihan dibatasi: {baris:?}"
        );
        assert!(
            baris.contains(&"--max-redirs"),
            "jumlah pengalihan dibatasi: {baris:?}"
        );
        assert!(baris.contains(&"5"), "batas pengalihan 5: {baris:?}");
        assert!(
            baris.contains(&"https://nodejs.org/dist/v22.11.0/node-v22.11.0-win-x64.zip"),
            "alamat asli tetap diteruskan: {baris:?}"
        );

        // Alamat yang tidak boleh: skema lain, http, dan alamat dalam jaringan.
        for ditolak in [
            "file:///etc/passwd",
            "ftp://example.com/komponen.zip",
            "http://nodejs.org/dist/x.zip",
            "https://127.0.0.1/komponen.zip",
            "https://localhost/komponen.zip",
            "https://[::1]/komponen.zip",
            "https://192.168.1.10/komponen.zip",
            "https://10.0.0.5/komponen.zip",
            "https://169.254.1.1/komponen.zip",
        ] {
            assert!(periksa_url(ditolak).is_err(), "{ditolak} harus ditolak");
            assert!(
                fetcher.fetch(ditolak, &tujuan).is_err(),
                "{ditolak} tidak boleh sampai ke curl"
            );
        }
        // Alamat publik yang sah tetap diterima.
        assert!(periksa_url("https://github.com/x/y.zip").is_ok());
        assert!(periksa_url("https://nodejs.org/dist/v22.11.0/x.zip").is_ok());
    }
}
