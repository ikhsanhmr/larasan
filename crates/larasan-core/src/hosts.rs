//! Blok terkelola di file hosts sistem.
//!
//! Larasan hanya menyentuh baris di antara penanda BEGIN dan END. Baris lain
//! milik pengguna dan tidak pernah diubah. Sebelum menulis, file hosts selalu
//! dicadangkan.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use crate::error::{Error, Result};

/// Penanda blok versi lama, dipakai semua salinan Larasan. Masih dikenali
/// supaya blok lama digantikan blok baru milik salinan ini.
pub const BEGIN: &str = "# >>> larasan: blok otomatis, jangan diedit manual >>>";
pub const END: &str = "# <<< larasan: akhir blok otomatis <<<";

/// Identitas satu salinan Larasan: sidik jari folder datanya. Dua salinan
/// dengan folder data berbeda mendapat penanda berbeda, jadi bloknya bisa
/// hidup berdampingan di satu berkas hosts, bukan saling menghapus.
pub fn identitas(folder_data: &Path) -> String {
    use sha2::{Digest, Sha256};
    let teks = folder_data
        .to_string_lossy()
        .replace('\\', "/")
        .to_lowercase();
    let sidik = Sha256::digest(teks.as_bytes());
    sidik
        .iter()
        .take(4)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

pub fn begin_penanda(id: &str) -> String {
    if id == "lama" {
        // Format lama, dipakai pratinjau dan berkas yang sudah ada sebelum
        // penanda beridentitas. Identitas asli selalu 8 digit heksadesimal,
        // jadi "lama" tidak pernah bentrok dengan salinan sungguhan.
        return BEGIN.to_string();
    }
    format!("# >>> larasan ({id}): blok otomatis, jangan diedit manual >>>")
}

pub fn end_penanda(id: &str) -> String {
    if id == "lama" {
        return END.to_string();
    }
    format!("# <<< larasan ({id}): akhir blok otomatis <<<")
}

/// Penanda awal blok Larasan: `Some(None)` untuk penanda lama tanpa identitas,
/// `Some(Some(id))` untuk blok milik salinan tertentu, `None` kalau bukan
/// penanda Larasan.
fn penanda_awal(baris: &str) -> Option<Option<String>> {
    let bersih = baris.trim_end_matches('\r').trim();
    if bersih == BEGIN {
        return Some(None);
    }
    let isi = bersih.strip_prefix("# >>> larasan (")?;
    let (id, sisa) = isi.split_once(')')?;
    if sisa.starts_with(':') && bersih.ends_with(">>>") {
        Some(Some(id.to_string()))
    } else {
        None
    }
}

fn penanda_akhir(baris: &str) -> Option<Option<String>> {
    let bersih = baris.trim_end_matches('\r').trim();
    if bersih == END {
        return Some(None);
    }
    let isi = bersih.strip_prefix("# <<< larasan (")?;
    let (id, sisa) = isi.split_once(')')?;
    if sisa.starts_with(':') && bersih.ends_with("<<<") {
        Some(Some(id.to_string()))
    } else {
        None
    }
}

/// Apakah blok ini milik salinan `id`. Penanda lama tanpa identitas dianggap
/// milik salinan ini: hanya satu salinan yang bisa menulisnya.
fn milik(id: &str, penanda: &Option<String>) -> bool {
    match penanda {
        None => true,
        Some(punya) => punya == id,
    }
}

pub fn render_block(entries: &[(String, String)]) -> String {
    render_block_id(entries, "lama")
}

pub fn render_block_id(entries: &[(String, String)], id: &str) -> String {
    let mut out = String::new();
    out.push_str(&begin_penanda(id));
    out.push('\n');
    for (ip, host) in entries {
        out.push_str(ip);
        out.push('\t');
        out.push_str(host);
        out.push('\n');
    }
    out.push_str(&end_penanda(id));
    out.push('\n');
    out
}

/// Membuang blok terkelola milik salinan `id` saja. Blok milik salinan
/// Larasan lain dibiarkan utuh: itu cara dua salinan hidup berdampingan.
fn strip_lines_id<'a>(lines: &[&'a str], id: &str) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut index = 0;
    while index < lines.len() {
        match penanda_awal(lines[index]) {
            Some(penanda) if milik(id, &penanda) => {
                let mut akhir = None;
                for (offset, line) in lines.iter().enumerate().skip(index + 1) {
                    if let Some(penutup) = penanda_akhir(line) {
                        if milik(id, &penutup) {
                            akhir = Some(offset);
                            break;
                        }
                    }
                    if let Some(awal) = penanda_awal(line) {
                        if milik(id, &awal) {
                            break;
                        }
                    }
                }
                match akhir {
                    Some(akhir) => index = akhir + 1,
                    None => {
                        // B-23: blok Larasan yang penutupnya tidak ada (berkas
                        // disunting pengguna, atau penulisan terputus) tetap
                        // milik Larasan, tetapi TIDAK semua baris sesudah
                        // penandanya milik Larasan: pengguna bisa menaruh
                        // barisnya sendiri di sana, dan baris itu tidak boleh
                        // hilang. Yang dibuang hanya baris entri Larasan, yaitu
                        // baris yang menunjuk alamat loopback seperti yang
                        // selalu ditulis Larasan. Baris lain berhenti menjadi
                        // bagian blok.
                        //
                        // Pembersihan ini hanya terjadi lewat tindakan
                        // eksplisit pengguna (Sync sites), bukan saat membaca.
                        let mut berikut = lines.len();
                        for (offset, line) in lines.iter().enumerate().skip(index + 1) {
                            if let Some(awal) = penanda_awal(line) {
                                if milik(id, &awal) {
                                    berikut = offset;
                                    break;
                                }
                            }
                            if !baris_entri_larasan(line) {
                                berikut = offset;
                                break;
                            }
                        }
                        index = berikut;
                    }
                }
            }
            _ => {
                out.push(lines[index]);
                index += 1;
            }
        }
    }
    out
}

/// Mengganti blok lama dengan blok baru, atau menambahkannya di akhir file.
/// Kalau `entries` kosong, blok dihapus seluruhnya.
/// Apakah baris ini entri yang ditulis Larasan: menunjuk alamat loopback.
///
/// Larasan hanya menulis entri untuk situs lokalnya sendiri, dan alamatnya
/// selalu loopback (127.0.0.1, atau ::1 pada berkas yang memakai IPv6).
/// Baris lain di dalam blok tanpa penutup dianggap milik pengguna.
fn baris_entri_larasan(line: &str) -> bool {
    let bersih = line.trim();
    if bersih.is_empty() || bersih.starts_with('#') {
        return false;
    }
    let mut bagian = bersih.split_whitespace();
    match bagian.next() {
        Some(alamat) => {
            let alamat = alamat.trim();
            (alamat == "127.0.0.1" || alamat == "::1") && bagian.next().is_some()
        }
        None => false,
    }
}

