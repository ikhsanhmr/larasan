//! Paket hosting: satu zip berisi berkas situs dan `database.sql` yang siap
//! diunggah ke hosting Linux.
//!
//! Yang membuat paket ini berguna bukan zipping-nya, melainkan tiga hal yang
//! biasanya baru ketahuan setelah unggahan gagal:
//!
//! 1. Berkas yang tidak boleh ikut: `.env` (kata sandi database), `.git`,
//!    `node_modules`. Paket yang memuatnya membocorkan rahasia ke server orang
//!    lain, jadi berkas itu dilewati dan jumlahnya dilaporkan.
//! 2. Dump database yang bisa diimpor di hosting mana pun: `CREATE DATABASE`,
//!    `USE`, dan `DEFINER=` dibuang, collation khusus MySQL 8 diganti, karena
//!    ketiganya ditolak atau gagal di paket hosting biasa.
//! 3. Alamat lokal diganti alamat hosting, termasuk di dalam nilai serial
//!    WordPress. Nilai serial menyimpan panjang isinya, jadi penggantian biasa
//!    merusak datanya: panjangnya ikut dihitung ulang di sini.
//!
//! Batas ukuran disengaja. Paket yang setengah jadi lebih berbahaya daripada
//! tidak ada paket, jadi batas yang terlampaui menjadi galat, bukan pemotongan
//! diam-diam.

use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

/// Batas jumlah berkas dalam satu paket.
pub const BATAS_BERKAS: usize = 20_000;
/// Batas jumlah byte berkas (sebelum dikompres).
pub const BATAS_BYTE: u64 = 512 * 1024 * 1024;
/// Batas ukuran dump SQL yang boleh disertakan.
pub const BATAS_SQL: u64 = 256 * 1024 * 1024;
/// Folder tempat berkas situs di dalam zip.
pub const FOLDER_BERKAS: &str = "files";
/// Nama berkas dump di dalam zip.
pub const NAMA_SQL: &str = "database.sql";
/// Nama petunjuk unggah di dalam zip.
pub const NAMA_README: &str = "README-HOSTING.md";

/// Folder yang tidak pernah ikut ke dalam paket.
const FOLDER_DILEWATI: &[&str] = &[".git", "node_modules", ".idea", ".vscode", ".svn", "target"];

/// Opsi satu kali pembuatan paket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Opsi {
    /// Alamat situs di komputer ini, mis. `http://toko.test`. Skema `http`
    /// dan `https` untuk host yang sama ikut diganti.
    pub url_lokal: Vec<String>,
    /// Alamat situs di hosting, mis. `https://toko.example.com`.
    pub url_live: String,
    /// Dump SQL yang ikut disertakan, kalau ada.
    pub sql: Option<PathBuf>,
}

/// Hasil satu kali pembuatan paket.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Laporan {
    pub zip: PathBuf,
    pub berkas: usize,
    pub byte_berkas: u64,
    pub byte_zip: u64,
    /// Jumlah berkas yang sengaja tidak disertakan (`.env`, `.git`,
    /// `node_modules`, catatan Larasan).
    pub dilewati: usize,
    pub sql: bool,
    /// Jumlah penggantian alamat lokal menjadi alamat hosting.
    pub penggantian: usize,
}

impl Laporan {
    /// Satu kalimat untuk pengguna, dalam bahasa aplikasi.
    pub fn ringkas(&self) -> String {
        let sql = if self.sql {
            format!(
                ", {NAMA_SQL} included, {} address(es) replaced",
                self.penggantian
            )
        } else {
            ", no database dump".to_string()
        };
        format!(
            "{} file(s), {} left out{sql}: {}",
            self.berkas,
            self.dilewati,
            self.zip.display()
        )
    }
}

