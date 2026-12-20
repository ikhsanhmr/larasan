//! Membaca ekor file log tanpa memuat seluruh file.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use crate::error::{Error, Result};

/// Mengembalikan maksimal `max_lines` baris terakhir dari sebuah file.
pub fn tail(path: &Path, max_lines: usize) -> Result<Vec<String>> {
    let mut file = File::open(path).map_err(|e| Error::io(path, e))?;
    let size = file.metadata().map_err(|e| Error::io(path, e))?.len();
    if size == 0 {
        return Ok(Vec::new());
    }

    let chunk_size: u64 = 8 * 1024;
    // Batas keras: berkas tanpa newline (log biner atau satu baris raksasa)
    // tidak boleh menarik seluruh isi ke memori.
    const MAX_BYTES: u64 = 4 * 1024 * 1024;
    let mut position = size;
    let mut collected: Vec<u8> = Vec::new();
    let mut newlines = 0usize;

    while position > 0 && newlines <= max_lines && (collected.len() as u64) < MAX_BYTES {
        let read_size = chunk_size.min(position);
        position -= read_size;
        file.seek(SeekFrom::Start(position))
            .map_err(|e| Error::io(path, e))?;
        let mut buffer = vec![0u8; read_size as usize];
        let read = file.read(&mut buffer).map_err(|e| Error::io(path, e))?;
        buffer.truncate(read);
        newlines += count_newlines(&buffer);
        // Blok baru ditambahkan di depan, lalu digabung sekali per blok
        // (bukan penyalinan kuadratik dari seluruh buffer).
        buffer.extend_from_slice(&collected);
        collected = buffer;
    }

    // C2: berkas biner tidak ditampilkan sebagai teks rusak. Penampil log
    // bukan hex viewer, dan teks yang kacau membuat pengguna mengira lognya
    // rusak padahal berkasnya memang bukan teks.
    if tampak_biner(&collected) {
        return Err(Error::config(format!(
            "{} is not a text log: it contains binary data, so Larasan will not show it. Open it with the program that wrote it.",
            path.display()
        )));
    }

    let teks = String::from_utf8_lossy(&collected).to_string();
    let mut lines: Vec<String> = teks.lines().map(|line| line.to_string()).collect();
    // Jendela baca bisa mulai di tengah baris: bagian awal baris pertama tidak
    // ikut terbaca, dan itu harus terlihat, bukan tampak seperti baris utuh.
    let mulai_di_tengah = position > 0 || (collected.len() as u64) >= MAX_BYTES;
    if lines.len() > max_lines {
        let dibuang = lines.len() - max_lines;
        lines = lines.split_off(dibuang);
    }
    let mut hasil: Vec<String> = Vec::with_capacity(lines.len());
    for (nomor, line) in lines.into_iter().enumerate() {
        let mut baris = potong_baris(&line);
        if nomor == 0 && mulai_di_tengah {
            baris = format!("{AWAL_TERPOTONG}{baris}");
        }
        hasil.push(baris);
    }
    Ok(hasil)
}

/// Batas panjang satu baris yang ditampilkan. Satu baris raksasa (mis. satu
/// baris JSON tanpa newline) tidak boleh mengisi seluruh penampil log.
const MAX_CHARS_PER_LINE: usize = 2000;

/// Penanda bahwa awal baris pertama tidak ikut terbaca.
const AWAL_TERPOTONG: &str = "... [earlier part of this line not shown] ";

/// Memotong baris yang terlalu panjang DAN menandainya.
///
/// Penandanya ikut terkirim ke UI, jadi pengguna melihat barisnya memang
/// dipotong, bukan mengira lognya berhenti di tengah. Baris yang tidak
/// terpotong dikembalikan apa adanya.
fn potong_baris(line: &str) -> String {
    let jumlah = line.chars().count();
    if jumlah <= MAX_CHARS_PER_LINE {
        return line.to_string();
    }
    let awal: String = line.chars().take(MAX_CHARS_PER_LINE).collect();
    format!("{awal} ... [line cut: {MAX_CHARS_PER_LINE} of {jumlah} characters shown]")
}