/// Baris milik blok Larasan yang penanda penutupnya tidak ada.
///
/// B-23: berkas hosts bisa memuat blok Larasan lama tanpa penutup, dan Larasan
/// sengaja tidak menyentuhnya sendiri. Pengguna tetap harus tahu, jadi baris
/// yang tertinggal dikembalikan supaya bisa disebut namanya di layar. Blok
/// yang utuh tidak dilaporkan.
pub fn sisa_tanpa_penutup(text: &str, id: &str) -> Vec<String> {
    let lines: Vec<&str> = text
        .lines()
        .map(|line| line.trim_end_matches('\r'))
        .collect();
    let mut sisa = Vec::new();
    let mut index = 0;
    while index < lines.len() {
        match penanda_awal(lines[index]) {
            Some(penanda) if milik(id, &penanda) => {
                let mut akhir = None;
                let mut berikut = lines.len();
                for (offset, line) in lines.iter().enumerate().skip(index + 1) {
                    if let Some(penutup) = penanda_akhir(line) {
                        if milik(id, &penutup) {
                            akhir = Some(offset);
                            break;
                        }
                    }
                    if let Some(awal) = penanda_awal(line) {
                        if milik(id, &awal) {
                            berikut = offset;
                            break;
                        }
                    }
                }
                match akhir {
                    Some(akhir) => index = akhir + 1,
                    None => {
                        for line in lines.iter().take(berikut).skip(index + 1) {
                            let bersih = line.trim();
                            if !bersih.is_empty() && !bersih.starts_with('#') {
                                sisa.push(bersih.to_string());
                            }
                        }
                        index = berikut;
                    }
                }
            }
            _ => index += 1,
        }
    }
    sisa
}

pub fn apply_block(text: &str, entries: &[(String, String)]) -> String {
    apply_block_id(text, entries, "lama")
}

pub fn apply_block_id(text: &str, entries: &[(String, String)], id: &str) -> String {
    let separator = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mentah: Vec<&str> = text
        .lines()
        .map(|line| line.trim_end_matches('\r'))
        .collect();
    let mut lines: Vec<String> = strip_lines_id(&mentah, id)
        .into_iter()
        .map(|line| line.to_string())
        .collect();

    if entries.is_empty() {
        let mut joined = lines.join(separator);
        if !joined.is_empty() {
            joined.push_str(separator);
        }
        return joined;
    }

    let block = render_block_id(entries, id);
    while lines
        .last()
        .map(|item| item.trim().is_empty())
        .unwrap_or(false)
    {
        lines.pop();
    }
    if !lines.is_empty() {
        lines.push(String::new());
    }
    lines.extend(block.lines().map(|item| item.to_string()));

    let mut joined = lines.join(separator);
    joined.push_str(separator);
    joined
}

/// Membuang blok terkelola, menyisakan baris pengguna apa adanya.
pub fn strip_block(text: &str) -> String {
    strip_block_id(text, "lama")
}

pub fn strip_block_id(text: &str, id: &str) -> String {
    let mentah: Vec<&str> = text.lines().collect();
    let lines = strip_lines_id(&mentah, id);
    let mut joined = lines.join("\n");
    if !joined.is_empty() {
        joined.push('\n');
    }
    joined
}

/// Nomor baris penanda pembuka blok Larasan yang penanda penutupnya hilang.
///
/// B-23: blok seperti ini tidak boleh dibersihkan diam-diam. Membersihkannya
/// berarti menghapus baris pengguna yang kebetulan berada di dalamnya, dan
/// membiarkannya berarti entri Larasan berubah status jadi baris pengguna dan
/// tidak pernah dibersihkan lagi. Jadi keadaan ini DITOLAK dan dilaporkan.
pub fn blok_tanpa_penutup(text: &str, id: &str) -> Option<usize> {
    let lines: Vec<&str> = text.lines().collect();
    for (index, line) in lines.iter().enumerate() {
        let Some(penanda) = penanda_awal(line) else {
            continue;
        };
        if !milik(id, &penanda) {
            continue;
        }
        let mut ada_penutup = false;
        for baris in lines.iter().skip(index + 1) {
            if let Some(penutup) = penanda_akhir(baris) {
                if milik(id, &penutup) {
                    ada_penutup = true;
                    break;
                }
            }
            if let Some(awal) = penanda_awal(baris) {
                if milik(id, &awal) {
                    break;
                }
            }
        }
        if !ada_penutup {
            return Some(index + 1);
        }
    }
    None
}

/// Baris milik pengguna yang menunjuk hostname yang sama dengan entri Larasan.
///
/// Baris di luar blok terkelola tidak pernah diubah Larasan. Tetapi kalau
/// baris itu memetakan `blog.test` ke alamat lain, situs Larasan bisa terbuka
/// di tempat yang salah atau tidak terbuka sama sekali, dan penyebabnya tidak
/// terlihat dari aplikasi. Karena itu baris seperti itu dilaporkan, bukan
/// dihapus.
pub fn conflicting_lines(text: &str, entries: &[(String, String)]) -> Vec<String> {
    let milik_kita: Vec<String> = entries
        .iter()
        .map(|(_, host)| host.to_ascii_lowercase())
        .collect();
    let mentah: Vec<&str> = text.lines().collect();
    // Semua blok Larasan dibuang, bukan hanya milik salinan ini: entri salinan
    // lain bukan baris pengguna, jadi tidak boleh dilaporkan sebagai konflik.
    let sisa = strip_semua_blok(&mentah);
    let mut temuan = Vec::new();
    for baris in sisa {
        let bersih = baris.trim();
        if bersih.is_empty() || bersih.starts_with('#') {
            continue;
        }
        let mut bagian = bersih.split_whitespace();
        let Some(alamat) = bagian.next() else {
            continue;
        };
        // Komentar di ujung baris bukan bagian dari daftar host.
        for host in bagian {
            if host.starts_with('#') {
                break;
            }
            if milik_kita
                .iter()
                .any(|kita| host.to_ascii_lowercase() == *kita)
            {
                temuan.push(format!("{alamat} {host}"));
            }
        }
    }
    temuan
}

/// Membuang semua blok Larasan, milik salinan mana pun.
fn strip_semua_blok<'a>(lines: &[&'a str]) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut index = 0;
    while index < lines.len() {
        if penanda_awal(lines[index]).is_some() {
            let mut akhir = None;
            for (offset, line) in lines.iter().enumerate().skip(index + 1) {
                if penanda_akhir(line).is_some() {
                    akhir = Some(offset);
                    break;
                }
                if penanda_awal(line).is_some() {
                    break;
                }
            }
            match akhir {
                Some(akhir) => index = akhir + 1,
                None => index += 1,
            }
            continue;
        }
        out.push(lines[index]);
        index += 1;
    }
    out
}

/// Membaca pasangan ip/host dari blok terkelola milik salinan `id` (atau blok
/// lama tanpa identitas).
pub fn parse_block(text: &str) -> Vec<(String, String)> {
    parse_block_id(text, "lama")
}