/// Membuat paket hosting untuk satu folder situs.
pub fn buat(proyek: &Path, keluar: &Path, opsi: &Opsi) -> Result<Laporan> {
    let url_live = rapikan_url_live(&opsi.url_live)?;
    let meta = std::fs::symlink_metadata(proyek).map_err(|err| Error::io(proyek, err))?;
    if !meta.is_dir() || meta.file_type().is_symlink() {
        return Err(Error::config(format!(
            "{} is not a site folder",
            proyek.display()
        )));
    }
    let mut berkas: Vec<PathBuf> = Vec::new();
    let mut dilewati = 0usize;
    telusuri(proyek, 0, &mut berkas, &mut dilewati)?;
    berkas.sort();
    if berkas.is_empty() {
        return Err(Error::config(format!(
            "{} has no file to put in the package",
            proyek.display()
        )));
    }
    if berkas.len() > BATAS_BERKAS {
        return Err(Error::config(format!(
            "this site has {} files, more than the {BATAS_BERKAS} a package may hold",
            berkas.len()
        )));
    }
    let mut byte_berkas = 0u64;
    for path in &berkas {
        byte_berkas += std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        if byte_berkas > BATAS_BYTE {
            return Err(Error::config(format!(
                "this site is larger than the {} MB a package may hold",
                BATAS_BYTE / (1024 * 1024)
            )));
        }
    }
    // Dump dibaca dan dirapikan sebelum zip dibuka: kalau dump-nya tidak
    // terbaca, tidak boleh ada zip setengah jadi yang tertinggal.
    let sql_terbaca = match &opsi.sql {
        Some(path) => {
            let meta = std::fs::metadata(path).map_err(|err| Error::io(path, err))?;
            if !meta.is_file() {
                return Err(Error::config(format!("{} is not a file", path.display())));
            }
            if meta.len() > BATAS_SQL {
                return Err(Error::config(format!(
                    "{} is larger than the {} MB a dump may be",
                    path.display(),
                    BATAS_SQL / (1024 * 1024)
                )));
            }
            let isi = std::fs::read(path).map_err(|err| Error::io(path, err))?;
            Some(rapikan_sql(&isi, &opsi.url_lokal, &url_live))
        }
        None => None,
    };
    if let Some(induk) = keluar.parent() {
        std::fs::create_dir_all(induk).map_err(|err| Error::io(induk, err))?;
    }
    let berkas_keluar = std::fs::File::create(keluar).map_err(|err| Error::io(keluar, err))?;
    let mut zip = zip::ZipWriter::new(berkas_keluar);
    let opsi_zip = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    let mut penggantian = 0usize;
    for path in &berkas {
        let nama = format!("{FOLDER_BERKAS}/{}", relatif_ke(proyek, path));
        zip.start_file(nama, opsi_zip)
            .map_err(|err| Error::Archive {
                path: keluar.to_path_buf(),
                reason: err.to_string(),
            })?;
        let mut sumber = std::fs::File::open(path).map_err(|err| Error::io(path, err))?;
        std::io::copy(&mut sumber, &mut zip).map_err(|err| Error::io(path, err))?;
    }
    if let Some(sql) = &sql_terbaca {
        penggantian = sql.penggantian;
        zip.start_file(NAMA_SQL, opsi_zip)
            .map_err(|err| Error::Archive {
                path: keluar.to_path_buf(),
                reason: err.to_string(),
            })?;
        zip.write_all(&sql.data)
            .map_err(|err| Error::io(keluar, err))?;
    }
    let petunjuk = petunjuk_unggah(
        proyek,
        &url_live,
        berkas.len(),
        dilewati,
        sql_terbaca.as_ref(),
    );
    zip.start_file(NAMA_README, opsi_zip)
        .map_err(|err| Error::Archive {
            path: keluar.to_path_buf(),
            reason: err.to_string(),
        })?;
    zip.write_all(petunjuk.as_bytes())
        .map_err(|err| Error::io(keluar, err))?;
    zip.finish().map_err(|err| Error::Archive {
        path: keluar.to_path_buf(),
        reason: err.to_string(),
    })?;
    let byte_zip = std::fs::metadata(keluar).map(|m| m.len()).unwrap_or(0);
    Ok(Laporan {
        zip: keluar.to_path_buf(),
        berkas: berkas.len(),
        byte_berkas,
        byte_zip,
        dilewati,
        sql: sql_terbaca.is_some(),
        penggantian,
    })
}