/// Apakah isi ini bukan teks: ada byte NUL, atau penggantian UTF-8 terlalu
/// banyak.
fn tampak_biner(bytes: &[u8]) -> bool {
    if bytes.is_empty() {
        return false;
    }
    if bytes.contains(&0) {
        return true;
    }
    if std::str::from_utf8(bytes).is_ok() {
        return false;
    }
    let teks = String::from_utf8_lossy(bytes);
    let jumlah = teks.chars().count();
    if jumlah == 0 {
        return false;
    }
    let rusak = teks.chars().filter(|huruf| *huruf == '\u{FFFD}').count();
    // Satu dua byte rusak masih wajar di log yang terganggu; seperlima isi
    // berarti berkasnya memang bukan teks.
    rusak * 5 > jumlah
}

fn count_newlines(bytes: &[u8]) -> usize {
    bytes.iter().filter(|byte| **byte == b'\n').count()
}

/// Memutar satu berkas log kalau ukurannya sudah melewati batas.
///
/// Berkas yang sedang ditulis TIDAK PERNAH dihapus: ia diganti nama menjadi
/// `.1`, berkas lama digeser ke `.2`, `.3`, dan seterusnya, dan yang paling tua
/// dibuang. Pemutaran dilakukan saat layanan berhenti (sebelum Start all),
/// karena di Windows berkas yang sedang dipegang proses tidak bisa diganti
/// nama.
///
/// Mengembalikan `true` kalau berkasnya benar-benar diputar.
pub fn putar(path: &Path, batas: u64, simpan: usize) -> Result<bool> {
    let ukuran = match std::fs::metadata(path) {
        Ok(meta) => meta.len(),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(err) => return Err(Error::io(path, err)),
    };
    if ukuran < batas {
        return Ok(false);
    }
    // Tanpa simpanan, satu-satunya cara "memutar" adalah menghapus log yang
    // sedang ditulis. Itu tidak boleh: lebih baik log tumbuh daripada hilang.
    if simpan == 0 {
        return Err(Error::config(
            "a log cannot be rotated without keeping at least one older file".to_string(),
        ));
    }
    let bernomor = |index: usize| {
        let mut nama = path.as_os_str().to_os_string();
        nama.push(format!(".{index}"));
        std::path::PathBuf::from(nama)
    };
    let _ = std::fs::remove_file(bernomor(simpan));
    for index in (1..simpan).rev() {
        let dari = bernomor(index);
        if dari.exists() {
            std::fs::rename(&dari, bernomor(index + 1)).map_err(|err| Error::io(&dari, err))?;
        }
    }
    std::fs::rename(path, bernomor(1)).map_err(|err| Error::io(path, err))?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tail_mengambil_baris_terakhir() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("app.log");
        std::fs::write(&path, "satu\ndua\ntiga\nempat\n").expect("tulis");

        let lines = tail(&path, 2).expect("tail");
        assert_eq!(lines, vec!["tiga".to_string(), "empat".to_string()]);
    }

    #[test]
    fn tail_file_kosong() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("kosong.log");
        std::fs::write(&path, "").expect("tulis");
        assert!(tail(&path, 10).expect("tail").is_empty());
    }

    #[test]
    fn tail_lebih_banyak_dari_isi() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("kecil.log");
        std::fs::write(&path, "a\nb\n").expect("tulis");
        assert_eq!(tail(&path, 50).expect("tail").len(), 2);
    }

    #[test]
    fn tail_file_hilang_memberi_error() {
        let dir = tempfile::tempdir().expect("tempdir");
        assert!(tail(&dir.path().join("missing.log"), 5).is_err());
    }

    /// C1: baris yang lebih panjang dari batas dipotong DAN ditandai, supaya
    /// pengguna tidak mengira lognya berhenti di tengah. Baris lain apa adanya.
    #[test]
    fn baris_panjang_dipotong_dengan_penanda_dan_baris_lain_utuh() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("app.log");
        let panjang = "x".repeat(MAX_CHARS_PER_LINE + 500);
        std::fs::write(&path, format!("baris pendek\n{panjang}\nbaris terakhir\n")).expect("tulis");

        let lines = tail(&path, 10).expect("tail");
        assert_eq!(lines[0], "baris pendek", "baris pendek tidak boleh berubah");
        assert_eq!(
            lines[2], "baris terakhir",
            "baris pendek tidak boleh berubah"
        );
        let tengah = &lines[1];
        assert!(
            tengah.ends_with("characters shown]"),
            "baris panjang harus ditandai: ...{}",
            &tengah[tengah.len().saturating_sub(60)..]
        );
        assert!(
            tengah.contains(&format!(
                "{MAX_CHARS_PER_LINE} of {}",
                MAX_CHARS_PER_LINE + 500
            )),
            "penanda harus menyebut berapa karakter yang ditampilkan"
        );
        assert_eq!(
            tengah.chars().filter(|huruf| *huruf == 'x').count(),
            MAX_CHARS_PER_LINE,
            "isi yang ditampilkan harus tepat sepanjang batas"
        );
    }

    /// C2: berkas biner ditolak dengan pesan yang bisa dibaca, bukan
    /// ditampilkan sebagai teks rusak.
    #[test]
    fn berkas_biner_ditolak_dengan_pesan_jelas() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("biner.log");
        let mut isi: Vec<u8> = Vec::new();
        for nomor in 0..64u8 {
            isi.extend_from_slice(&[0x00, 0x01, nomor, 0xFF, 0x7F]);
        }
        std::fs::write(&path, &isi).expect("tulis");

        let pesan = tail(&path, 10)
            .expect_err("berkas biner harus ditolak")
            .to_string();
        assert!(pesan.contains("not a text log"), "{pesan}");
        assert!(
            pesan.contains("binary data"),
            "pesan harus menyebut sebabnya: {pesan}"
        );

        // Log teks biasa, termasuk UTF-8 dengan aksen, tetap terbaca.
        let teks = dir.path().join("teks.log");
        std::fs::write(&teks, "café sudah siap\nnpm install selesai\n").expect("tulis");
        let lines = tail(&teks, 10).expect("log teks harus terbaca");
        assert_eq!(lines[0], "café sudah siap");
    }

    fn tulis(path: &Path, ukuran: usize) {
        std::fs::write(path, vec![b'x'; ukuran]).expect("tulis log");
    }

    /// Log di bawah batas tidak disentuh; di atas batas diputar, bukan
    /// dihapus, dan berkas lama bergeser.
    #[test]
    fn log_diputar_dan_berkas_lama_digeser() {
        let dir = tempfile::tempdir().expect("tempdir");
        let log = dir.path().join("blog-access.log");
        tulis(&log, 10);
        assert!(!putar(&log, 100, 3).expect("di bawah batas"));
        assert!(log.exists(), "log kecil tidak boleh disentuh");
        assert!(!dir.path().join("blog-access.log.1").exists());

        tulis(&log, 200);
        assert!(putar(&log, 100, 3).expect("diputar"));
        assert!(
            !log.exists(),
            "berkas aktif dipindahkan, bukan dihapus lalu ditulis ulang"
        );
        assert_eq!(
            std::fs::read(dir.path().join("blog-access.log.1"))
                .expect("salinan")
                .len(),
            200,
            "isi lama harus utuh di .1"
        );

        // Pemutaran kedua menggeser .1 ke .2, dan jumlah berkas dibatasi.
        tulis(&log, 200);
        assert!(putar(&log, 100, 2).expect("diputar lagi"));
        assert!(dir.path().join("blog-access.log.2").exists());
        assert!(
            !dir.path().join("blog-access.log.3").exists(),
            "jumlah berkas lama dibatasi"
        );
    }

    /// Berkas yang tidak ada bukan galat: situs baru belum punya log.
    #[test]
    fn log_yang_belum_ada_bukan_galat() {
        let dir = tempfile::tempdir().expect("tempdir");
        let log = dir.path().join("belum-ada.log");
        assert!(!putar(&log, 100, 3).expect("tidak ada berkas"));
    }

    /// Tanpa simpanan, pemutaran ditolak: log yang sedang ditulis tidak boleh
    /// dihapus.
    #[test]
    fn pemutaran_tanpa_simpanan_ditolak() {
        let dir = tempfile::tempdir().expect("tempdir");
        let log = dir.path().join("blog-error.log");
        tulis(&log, 200);
        assert!(putar(&log, 100, 0).is_err());
        assert!(log.exists(), "log tidak boleh hilang");
    }
}