pub fn parse_block_id(text: &str, id: &str) -> Vec<(String, String)> {
    let mut entries = Vec::new();
    let mut inside = false;
    for line in text.lines() {
        if let Some(penanda) = penanda_awal(line) {
            inside = milik(id, &penanda);
            continue;
        }
        if let Some(penanda) = penanda_akhir(line) {
            if inside && milik(id, &penanda) {
                break;
            }
            continue;
        }
        if !inside {
            continue;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        if let (Some(ip), Some(host)) = (parts.next(), parts.next()) {
            entries.push((ip.to_string(), host.to_string()));
        }
    }
    entries
}

/// Kunci berkas hosts yang berlaku lintas salinan Larasan.
///
/// Kunci satu instance hanya melindungi satu folder data. Dua salinan dengan
/// folder data berbeda tetap menulis berkas hosts yang sama, jadi keduanya
/// harus saling mengunci di sini. Kunci ini menyimpan PID, jalur exe, dan
/// folder data pemegangnya, supaya pesannya bisa menyebut salinan mana yang
/// harus ditutup.
#[derive(Debug)]
pub struct KunciHosts {
    path: PathBuf,
    pid: u32,
}

pub fn kunci_path(hosts: &Path) -> PathBuf {
    hosts.with_file_name(".larasan-hosts.lock")
}

fn baca_kunci(path: &Path) -> (u32, Option<PathBuf>, Option<PathBuf>) {
    let Ok(teks) = std::fs::read_to_string(path) else {
        return (0, None, None);
    };
    let mut baris = teks.lines().map(str::trim);
    let pid = baris
        .next()
        .and_then(|nilai| nilai.parse::<u32>().ok())
        .unwrap_or(0);
    let exe = baris
        .next()
        .filter(|nilai| !nilai.is_empty())
        .map(PathBuf::from);
    let data = baris
        .next()
        .filter(|nilai| !nilai.is_empty())
        .map(PathBuf::from);
    (pid, exe, data)
}

/// Mengambil kunci hosts. Kalau salinan Larasan lain memegangnya, hasilnya
/// galat yang menyebut exe dan folder data pemegangnya, bukan kegagalan diam.
pub fn ambil_kunci(hosts: &Path, data: &Path) -> Result<KunciHosts> {
    let path = kunci_path(hosts);
    let pid = std::process::id();
    for _ in 0..3 {
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(mut file) => {
                use std::io::Write;
                writeln!(file, "{pid}").map_err(|err| Error::io(&path, err))?;
                writeln!(file, "{}", exe_kita()).map_err(|err| Error::io(&path, err))?;
                writeln!(file, "{}", data.display()).map_err(|err| Error::io(&path, err))?;
                file.sync_all().map_err(|err| Error::io(&path, err))?;
                return Ok(KunciHosts { path, pid });
            }
            Err(err) if err.kind() == ErrorKind::AlreadyExists => {
                let (lain_pid, lain_exe, lain_data) = baca_kunci(&path);
                if lain_pid != pid && crate::instance::pemegang_sah(lain_pid, lain_exe.as_deref()) {
                    return Err(Error::config(format!(
                        "the hosts file {} is being written by another Larasan copy (exe {}, data folder {}). Close that copy and try again",
                        hosts.display(),
                        lain_exe
                            .map(|path| path.display().to_string())
                            .unwrap_or_else(|| "unknown".to_string()),
                        lain_data
                            .map(|path| path.display().to_string())
                            .unwrap_or_else(|| "unknown".to_string())
                    )));
                }
                // Kunci sisa dari salinan yang sudah mati.
                let _ = std::fs::remove_file(&path);
            }
            // B-11: berkas kunci dibuat di folder yang sama dengan hosts, jadi
            // kegagalan di sini hampir selalu soal hak akses. Pesan teknis
            // "access denied" tidak memberi tahu apa yang harus dilakukan,
            // sedangkan pengguna memang perlu menjalankan Larasan sebagai
            // Administrator untuk menulis hosts.
            Err(err) if err.kind() == ErrorKind::PermissionDenied => {
                return Err(Error::ElevationRequired(format!(
                    "the lock file for the hosts file ({}) cannot be created: check the permissions of that folder, and run Larasan as Administrator",
                    path.display()
                )))
            }
            Err(err) => return Err(Error::io(&path, err)),
        }
    }
    Err(Error::config(format!(
        "the hosts file {} is being written by another Larasan copy. Try again in a moment",
        hosts.display()
    )))
}

fn exe_kita() -> String {
    std::env::current_exe()
        .map(|path| path.to_string_lossy().to_string())
        .unwrap_or_default()
}

impl Drop for KunciHosts {
    fn drop(&mut self) {
        // Hanya hapus kalau isinya masih milik kita.
        if baca_kunci(&self.path).0 == self.pid {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

pub fn backup_path(path: &Path) -> PathBuf {
    let mut name = path
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_default();
    name.push(".larasan.bak");
    path.with_file_name(name)
}

/// Menulis file hosts kalau isinya berubah. Mengembalikan true kalau ada
/// perubahan yang benar-benar ditulis.
///
/// Berkas dibaca sebagai BYTE, bukan teks: hosts Windows sering berisi byte
/// ANSI (mis. 0xE9 di komentar) kalau pernah disunting alat lama, dan membaca
/// sebagai UTF-8 membuat seluruh fitur hosts gagal dengan pesan teknis. Baris
/// di luar blok terkelola ditulis kembali byte-per-byte, jadi encoding dan
/// akhir baris berkas pengguna tidak pernah berubah.
pub fn sync_file(path: &Path, entries: &[(String, String)]) -> Result<bool> {
    sync_file_terperinci(path, entries, "lama").map(|(berubah, _)| berubah)
}

/// Seperti `sync_file`, tetapi juga mengembalikan nomor baris hosts yang tidak
/// terbaca sebagai UTF-8, supaya pengguna bisa diberi tahu di mana barisnya.
pub fn sync_file_terperinci(
    path: &Path,
    entries: &[(String, String)],
    id: &str,
) -> Result<(bool, Vec<usize>)> {
    let original: Vec<u8> = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == ErrorKind::NotFound => Vec::new(),
        // B-11 jalur baca: berkas hosts yang tidak bisa dibaca karena hak
        // akses dulu muncul sebagai galat I/O mentah ("Permission denied (os
        // error 13)") tanpa petunjuk apa pun. Sekarang petunjuknya sama dengan
        // jalur tulis.
        Err(err) if err.kind() == ErrorKind::PermissionDenied => {
            return Err(Error::ElevationRequired(format!(
                "the hosts file {} cannot be read: check the permissions of that file and folder, and run Larasan as Administrator",
                path.display()
            )))
        }
        Err(err) => return Err(Error::io(path, err)),
    };

    // B-23: blok Larasan yang penanda penutupnya hilang tidak diperbaiki
    // diam-diam. Berkasnya tidak disentuh sama sekali, dan pesannya menyebut
    // barisnya serta cara memulihkannya.
    if let Some(baris) = blok_tanpa_penutup(&String::from_utf8_lossy(&original), id) {
        return Err(Error::config(format!(
            "the Larasan block in {} is damaged: its closing marker is missing (the block starts at line {baris}). The hosts file was NOT changed. Fix or remove that block, or restore the copy at {} and try again",
            path.display(),
            backup_path(path).display()
        )));
    }

    let tak_terbaca = baris_tak_terbaca(&original);
    let updated = apply_block_bytes(&original, entries, id);
    if updated == original {
        return Ok((false, tak_terbaca));
    }

    // Cadangan sekali sebelum perubahan pertama: kalau cadangan ditulis ulang
    // setiap kali, isi asli hosts hilang pada perubahan kedua.
    if !original.is_empty() {
        let backup = backup_path(path);
        if !backup.exists() {
            std::fs::write(&backup, &original).map_err(|err| elevation(path, err))?;
        }
    }

    // Tulis lewat berkas sementara lalu rename, supaya hosts tidak pernah
    // setengah tertulis kalau proses berhenti di tengah. Berkas yang ditahan
    // antivirus dicoba ulang sebentar sebelum menyerah.
    tulis_dengan_ulang(path, &updated)?;
    Ok((true, tak_terbaca))
}

/// Menghapus blok milik satu identitas, tanpa menulis blok baru.
///
/// Dipakai saat folder data berpindah: blok yang ditulis untuk folder lama
/// tidak boleh ditinggal, karena isinya menunjuk situs yang sudah tidak ada di
/// tempat yang sama. Hanya blok dengan identitas itu yang disentuh; blok salinan
/// Larasan lain di mesin yang sama tidak ikut terhapus.
pub fn hapus_blok(path: &Path, id: &str) -> Result<bool> {
    let original: Vec<u8> = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(false),
        Err(err) if err.kind() == ErrorKind::PermissionDenied => {
            return Err(Error::ElevationRequired(format!(
                "the hosts file {} cannot be read: check the permissions of that file and folder, and run Larasan as Administrator",
                path.display()
            )))
        }
        Err(err) => return Err(Error::io(path, err)),
    };
    let updated = apply_block_bytes(&original, &[], id);
    if updated == original {
        return Ok(false);
    }
    if !original.is_empty() {
        let backup = backup_path(path);
        if !backup.exists() {
            std::fs::write(&backup, &original).map_err(|err| elevation(path, err))?;
        }
    }
    tulis_dengan_ulang(path, &updated)?;
    Ok(true)
}

/// Apakah satu baris (termasuk akhir barisnya) kosong.
fn baris_kosong(baris: &[u8]) -> bool {
    let isi = baris
        .strip_suffix(b"\n")
        .unwrap_or(baris)
        .strip_suffix(b"\r")
        .unwrap_or_else(|| baris.strip_suffix(b"\n").unwrap_or(baris));
    isi.iter().all(|b| *b == b' ' || *b == b'\t' || *b == b'\r')
}

/// Penanda ditulis Larasan sendiri dan seluruhnya ASCII, jadi barisnya dibaca
/// sebagai teks lossy tanpa mengubah byte lain di berkas.
fn teks_baris(baris: &[u8]) -> String {
    let tanpa_akhir = baris
        .strip_suffix(b"\n")
        .unwrap_or(baris)
        .strip_suffix(b"\r")
        .unwrap_or_else(|| baris.strip_suffix(b"\n").unwrap_or(baris));
    String::from_utf8_lossy(tanpa_akhir).trim().to_string()
}

fn awal_milik(baris: &[u8], id: &str) -> bool {
    match penanda_awal(&teks_baris(baris)) {
        Some(penanda) => milik(id, &penanda),
        None => false,
    }
}

fn akhir_milik(baris: &[u8], id: &str) -> bool {
    match penanda_akhir(&teks_baris(baris)) {
        Some(penanda) => milik(id, &penanda),
        None => false,
    }
}

fn render_block_bytes(entries: &[(String, String)], nl: &[u8], id: &str) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::new();
    out.extend_from_slice(begin_penanda(id).as_bytes());
    out.extend_from_slice(nl);
    for (ip, host) in entries {
        out.extend_from_slice(ip.as_bytes());
        out.push(b'\t');
        out.extend_from_slice(host.as_bytes());
        out.extend_from_slice(nl);
    }
    out.extend_from_slice(end_penanda(id).as_bytes());
    out.extend_from_slice(nl);
    out
}