/// Nama berkas paket untuk satu situs, memakai waktu UTC supaya tidak pernah
/// menimpa paket sebelumnya.
pub fn nama_paket(nama_situs: &str, epoch_detik: u64) -> String {
    let (tahun, bulan, hari, jam, menit, detik) = bagian_waktu(epoch_detik);
    format!("{nama_situs}-hosting-{tahun}{bulan:02}{hari:02}-{jam:02}{menit:02}{detik:02}.zip")
}

/// Alamat hosting yang sah: `http://` atau `https://`, ada host, tanpa garis
/// miring di akhir. Garis miring di akhir dibuang karena alamat ini dipakai
/// untuk mengganti alamat lokal di dalam dump.
pub fn rapikan_url_live(url: &str) -> Result<String> {
    let teks = url.trim().trim_end_matches('/');
    if teks.is_empty() {
        return Err(Error::config(
            "the live address is empty: fill it in first".to_string(),
        ));
    }
    let rendah = teks.to_ascii_lowercase();
    if !rendah.starts_with("http://") && !rendah.starts_with("https://") {
        return Err(Error::config(
            "the live address must start with http:// or https://".to_string(),
        ));
    }
    let sisa = teks.split_once("://").map(|(_, sisa)| sisa).unwrap_or("");
    if sisa.is_empty() || sisa.starts_with('/') || sisa.contains(' ') {
        return Err(Error::config(format!("{teks} is not a web address")));
    }
    Ok(teks.to_string())
}

fn telusuri(
    folder: &Path,
    dalam: usize,
    hasil: &mut Vec<PathBuf>,
    dilewati: &mut usize,
) -> Result<()> {
    if dalam > 24 {
        return Ok(());
    }
    let isi = std::fs::read_dir(folder).map_err(|err| Error::io(folder, err))?;
    for entri in isi {
        let entri = entri.map_err(|err| Error::io(folder, err))?;
        let path = entri.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            // Symlink tidak diikuti: isinya bisa berada di luar folder situs,
            // dan paket ini bukan alat untuk mengirim berkas mana pun.
            *dilewati += 1;
            continue;
        }
        let nama = entri.file_name().to_string_lossy().to_string();
        if meta.is_dir() {
            if FOLDER_DILEWATI.contains(&nama.to_lowercase().as_str()) {
                *dilewati += 1;
                continue;
            }
            telusuri(&path, dalam + 1, hasil, dilewati)?;
            continue;
        }
        if !meta.is_file() {
            continue;
        }
        if nama_tidak_ikut(&nama) {
            *dilewati += 1;
            continue;
        }
        hasil.push(path);
    }
    Ok(())
}

/// Berkas yang tidak boleh ikut ke hosting.
fn nama_tidak_ikut(nama: &str) -> bool {
    if nama == ".larasan-notes.txt" {
        return true;
    }
    // `.env` memuat kata sandi database dan kunci aplikasi. `.env.example`
    // justru berguna di server, jadi berkas itu tetap ikut.
    if nama == ".env" {
        return true;
    }
    nama.starts_with(".env.") && nama != ".env.example"
}

fn relatif_ke(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .components()
        .map(|bagian| bagian.as_os_str().to_string_lossy().to_string())
        .collect::<Vec<_>>()
        .join("/")
}

fn petunjuk_unggah(
    proyek: &Path,
    url_live: &str,
    berkas: usize,
    dilewati: usize,
    sql: Option<&HasilSql>,
) -> String {
    let nama = proyek
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "site".to_string());
    let mut teks = String::new();
    teks.push_str(&format!("# {nama}: hosting package\n\n"));
    teks.push_str(&format!(
        "This zip holds {berkas} project file(s) in `{FOLDER_BERKAS}/`, prepared for {url_live}.\n\n"
    ));
    teks.push_str("## Steps\n\n");
    teks.push_str(&format!(
        "1. Upload the contents of `{FOLDER_BERKAS}/` into the hosting account (usually `public_html/`).\n"
    ));
    teks.push_str(
        "2. If the project has a `public/` folder (Laravel, Symfony), upload its contents as the\n   web root and keep the rest of the files one folder above it.\n",
    );
    if sql.is_some() {
        teks.push_str(&format!(
            "3. Import `{NAMA_SQL}` with phpMyAdmin on the hosting panel.\n"
        ));
        teks.push_str(
            "4. Copy the database name, user and password from the panel into `.env` on the server\n   (this package has no `.env`).\n",
        );
    } else {
        teks.push_str("3. Create the database on the panel and import your own dump.\n");
    }
    teks.push_str("\n## What was left out\n\n");
    teks.push_str(&format!(
        "- {dilewati} item(s): `.env` (database password), `.git`, `node_modules`, and Larasan site notes.\n"
    ));
    if let Some(sql) = sql {
        if sql.baris_dibuang > 0 {
            teks.push_str(&format!(
                "- {0} line(s) with `CREATE DATABASE` or `USE` were removed from the dump.\n",
                sql.baris_dibuang
            ));
        }
        if sql.definer_dibuang > 0 {
            teks.push_str(&format!(
                "- {0} `DEFINER=` clause(s) were removed, because a shared host has no such user.\n",
                sql.definer_dibuang
            ));
        }
        if sql.collation_diganti > 0 {
            teks.push_str(&format!(
                "- {0} MySQL 8 only collation(s) were changed to `utf8mb4_unicode_ci`.\n",
                sql.collation_diganti
            ));
        }
        teks.push_str(&format!(
            "- {0} local address(es) were replaced with {url_live}, serialized WordPress values included.\n",
            sql.penggantian
        ));
    }
    teks.push_str(
        "\n## Before you upload\n\nRun Check for Linux in Larasan: a file name whose letters have the wrong case\nworks on Windows and gives 404 on the server.\n",
    );
    teks
}

/// Hasil perapian satu dump SQL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HasilSql {
    pub data: Vec<u8>,
    pub penggantian: usize,
    pub baris_dibuang: usize,
    pub definer_dibuang: usize,
    pub collation_diganti: usize,
}

/// Merapikan dump supaya bisa diimpor di hosting biasa.
pub fn rapikan_sql(masukan: &[u8], url_lokal: &[String], url_live: &str) -> HasilSql {
    let (tanpa_baris, baris_dibuang) = buang_baris_database(masukan);
    let (tanpa_definer, definer_dibuang) = buang_definer(&tanpa_baris);
    let (tanpa_collation, collation_diganti) = ganti_collation(&tanpa_definer);
    let pasangan = pasangan_url(url_lokal, url_live);
    let (setelah_serial, satu) = ganti_dalam_serial(&tanpa_collation, &pasangan);
    let (akhir, dua) = ganti_bytes(&setelah_serial, &pasangan);
    HasilSql {
        data: akhir,
        penggantian: satu + dua,
        baris_dibuang,
        definer_dibuang,
        collation_diganti,
    }
}

fn buang_baris_database(data: &[u8]) -> (Vec<u8>, usize) {
    let mut hasil: Vec<u8> = Vec::with_capacity(data.len());
    let mut dibuang = 0usize;
    let mut mulai = 0usize;
    while mulai <= data.len() {
        let akhir = match data[mulai..].iter().position(|b| *b == b'\n') {
            Some(pos) => mulai + pos + 1,
            None => data.len(),
        };
        let baris = &data[mulai..akhir];
        let teks = String::from_utf8_lossy(baris);
        let bersih = teks.trim_start().to_ascii_lowercase();
        // `CREATE DATABASE` dan `USE` ditolak paket hosting biasa: nama
        // database di sana sudah ditentukan panel, bukan oleh dump.
        let buang = bersih.starts_with("create database")
            || bersih.starts_with("use ")
            || bersih.starts_with("use `");
        if buang {
            dibuang += 1;
        } else {
            hasil.extend_from_slice(baris);
        }
        if akhir >= data.len() {
            break;
        }
        mulai = akhir;
    }
    (hasil, dibuang)
}