/// Versi byte dari `apply_block`: hanya baris di antara penanda yang diganti,
/// semua byte lain dipertahankan apa adanya.
pub fn apply_block_bytes(original: &[u8], entries: &[(String, String)], id: &str) -> Vec<u8> {
    let crlf = original.windows(2).any(|jendela| jendela == b"\r\n");
    let nl: &[u8] = if crlf { b"\r\n" } else { b"\n" };
    // Pisahkan baris tanpa kehilangan satu byte pun (akhir baris ikut disimpan).
    let mut lines: Vec<&[u8]> = Vec::new();
    let mut mulai = 0usize;
    for (posisi, byte) in original.iter().enumerate() {
        if *byte == b'\n' {
            lines.push(&original[mulai..posisi + 1]);
            mulai = posisi + 1;
        }
    }
    if mulai < original.len() {
        lines.push(&original[mulai..]);
    }

    let mut sisa: Vec<&[u8]> = Vec::new();
    let mut index = 0usize;
    while index < lines.len() {
        if awal_milik(lines[index], id) {
            let mut akhir = None;
            for (offset, baris) in lines.iter().enumerate().skip(index + 1) {
                if akhir_milik(baris, id) {
                    akhir = Some(offset);
                    break;
                }
                if awal_milik(baris, id) {
                    break;
                }
            }
            match akhir {
                Some(akhir) => {
                    // Baris kosong pemisah sebelum blok ikut dibuang, supaya
                    // berkas kembali persis seperti sebelum blok ditulis.
                    if sisa
                        .last()
                        .map(|baris| baris_kosong(baris))
                        .unwrap_or(false)
                    {
                        sisa.pop();
                    }
                    index = akhir + 1;
                }
                // Tanpa END, hanya baris BEGIN yang hilang: baris pengguna
                // tidak boleh ikut terbuang.
                None => index += 1,
            }
            continue;
        }
        sisa.push(lines[index]);
        index += 1;
    }

    if entries.is_empty() {
        let mut out: Vec<u8> = Vec::new();
        for baris in sisa {
            out.extend_from_slice(baris);
        }
        return out;
    }

    while sisa
        .last()
        .map(|baris| baris_kosong(baris))
        .unwrap_or(false)
    {
        sisa.pop();
    }
    let mut out: Vec<u8> = Vec::new();
    for baris in &sisa {
        out.extend_from_slice(baris);
    }
    if !out.is_empty() {
        if !out.ends_with(b"\n") {
            out.extend_from_slice(nl);
        }
        out.extend_from_slice(nl);
    }
    out.extend_from_slice(&render_block_bytes(entries, nl, id));
    out
}

/// Apakah berkas membawa atribut hanya-baca (`FILE_ATTRIBUTE_READONLY` di
/// Windows). Galat "access denied" pada berkas seperti ini bukan soal hak
/// Administrator: atributnya yang harus dibersihkan dulu, dan itu hanya boleh
/// dilakukan setelah pengguna setuju.
pub fn hanya_baca(path: &Path) -> bool {
    std::fs::metadata(path)
        .map(|meta| meta.permissions().readonly())
        .unwrap_or(false)
}

/// Membuang atribut hanya-baca. Hanya dipanggil setelah pengguna setuju:
/// ini perubahan pada berkas sistem milik pengguna.
pub fn bersihkan_hanya_baca(path: &Path) -> Result<()> {
    let meta = std::fs::metadata(path).map_err(|err| Error::io(path, err))?;
    #[cfg(windows)]
    {
        // Di Windows ini hanya membuang FILE_ATTRIBUTE_READONLY; ACL tidak
        // disentuh, jadi tidak ada berkas yang menjadi world-writable seperti
        // arti lint ini di Unix. Atributnya tetap hanya dibersihkan setelah
        // pengguna setuju.
        #[allow(clippy::permissions_set_readonly_false)]
        {
            let mut perms = meta.permissions();
            perms.set_readonly(false);
            std::fs::set_permissions(path, perms).map_err(|err| Error::io(path, err))
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // Hanya bit tulis pemilik yang ditambahkan: `set_readonly(false)` di
        // Unix berarti 0o666 dan membuat berkas world-writable.
        let baru = std::fs::Permissions::from_mode(meta.permissions().mode() | 0o200);
        std::fs::set_permissions(path, baru).map_err(|err| Error::io(path, err))
    }
}

/// Galat "sharing violation" (32) dan "lock violation" (33): berkas sedang
/// dibuka program lain, biasanya antivirus atau editor. Ini bukan soal hak
/// akses, jadi menyarankan "jalankan sebagai Administrator" justru menyesatkan.
fn ditahan_program_lain(err: &std::io::Error) -> bool {
    matches!(err.raw_os_error(), Some(32) | Some(33))
}

fn elevation(path: &Path, err: std::io::Error) -> Error {
    if ditahan_program_lain(&err) {
        // Bukan soal hak akses: memakai ElevationRequired akan menampilkan
        // "needs Administrator rights" di depan kalimat ini, dan pengguna akan
        // menjalankan ulang sebagai Administrator padahal itu tidak menolong.
        return Error::config(format!(
            "hosts file {} is open in another program (an antivirus or an editor is holding it). Close that program and try again",
            path.display()
        ));
    }
    if err.kind() == ErrorKind::PermissionDenied {
        if hanya_baca(path) {
            return Error::config(format!(
                "hosts file {} is marked read-only, so it cannot be written. Clear the read-only attribute on that file, then try again",
                path.display()
            ));
        }
        // Sebabnya bisa dua: berkasnya butuh hak Administrator, atau izin
        // foldernya yang tidak memberi akses tulis. Pesan lama hanya menyebut
        // Administrator, jadi pengguna menjalankan ulang sebagai Administrator
        // padahal masalahnya izin. Sekarang gejala yang disebut, bukan sebab.
        return Error::ElevationRequired(format!(
            "hosts file {} cannot be written: check the file and folder permissions, and run Larasan as Administrator",
            path.display()
        ));
    }
    Error::io(path, err)
}

/// Menulis hosts, dengan tiga percobaan ulang singkat khusus untuk berkas yang
/// ditahan program lain. Antivirus biasanya melepas kunci dalam hitungan
/// milidetik, dan satu percobaan ulang menghilangkan sebagian besar keluhan.
fn tulis_dengan_ulang(path: &Path, isi: &[u8]) -> Result<()> {
    let mut percobaan = 0;
    loop {
        match crate::paths::write_atomic(path, isi) {
            Ok(()) => return Ok(()),
            Err(err) => {
                let ditahan = match &err {
                    Error::Io { source, .. } => ditahan_program_lain(source),
                    _ => false,
                };
                if !ditahan || percobaan >= 2 {
                    return Err(elevation_error(path, err));
                }
                percobaan += 1;
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
        }
    }
}

/// Nomor baris (1-based) yang bukan UTF-8 sah. hosts Windows sering memuat
/// byte ANSI dari alat lama; baris seperti itu tidak boleh membuat seluruh
/// fitur hosts gagal, tetapi pengguna harus tahu di mana barisnya.
pub fn baris_tak_terbaca(original: &[u8]) -> Vec<usize> {
    let mut hasil = Vec::new();
    let mut nomor = 1;
    let mut mulai = 0usize;
    for (posisi, byte) in original.iter().enumerate() {
        if *byte == b'\n' {
            if std::str::from_utf8(&original[mulai..posisi]).is_err() {
                hasil.push(nomor);
            }
            nomor += 1;
            mulai = posisi + 1;
        }
    }
    if mulai < original.len() && std::str::from_utf8(&original[mulai..]).is_err() {
        hasil.push(nomor);
    }
    hasil
}

fn elevation_error(path: &Path, err: Error) -> Error {
    match err {
        Error::Io { source, .. } if source.kind() == ErrorKind::PermissionDenied => {
            elevation(path, source)
        }
        other => other,
    }
}

#[cfg(test)]
mod tests {

    /// B-23: blok Larasan yang penutupnya hilang dilaporkan isinya, dan Sync
    /// sites (jalur eksplisit) menulis ulang blok tanpa meninggalkan baris lama.
    ///
    /// Diuji untuk baris berisi spasi maupun tab, dan untuk berkas berakhir
    /// baris LF maupun CRLF: berkas hosts Windows memakai CRLF, dan blok yang
    /// ditulis Larasan memakai tab, jadi bentuk baris lama bisa berbeda dari
    /// bentuk blok baru.
    #[test]
    fn blok_tanpa_penutup_dilaporkan_dan_dibersihkan_saat_sync() {
        for (nama, nl, pemisah) in [
            ("LF dan spasi", "\n", " "),
            ("LF dan tab", "\n", "\t"),
            ("CRLF dan spasi", "\r\n", " "),
            ("CRLF dan tab", "\r\n", "\t"),
        ] {
            let isi = format!(
                "127.0.0.1 localhost{nl}{BEGIN}{nl}127.0.0.1{pemisah}a.test{nl}127.0.0.1{pemisah}b.test{nl}",
                nl = nl,
                BEGIN = BEGIN,
                pemisah = pemisah
            );
            let sisa = sisa_tanpa_penutup(&isi, "lama");
            assert_eq!(
                sisa,
                vec![
                    format!("127.0.0.1{pemisah}a.test"),
                    format!("127.0.0.1{pemisah}b.test"),
                ],
                "{nama}: baris yang tertinggal harus disebut apa adanya"
            );

            // Blok yang utuh tidak dilaporkan.
            let utuh = apply_block(&isi, &[("127.0.0.1".to_string(), "a.test".to_string())]);
            assert!(
                sisa_tanpa_penutup(&utuh, "lama").is_empty(),
                "{nama}: blok yang utuh tidak boleh dilaporkan: {utuh}"
            );

            // Sync sites menulis ulang: baris lama tidak boleh tertinggal.
            let baru = apply_block(&isi, &[("127.0.0.1".to_string(), "c.test".to_string())]);
            assert!(
                !baru.contains("a.test") && !baru.contains("b.test"),
                "{nama}: baris blok lama harus hilang sesudah sync: {baru}"
            );
            assert!(
                baru.contains("c.test"),
                "{nama}: entri baru harus ada: {baru}"
            );
            assert!(
                baru.contains("127.0.0.1 localhost"),
                "{nama}: baris pengguna utuh: {baru}"
            );
            if nl == "\r\n" {
                assert!(
                    baru.contains("\r\n"),
                    "{nama}: akhir baris CRLF harus dipertahankan: {baru:?}"
                );
            }
        }
    }

    use super::*;

    fn entries() -> Vec<(String, String)> {
        vec![
            ("127.0.0.1".to_string(), "blog.test".to_string()),
            ("127.0.0.1".to_string(), "toko.test".to_string()),
        ]
    }

    #[test]
    fn menambah_blok_ke_file_kosong() {
        let result = apply_block("", &entries());
        assert!(result.contains(BEGIN));
        assert!(result.contains("127.0.0.1\tblog.test"));
        assert!(result.contains(END));
        assert_eq!(parse_block(&result).len(), 2);
    }

    #[test]
    fn baris_pengguna_tidak_hilang() {
        let existing = "127.0.0.1 localhost\n10.0.0.5 nas.local\n";
        let result = apply_block(existing, &entries());
        assert!(result.contains("127.0.0.1 localhost"));
        assert!(result.contains("10.0.0.5 nas.local"));
        assert_eq!(parse_block(&result).len(), 2);
    }

    #[test]
    fn baris_pengguna_untuk_host_yang_sama_dilaporkan() {
        // B-10: baris di luar blok tidak diubah, tetapi harus terlihat.
        let existing = "127.0.0.1 localhost\n10.0.0.5 blog.test # dari aplikasi lain\n# blog.test di komentar\n";
        let temuan = conflicting_lines(existing, &entries());
        assert_eq!(temuan, vec!["10.0.0.5 blog.test".to_string()]);
    }

    #[test]
    fn blok_terkelola_sendiri_bukan_temuan() {
        let teks = apply_block("127.0.0.1 localhost\n", &entries());
        assert!(
            conflicting_lines(&teks, &entries()).is_empty(),
            "entri di dalam blok terkelola bukan konflik"
        );
    }

    #[test]
    fn host_lain_di_luar_blok_bukan_temuan() {
        let teks = "10.0.0.5 nas.local\n";
        assert!(conflicting_lines(teks, &entries()).is_empty());
    }

    #[test]
    fn mengganti_blok_lama_tidak_menggandakan() {
        let first = apply_block("127.0.0.1 localhost\n", &entries());
        let second = apply_block(&first, &[("127.0.0.1".into(), "baru.test".into())]);
        assert_eq!(second.matches(BEGIN).count(), 1);
        assert_eq!(second.matches(END).count(), 1);
        let parsed = parse_block(&second);
        assert_eq!(
            parsed,
            vec![("127.0.0.1".to_string(), "baru.test".to_string())]
        );
        assert!(second.contains("127.0.0.1 localhost"));
    }

    #[test]
    fn menghapus_blok_menyisakan_sisanya() {
        let existing = "127.0.0.1 localhost\n";
        let with_block = apply_block(existing, &entries());
        let stripped = strip_block(&with_block);
        assert!(!stripped.contains(BEGIN));
        assert!(stripped.contains("127.0.0.1 localhost"));
        assert!(parse_block(&stripped).is_empty());
    }

    #[test]
    fn crlf_dipertahankan() {
        let existing = "127.0.0.1 localhost\r\n";
        let result = apply_block(existing, &entries());
        assert!(result.contains("\r\n"));
        assert!(!result.contains("\n\n"));
    }

    #[test]
    fn sync_file_mencadangkan_dan_idempoten() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("hosts");
        std::fs::write(&path, "127.0.0.1 localhost\n").expect("tulis");

        assert!(sync_file(&path, &entries()).expect("sync pertama"));
        assert!(backup_path(&path).exists());
        assert!(!sync_file(&path, &entries()).expect("sync kedua"));
    }

    /// B-23: berkas hosts dengan blok Larasan yang penutupnya hilang ditolak,
    /// tidak diubah satu byte pun, dan pesannya menyebut barisnya serta bahwa
    /// berkasnya tidak diubah.
    #[test]
    fn blok_tanpa_penutup_ditolak_dan_berkas_tidak_diubah() {
        let dir = crate::testutil::tempdir_aman();
        let path = dir.path().join("hosts");
        let isi = format!(
            "127.0.0.1 localhost\n{}\n127.0.0.1 blog.test\n10.0.0.5 nas.local\n",
            begin_penanda("data-a")
        );
        std::fs::write(&path, &isi).expect("hosts");
        let hasil =
            sync_file_terperinci(&path, &[("127.0.0.1".into(), "toko.test".into())], "data-a");
        let pesan = hasil.expect_err("blok rusak harus ditolak").to_string();
        assert!(pesan.contains("closing marker is missing"), "{pesan}");
        assert!(
            pesan.contains("NOT changed"),
            "pesan harus menyebut berkas tidak diubah: {pesan}"
        );
        assert_eq!(
            std::fs::read_to_string(&path).expect("baca"),
            isi,
            "berkas hosts tidak boleh berubah sama sekali"
        );

        // Blok yang utuh tetap bekerja seperti biasa.
        let utuh = format!(
            "127.0.0.1 localhost\n{}\n127.0.0.1 blog.test\n{}\n",
            begin_penanda("data-a"),
            end_penanda("data-a")
        );
        std::fs::write(&path, &utuh).expect("hosts utuh");
        let (berubah, _) =
            sync_file_terperinci(&path, &[("127.0.0.1".into(), "toko.test".into())], "data-a")
                .expect("blok utuh harus bisa disinkronkan");
        assert!(berubah);
        assert!(
            std::fs::read_to_string(&path)
                .expect("baca")
                .contains("toko.test"),
            "entri baru harus tertulis"
        );
    }

    #[test]
    fn blok_tanpa_end_tidak_menghapus_baris_pengguna() {
        let existing = format!(
            "127.0.0.1 localhost\n{BEGIN}\n127.0.0.1 blog.test\n10.0.0.5 nas.local\n# catatan pengguna\n"
        );
        let result = apply_block(&existing, &entries());
        assert!(
            result.contains("10.0.0.5 nas.local"),
            "baris pengguna di bawah blok tanpa END tidak boleh hilang: {result}"
        );
        assert!(result.contains("# catatan pengguna"));
        assert!(result.contains("127.0.0.1 localhost"));
        assert_eq!(result.matches(BEGIN).count(), 1);
        assert_eq!(result.matches(END).count(), 1);
    }

    #[test]
    fn strip_block_tanpa_end_mempertahankan_baris_pengguna() {
        let existing = format!("{BEGIN}\n127.0.0.1 blog.test\n10.0.0.5 nas.local\n");
        let stripped = strip_block(&existing);
        assert!(!stripped.contains(BEGIN));
        assert!(
            stripped.contains("10.0.0.5 nas.local"),
            "baris pengguna tidak boleh hilang: {stripped}"
        );
    }

    #[test]
    fn sync_file_mencadangkan_sekali_sebelum_perubahan_pertama() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("hosts");
        let asli = "127.0.0.1 localhost\n";
        std::fs::write(&path, asli).expect("tulis");

        assert!(sync_file(&path, &entries()).expect("sync pertama"));
        assert!(
            sync_file(&path, &[("127.0.0.1".to_string(), "lain.test".to_string())])
                .expect("sync kedua")
        );

        let cadangan = std::fs::read_to_string(backup_path(&path)).expect("baca cadangan");
        assert_eq!(
            cadangan, asli,
            "cadangan harus tetap berisi isi asli, bukan hasil antara"
        );
    }

    #[test]
    fn sync_file_tidak_meninggalkan_berkas_sementara() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("hosts");
        std::fs::write(&path, "127.0.0.1 localhost\n").expect("tulis");
        sync_file(&path, &entries()).expect("sync");

        let mut nama: Vec<String> = std::fs::read_dir(dir.path())
            .expect("baca")
            .map(|entry| {
                entry
                    .expect("entry")
                    .file_name()
                    .to_string_lossy()
                    .to_string()
            })
            .collect();
        nama.sort();
        assert_eq!(
            nama,
            vec!["hosts".to_string(), "hosts.larasan.bak".to_string()],
            "hanya hosts dan cadangannya yang boleh tertinggal"
        );
    }

    #[cfg(unix)]
    #[test]
    fn sync_file_tanpa_izin_mengembalikan_elevation_required() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("hosts");
        std::fs::write(&path, "127.0.0.1 localhost\n").expect("tulis");

        let asli = std::fs::metadata(dir.path())
            .expect("metadata")
            .permissions();
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o555))
            .expect("chmod");
        let result = sync_file(&path, &entries());
        std::fs::set_permissions(dir.path(), asli).expect("chmod balik");

        assert!(
            matches!(result, Err(Error::ElevationRequired(_))),
            "penolakan izin harus menjadi ElevationRequired, bukan Io: {result:?}"
        );
        let isi = std::fs::read_to_string(&path).expect("baca");
        assert_eq!(isi, "127.0.0.1 localhost\n", "hosts tidak boleh berubah");
    }
}