fn buang_definer(data: &[u8]) -> (Vec<u8>, usize) {
    let jarum = b"definer=";
    let mut hasil: Vec<u8> = Vec::with_capacity(data.len());
    let mut dibuang = 0usize;
    let mut posisi = 0usize;
    while posisi < data.len() {
        let sisa = &data[posisi..];
        if sisa.len() >= jarum.len() && sisa[..jarum.len()].eq_ignore_ascii_case(jarum) {
            let mut akhir = posisi + jarum.len();
            while akhir < data.len() {
                let b = data[akhir];
                if b == b' ' || b == b'\t' || b == b'\n' || b == b'\r' {
                    break;
                }
                if b == b'*' && akhir + 1 < data.len() && data[akhir + 1] == b'/' {
                    break;
                }
                akhir += 1;
            }
            posisi = akhir;
            dibuang += 1;
            continue;
        }
        hasil.push(data[posisi]);
        posisi += 1;
    }
    (hasil, dibuang)
}

fn ganti_collation(data: &[u8]) -> (Vec<u8>, usize) {
    let jarum = b"utf8mb4_0900";
    let mut hasil: Vec<u8> = Vec::with_capacity(data.len());
    let mut diganti = 0usize;
    let mut posisi = 0usize;
    while posisi < data.len() {
        let sisa = &data[posisi..];
        if sisa.len() >= jarum.len() && sisa[..jarum.len()].eq_ignore_ascii_case(jarum) {
            let mut akhir = posisi + jarum.len();
            while akhir < data.len() && (data[akhir].is_ascii_alphanumeric() || data[akhir] == b'_')
            {
                akhir += 1;
            }
            hasil.extend_from_slice(b"utf8mb4_unicode_ci");
            posisi = akhir;
            diganti += 1;
            continue;
        }
        hasil.push(data[posisi]);
        posisi += 1;
    }
    (hasil, diganti)
}

/// Pasangan alamat lokal dan alamat hosting, yang terpanjang lebih dulu supaya
/// alamat yang lebih panjang tidak terpotong oleh yang lebih pendek.
fn pasangan_url(url_lokal: &[String], url_live: &str) -> Vec<(Vec<u8>, Vec<u8>)> {
    let mut pasangan: Vec<(String, String)> = Vec::new();
    let live = url_live.trim_end_matches('/').to_string();
    for lokal in url_lokal {
        let bersih = lokal.trim().trim_end_matches('/');
        if bersih.is_empty() || bersih == live {
            continue;
        }
        pasangan.push((bersih.to_string(), live.clone()));
        // Host yang sama dengan skema lain juga diganti: situs lokal yang
        // memakai HTTPS tetap punya tautan http:// di dump-nya.
        if let Some((_, sisa)) = bersih.split_once("://") {
            for skema in ["http://", "https://"] {
                let alamat = format!("{skema}{sisa}");
                if alamat != bersih {
                    pasangan.push((alamat, live.clone()));
                }
            }
        }
    }
    pasangan.sort_by_key(|a| std::cmp::Reverse(a.0.len()));
    pasangan.dedup_by(|a, b| a.0 == b.0);
    pasangan
        .into_iter()
        .map(|(dari, ke)| (dari.into_bytes(), ke.into_bytes()))
        .collect()
}

/// Penggantian di dalam nilai serial PHP, dengan panjang yang ikut dihitung
/// ulang. Tanpa ini, nilai serial WordPress yang alamatnya berubah menjadi
/// rusak dan dibuang diam-diam saat dibaca.
fn ganti_dalam_serial(data: &[u8], pasangan: &[(Vec<u8>, Vec<u8>)]) -> (Vec<u8>, usize) {
    if pasangan.is_empty() {
        return (data.to_vec(), 0);
    }
    let mut hasil: Vec<u8> = Vec::with_capacity(data.len());
    let mut posisi = 0usize;
    let mut jumlah = 0usize;
    while posisi < data.len() {
        if data[posisi] == b's'
            && posisi + 2 < data.len()
            && data[posisi + 1] == b':'
            && data[posisi + 2].is_ascii_digit()
        {
            let mut akhir_angka = posisi + 2;
            while akhir_angka < data.len() && data[akhir_angka].is_ascii_digit() {
                akhir_angka += 1;
            }
            let panjang_teks = String::from_utf8_lossy(&data[posisi + 2..akhir_angka]).to_string();
            let panjang: usize = panjang_teks.parse().unwrap_or(0);
            let tanda = akhir_angka + 1;
            if panjang > 0
                && panjang <= 64 * 1024 * 1024
                && akhir_angka < data.len()
                && data[akhir_angka] == b':'
                && tanda < data.len()
                && data[tanda] == b'"'
            {
                let mulai_isi = tanda + 1;
                let akhir_isi = mulai_isi + panjang;
                if akhir_isi + 1 < data.len()
                    && data[akhir_isi] == b'"'
                    && data[akhir_isi + 1] == b';'
                {
                    let (isi_baru, hitung) = ganti_bytes(&data[mulai_isi..akhir_isi], pasangan);
                    jumlah += hitung;
                    hasil.extend_from_slice(format!("s:{}:\"", isi_baru.len()).as_bytes());
                    hasil.extend_from_slice(&isi_baru);
                    hasil.extend_from_slice(b"\";");
                    posisi = akhir_isi + 2;
                    continue;
                }
            }
        }
        hasil.push(data[posisi]);
        posisi += 1;
    }
    (hasil, jumlah)
}