#[cfg(test)]
mod tes_h1_ht1 {
    use super::*;

    fn entri() -> Vec<(String, String)> {
        vec![("127.0.0.1".to_string(), "situs-a.test".to_string())]
    }

    fn temp_hosts(isi: &[u8]) -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = crate::testutil::tempdir_aman();
        let path = dir.path().join("hosts");
        std::fs::write(&path, isi).expect("hosts awal");
        (dir, path)
    }

    #[test]
    fn h1_hosts_ansi_1252_utuh_dan_blok_tetap_ditulis() {
        // Berkas gaya Windows: CRLF, komentar ANSI 1252 (0xE9 = é), dan nama
        // .test milik pengguna lain.
        let mut asli: Vec<u8> = Vec::new();
        asli.extend_from_slice(b"# Caf\xE9 punya pengguna\r\n");
        asli.extend_from_slice(b"10.0.0.5\tlain.test\r\n");
        asli.extend_from_slice(b"127.0.0.1\tlocalhost\r\n");
        let (_dir, path) = temp_hosts(&asli);

        let (berubah, tak_terbaca) = sync_file_terperinci(&path, &entri(), "uji").expect("sync");
        assert!(berubah, "blok Larasan harus ditulis");
        assert_eq!(tak_terbaca, vec![1], "baris 1 bukan UTF-8 sah");

        let baru = std::fs::read(&path).expect("hosts baru");
        // Di luar blok: byte demi byte, termasuk 0xE9 dan CRLF.
        assert!(
            baru.starts_with(b"# Caf\xE9 punya pengguna\r\n"),
            "komentar ANSI harus utuh: {:?}",
            String::from_utf8_lossy(&baru)
        );
        assert!(
            baru.windows(b"10.0.0.5\tlain.test\r\n".len())
                .any(|jendela| jendela == b"10.0.0.5\tlain.test\r\n"),
            "nama .test lain harus utuh"
        );
        assert!(
            baru.windows(b"127.0.0.1\tlocalhost".len())
                .any(|jendela| jendela == b"127.0.0.1\tlocalhost"),
            "localhost harus utuh"
        );
        // Blok Larasan tertulis, dan hanya satu blok.
        let teks = String::from_utf8_lossy(&baru);
        assert!(teks.contains("127.0.0.1\tsitus-a.test"), "{teks}");
        assert_eq!(teks.matches("# >>> larasan (").count(), 1, "{teks}");
        // Sync kedua: tidak ada perubahan, tidak menulis.
        let (berubah_lagi, _) = sync_file_terperinci(&path, &entri(), "uji").expect("sync kedua");
        assert!(!berubah_lagi);
    }

    #[test]
    fn h1_nomor_baris_tak_terbaca_dilaporkan_dengan_benar() {
        let isi: &[u8] = b"baris satu\nbaris \xE9 dua\nbaris tiga\n";
        assert_eq!(baris_tak_terbaca(isi), vec![2]);
        assert!(baris_tak_terbaca(b"semua utf8\n").is_empty());
    }

    #[test]
    fn ht1_tiga_sebab_tiga_pesan_berbeda() {
        let (_dir, path) = temp_hosts(b"127.0.0.1 localhost\r\n");

        // 1) Ditahan program lain (sharing violation 32).
        let pesan = elevation(&path, std::io::Error::from_raw_os_error(32)).to_string();
        assert!(pesan.contains("another program"), "{pesan}");
        assert!(
            pesan.contains("antivirus") || pesan.contains("editor"),
            "{pesan}"
        );
        assert!(
            !pesan.contains("Administrator"),
            "bukan soal hak akses: {pesan}"
        );

        // 2) Hak akses benar-benar kurang (access denied 5, berkas biasa).
        // Kind dipakai, bukan nomor: di Windows access denied = 5, di Linux
        // errno 5 justru EIO.
        let ditolak = || std::io::Error::new(ErrorKind::PermissionDenied, "access denied");
        let pesan = elevation(&path, ditolak()).to_string();
        // Sebabnya bisa hak Administrator atau izin folder, jadi pesannya
        // menyebut gejala dan kedua kemungkinan, bukan hanya satu sebab.
        assert!(pesan.contains("permissions"), "{pesan}");
        assert!(pesan.contains("Administrator"), "{pesan}");
        assert!(!pesan.contains("read-only"), "{pesan}");

        // 3) Berkas ber-atribut hanya-baca (access denied 5 + atribut).
        let mut perms = std::fs::metadata(&path).expect("meta").permissions();
        perms.set_readonly(true);
        std::fs::set_permissions(&path, perms).expect("readonly");
        assert!(hanya_baca(&path));
        let pesan = elevation(&path, ditolak()).to_string();
        assert!(pesan.contains("read-only"), "{pesan}");
        // Pesan menyebut langkah berikutnya, bukan menjanjikan tindakan yang
        // tidak pernah dijalankan aplikasi: dulu kalimatnya berbunyi "Larasan
        // can clear the read-only attribute for you", padahal fungsi itu tidak
        // punya pemanggil sama sekali.
        assert!(
            pesan.contains("Clear the read-only attribute"),
            "pengguna harus diberi langkah berikutnya: {pesan}"
        );
        assert!(
            !pesan.contains("Larasan can clear"),
            "jangan menjanjikan tindakan yang tidak dijalankan: {pesan}"
        );
        // Membersihkan atribut hanya terjadi kalau dipanggil.
        bersihkan_hanya_baca(&path).expect("bersihkan");
        assert!(!hanya_baca(&path));
    }

    #[test]
    fn ht1_galat_lain_tetap_galat_berkas_biasa() {
        let (_dir, path) = temp_hosts(b"");
        let err = elevation(&path, std::io::Error::from_raw_os_error(2));
        assert!(
            matches!(err, Error::Io { .. }),
            "bukan galat hak akses: {err}"
        );
    }
}

#[cfg(test)]
mod tes_d2 {
    use super::*;

    fn entri(host: &str) -> Vec<(String, String)> {
        vec![("127.0.0.1".to_string(), host.to_string())]
    }

    #[test]
    fn d2_penanda_berbeda_per_folder_data_dan_stabil() {
        let a = identitas(Path::new("C:/larasan-a/data"));
        let b = identitas(Path::new("D:/larasan-b/data"));
        assert_eq!(a.len(), 8, "identitas berupa 8 digit heksadesimal: {a}");
        assert_ne!(
            a, b,
            "dua folder data berbeda harus menghasilkan penanda berbeda"
        );
        assert_eq!(
            a,
            identitas(Path::new("C:/larasan-a/data")),
            "folder data yang sama harus selalu menghasilkan penanda yang sama"
        );
        // Pemisah Windows dan Unix untuk folder yang sama tidak mengubah sidik.
        assert_eq!(a, identitas(Path::new("C:\\larasan-a\\data")));
    }

    #[test]
    fn d2_dua_salinan_punya_blok_sendiri_di_satu_berkas() {
        let a = identitas(Path::new("C:/salinan-a/data"));
        let b = identitas(Path::new("D:/salinan-b/data"));
        let satu = apply_block_bytes(b"127.0.0.1\tlocalhost\n", &entri("situs-a.test"), &a);
        let dua = apply_block_bytes(&satu, &entri("situs-b.test"), &b);
        let teks = String::from_utf8_lossy(&dua).to_string();
        assert!(teks.contains(&begin_penanda(&a)), "{teks}");
        assert!(teks.contains(&begin_penanda(&b)), "{teks}");
        assert!(
            teks.contains("situs-a.test") && teks.contains("situs-b.test"),
            "{teks}"
        );
        assert_eq!(teks.matches("# >>> larasan (").count(), 2, "{teks}");

        // Salinan A menulis ulang bloknya: blok B dan entrinya tetap utuh.
        let tiga = apply_block_bytes(&dua, &entri("situs-a2.test"), &a);
        let teks = String::from_utf8_lossy(&tiga).to_string();
        assert!(
            teks.contains(&begin_penanda(&b)),
            "blok B tidak boleh hilang: {teks}"
        );
        assert!(teks.contains("situs-b.test"), "{teks}");
        assert!(teks.contains("situs-a2.test"), "{teks}");
        assert!(
            !teks.contains("situs-a.test"),
            "blok A diganti, bukan digandakan: {teks}"
        );

        // Entri salinan lain bukan konflik pengguna.
        assert!(
            conflicting_lines(&teks, &entri("situs-b.test")).is_empty(),
            "{teks}"
        );
        // parse_block hanya membaca blok milik id yang diminta.
        assert_eq!(parse_block_id(&teks, &a).len(), 1);
        assert_eq!(parse_block_id(&teks, &b).len(), 1);
    }