fn ganti_bytes(data: &[u8], pasangan: &[(Vec<u8>, Vec<u8>)]) -> (Vec<u8>, usize) {
    let mut hasil: Vec<u8> = Vec::with_capacity(data.len());
    let mut posisi = 0usize;
    let mut jumlah = 0usize;
    'luar: while posisi < data.len() {
        for (dari, ke) in pasangan {
            if !dari.is_empty() && data[posisi..].starts_with(dari) {
                hasil.extend_from_slice(ke);
                posisi += dari.len();
                jumlah += 1;
                continue 'luar;
            }
        }
        hasil.push(data[posisi]);
        posisi += 1;
    }
    (hasil, jumlah)
}

fn bagian_waktu(epoch_detik: u64) -> (i64, u32, u32, u32, u32, u32) {
    let hari = (epoch_detik / 86_400) as i64;
    let sisa = (epoch_detik % 86_400) as u32;
    // Algoritma tanggal sipil dari hari sejak 1970-01-01 (Howard Hinnant):
    // tidak butuh crate tanggal, dan hasilnya bisa dites.
    let z = hari + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let tahun = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let hari_bulan = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let bulan = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let tahun = if bulan <= 2 { tahun + 1 } else { tahun };
    (
        tahun,
        bulan,
        hari_bulan,
        sisa / 3600,
        (sisa % 3600) / 60,
        sisa % 60,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    fn tulis(folder: &Path, jalur: &str, isi: &[u8]) {
        let path = folder.join(jalur);
        if let Some(induk) = path.parent() {
            std::fs::create_dir_all(induk).expect("folder");
        }
        std::fs::write(path, isi).expect("tulis berkas");
    }

    fn isi_zip(path: &Path) -> Vec<String> {
        let berkas = std::fs::File::open(path).expect("buka zip");
        let mut zip = zip::ZipArchive::new(std::io::BufReader::new(berkas)).expect("zip");
        let mut nama: Vec<String> = Vec::new();
        for i in 0..zip.len() {
            nama.push(zip.by_index(i).expect("entri").name().to_string());
        }
        nama
    }

    fn baca_dari_zip(path: &Path, nama: &str) -> String {
        let berkas = std::fs::File::open(path).expect("buka zip");
        let mut zip = zip::ZipArchive::new(std::io::BufReader::new(berkas)).expect("zip");
        let mut entri = zip.by_name(nama).expect("entri ada");
        let mut teks = String::new();
        entri.read_to_string(&mut teks).expect("baca entri");
        teks
    }

    fn opsi(live: &str) -> Opsi {
        Opsi {
            url_lokal: vec!["http://toko.test".to_string()],
            url_live: live.to_string(),
            sql: None,
        }
    }

    #[test]
    fn paket_memuat_berkas_di_folder_files_dan_petunjuk_unggah() {
        let dir = tempfile::tempdir().expect("tempdir");
        tulis(dir.path(), "index.php", b"<?php echo 'halo';");
        tulis(dir.path(), "public/style.css", b"body{}");
        let keluar = dir.path().join("keluar/paket.zip");
        let laporan = buat(dir.path(), &keluar, &opsi("https://toko.example.com")).expect("paket");
        assert_eq!(laporan.berkas, 2);
        assert!(!laporan.sql);
        let nama = isi_zip(&keluar);
        assert!(nama.contains(&"files/index.php".to_string()), "{nama:?}");
        assert!(
            nama.contains(&"files/public/style.css".to_string()),
            "{nama:?}"
        );
        assert!(nama.contains(&NAMA_README.to_string()));
        let petunjuk = baca_dari_zip(&keluar, NAMA_README);
        assert!(petunjuk.contains("https://toko.example.com"));
        assert!(petunjuk.contains("Check for Linux"));
    }

    #[test]
    fn env_git_dan_node_modules_tidak_ikut() {
        let dir = tempfile::tempdir().expect("tempdir");
        tulis(dir.path(), "index.php", b"<?php");
        tulis(dir.path(), ".env", b"DB_PASSWORD=rahasia");
        tulis(dir.path(), ".env.local", b"DB_PASSWORD=rahasia");
        tulis(dir.path(), ".env.example", b"DB_PASSWORD=");
        tulis(dir.path(), ".git/config", b"[core]");
        tulis(dir.path(), "node_modules/x/index.js", b"1");
        tulis(dir.path(), ".larasan-notes.txt", b"catatan");
        let keluar = dir.path().join("paket.zip");
        let laporan = buat(dir.path(), &keluar, &opsi("https://toko.example.com")).expect("paket");
        let nama = isi_zip(&keluar);
        assert!(!nama.iter().any(|n| n.contains(".env\"")), "{nama:?}");
        assert!(!nama.iter().any(|n| n.ends_with("/.env")), "{nama:?}");
        assert!(!nama.iter().any(|n| n.contains(".env.local")), "{nama:?}");
        assert!(!nama.iter().any(|n| n.contains(".git/")), "{nama:?}");
        assert!(!nama.iter().any(|n| n.contains("node_modules")), "{nama:?}");
        assert!(
            !nama.iter().any(|n| n.contains(".larasan-notes")),
            "{nama:?}"
        );
        assert!(nama.contains(&"files/.env.example".to_string()), "{nama:?}");
        assert_eq!(laporan.berkas, 2);
        assert!(laporan.dilewati >= 5, "dilewati: {}", laporan.dilewati);
    }

    #[test]
    fn dump_sql_disertakan_dan_alamat_diganti() {
        let dir = tempfile::tempdir().expect("tempdir");
        tulis(dir.path(), "index.php", b"<?php");
        tulis(
            dir.path(),
            "dump.sql",
            b"INSERT INTO opsi VALUES ('siteurl','http://toko.test');\nINSERT INTO opsi VALUES ('home','https://toko.test');\n",
        );
        let keluar = dir.path().join("paket.zip");
        let mut o = opsi("https://toko.example.com/");
        o.sql = Some(dir.path().join("dump.sql"));
        let laporan = buat(dir.path(), &keluar, &o).expect("paket");
        assert!(laporan.sql);
        assert_eq!(laporan.penggantian, 2);
        let sql = baca_dari_zip(&keluar, NAMA_SQL);
        assert!(sql.contains("https://toko.example.com"));
        assert!(!sql.contains("toko.test"), "{sql}");
    }

    #[test]
    fn create_database_use_dan_definer_dibuang() {
        let masukan = b"CREATE DATABASE `db`;\nUSE `db`;\nCREATE TABLE `t` (`id` int) ENGINE=InnoDB;\n/*!50017 DEFINER=`root`@`localhost`*/ CREATE VIEW `v` AS SELECT 1;\n";
        let hasil = rapikan_sql(masukan, &[], "https://contoh.test");
        let teks = String::from_utf8_lossy(&hasil.data).to_string();
        assert!(!teks.to_lowercase().contains("create database"));
        assert!(!teks.to_lowercase().contains("use `db`"));
        assert!(teks.contains("CREATE TABLE"));
        assert!(!teks.contains("root"), "{teks}");
        assert!(teks.contains("CREATE VIEW"), "{teks}");
        assert_eq!(hasil.baris_dibuang, 2);
        assert_eq!(hasil.definer_dibuang, 1);
    }

    #[test]
    fn collation_khusus_mysql8_diganti() {
        let masukan = b"CREATE TABLE `t` (`a` varchar(10)) COLLATE=utf8mb4_0900_ai_ci;\n";
        let hasil = rapikan_sql(masukan, &[], "https://contoh.test");
        let teks = String::from_utf8_lossy(&hasil.data).to_string();
        assert!(teks.contains("utf8mb4_unicode_ci"));
        assert!(!teks.contains("0900"));
        assert_eq!(hasil.collation_diganti, 1);
    }

    #[test]
    fn panjang_nilai_serial_dihitung_ulang() {
        let masukan =
            b"INSERT INTO opsi VALUES ('a:1:{s:3:\"url\";s:20:\"http://toko.test/abc\";}');\n";
        let hasil = rapikan_sql(
            masukan,
            &["http://toko.test".to_string()],
            "https://toko.example.com",
        );
        let teks = String::from_utf8_lossy(&hasil.data).to_string();
        // Alamat baru lebih panjang: panjang yang tertulis harus ikut berubah,
        // kalau tidak nilainya dibaca sebagai rusak oleh PHP.
        assert!(
            teks.contains("s:28:\"https://toko.example.com/abc\""),
            "{teks}"
        );
        assert_eq!(hasil.penggantian, 1);
    }

    #[test]
    fn alamat_lokal_tanpa_skema_lain_ikut_diganti() {
        let masukan = b"INSERT INTO t VALUES ('http://toko.test/x'),('https://toko.test/y');\n";
        let hasil = rapikan_sql(
            masukan,
            &["http://toko.test".to_string()],
            "https://toko.example.com",
        );
        let teks = String::from_utf8_lossy(&hasil.data).to_string();
        assert!(!teks.contains("toko.test"), "{teks}");
        assert_eq!(hasil.penggantian, 2);
    }

    #[test]
    fn alamat_hosting_harus_http_atau_https() {
        assert!(rapikan_url_live("toko.example.com").is_err());
        assert!(rapikan_url_live("   ").is_err());
        assert!(rapikan_url_live("https://").is_err());
        assert_eq!(
            rapikan_url_live("https://toko.example.com/").expect("sah"),
            "https://toko.example.com"
        );
    }

    #[test]
    fn folder_kosong_ditolak() {
        let dir = tempfile::tempdir().expect("tempdir");
        let keluar = dir.path().join("paket.zip");
        let salah = buat(dir.path(), &keluar, &opsi("https://toko.example.com"));
        assert!(salah.is_err());
        assert!(!keluar.exists(), "zip setengah jadi tidak boleh tertinggal");
    }

    #[test]
    fn symlink_ke_luar_tidak_ikut() {
        #[cfg(unix)]
        {
            let dir = tempfile::tempdir().expect("tempdir");
            let luar = tempfile::tempdir().expect("tempdir luar");
            tulis(luar.path(), "rahasia.txt", b"jangan dikirim");
            tulis(dir.path(), "index.php", b"<?php");
            std::os::unix::fs::symlink(luar.path(), dir.path().join("tautan")).expect("symlink");
            let keluar = dir.path().join("paket.zip");
            let laporan =
                buat(dir.path(), &keluar, &opsi("https://toko.example.com")).expect("paket");
            let nama = isi_zip(&keluar);
            assert!(!nama.iter().any(|n| n.contains("rahasia")), "{nama:?}");
            assert_eq!(laporan.berkas, 1);
        }
    }

    #[test]
    fn nama_paket_memakai_waktu_utc() {
        // 2026-12-31T10:43:07Z
        let nama = nama_paket("toko", 1_798_713_787);
        assert_eq!(nama, "toko-hosting-20261231-104307.zip");
    }

    #[test]
    fn ringkasan_menyebut_jumlah_berkas_dan_sql() {
        let laporan = Laporan {
            zip: PathBuf::from("C:\\larasan\\data\\paket\\toko.zip"),
            berkas: 42,
            byte_berkas: 1024,
            byte_zip: 512,
            dilewati: 3,
            sql: true,
            penggantian: 7,
        };
        let teks = laporan.ringkas();
        assert!(teks.contains("42 file(s)"));
        assert!(teks.contains("database.sql"));
        assert!(teks.contains("7 address(es)"));
    }
}