    /// Proses anak yang memegang kunci hosts beberapa detik. Dijalankan hanya
    /// oleh tes di bawah, lewat exe tes ini sendiri dengan `--ignored --exact`,
    /// supaya tidak bergantung pada perintah luar yang berbeda per sistem.
    #[test]
    #[ignore]
    fn proses_penahan() {
        let hosts = std::path::PathBuf::from(
            std::env::var("LARASAN_HOSTS_UJI").expect("LARASAN_HOSTS_UJI"),
        );
        let data =
            std::path::PathBuf::from(std::env::var("LARASAN_DATA_UJI").expect("LARASAN_DATA_UJI"));
        let kunci = ambil_kunci(&hosts, &data).expect("kunci anak");
        std::thread::sleep(std::time::Duration::from_secs(4));
        drop(kunci);
    }

    #[test]
    fn d2_salinan_lain_yang_memegang_hosts_menolak_dengan_pesan_jelas() {
        let dir = crate::testutil::tempdir_aman();
        let hosts = dir.path().join("hosts");
        std::fs::write(&hosts, "127.0.0.1\tlocalhost\n").expect("hosts awal");
        let data_anak = dir.path().join("data-anak");
        let data_ibu = dir.path().join("data-ibu");

        let mut anak = std::process::Command::new(std::env::current_exe().expect("exe tes"))
            .args([
                "--ignored",
                "--exact",
                "hosts::tes_d2::proses_penahan",
                "--nocapture",
            ])
            .env("LARASAN_HOSTS_UJI", &hosts)
            .env("LARASAN_DATA_UJI", &data_anak)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("jalankan proses penahan");

        // Tunggu sampai kunci benar-benar dipegang anak.
        let kunci = kunci_path(&hosts);
        for _ in 0..100 {
            if kunci.exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert!(kunci.exists(), "proses anak harus memegang kunci hosts");

        let err = ambil_kunci(&hosts, &data_ibu).expect_err("salinan lain harus ditolak");
        let pesan = err.to_string();
        assert!(pesan.contains("another Larasan copy"), "{pesan}");
        assert!(
            pesan.contains("data-anak"),
            "folder data pemegang harus disebut: {pesan}"
        );
        assert!(
            pesan.to_lowercase().contains("larasan"),
            "jalur exe pemegang harus disebut: {pesan}"
        );

        // Sesudah pemegang selesai, kunci bisa diambil tanpa menghapus apa pun.
        let _ = anak.wait();
        let kunci =
            ambil_kunci(&hosts, &data_ibu).expect("kunci bisa diambil sesudah pemegang selesai");
        drop(kunci);
        assert!(!kunci_path(&hosts).exists(), "kunci dihapus saat dilepas");
    }

    #[test]
    fn d2_kunci_sisa_dari_pemegang_mati_dipakai_ulang() {
        let dir = crate::testutil::tempdir_aman();
        let hosts = dir.path().join("hosts");
        let kunci = kunci_path(&hosts);
        // Kunci sisa: PID yang tidak dipakai proses hidup.
        let mut calon = std::process::id().saturating_add(100_000);
        while crate::platform::pid_alive(calon) {
            calon += 1;
        }
        std::fs::write(&kunci, format!("{calon}\n/tidak/ada/larasan.exe\n")).expect("kunci sisa");
        let pegangan = ambil_kunci(&hosts, dir.path()).expect("kunci sisa tidak boleh memblokir");
        assert!(kunci.exists(), "kunci baru harus tertulis");
        drop(pegangan);
    }
}

/// Tes khusus Windows untuk fungsi di balik kedua tombol hosts. Hanya berjalan
/// di runner Windows; di Linux seluruh modul dilewati dengan nama yang jelas.
/// Tidak pernah menyentuh berkas hosts sungguhan: semuanya di folder sementara.
#[cfg(windows)]
#[cfg(test)]
mod tes_windows_hosts {
    use super::*;

    #[test]
    fn windows_atribut_hanya_baca_dibersihkan_dan_blok_ditulis() {
        let dir = crate::testutil::tempdir_aman();
        let path = dir.path().join("hosts");
        std::fs::write(&path, "127.0.0.1\tlocalhost\r\n").expect("hosts uji");

        // Atribut sebelum: hanya-baca.
        let mut perms = std::fs::metadata(&path).expect("meta").permissions();
        perms.set_readonly(true);
        std::fs::set_permissions(&path, perms).expect("set readonly");
        assert!(
            hanya_baca(&path),
            "prasyarat: berkas harus ber-atribut hanya-baca"
        );

        // Fungsi di balik tombol Clear read-only.
        bersihkan_hanya_baca(&path).expect("bersihkan atribut");
        assert!(
            !hanya_baca(&path),
            "atribut hanya-baca harus hilang sesudah dibersihkan"
        );

        // Fungsi di balik tombol Write hosts now.
        let id = identitas(&dir.path().join("data"));
        let (berubah, tak_terbaca) =
            sync_file_terperinci(&path, &[("127.0.0.1".into(), "situs.test".into())], &id)
                .expect("tulis blok");
        assert!(berubah, "blok harus tertulis");
        assert!(tak_terbaca.is_empty(), "berkas uji seluruhnya ASCII");

        let isi = std::fs::read_to_string(&path).expect("baca hasil");
        assert!(isi.contains(&begin_penanda(&id)), "{isi}");
        assert!(isi.contains("127.0.0.1\tsitus.test"), "{isi}");
        assert!(
            isi.contains("localhost"),
            "baris pengguna tidak boleh hilang: {isi}"
        );
        // CRLF berkas asli dipertahankan.
        assert!(isi.contains("\r\n"), "akhir baris CRLF harus dipertahankan");
    }
}
