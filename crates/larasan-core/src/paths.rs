//! Tata letak folder portable.
//!
//! Semua yang dibutuhkan Larasan berada di dalam satu folder (root). Path
//! selalu dibentuk dari root, tidak pernah dari path absolut sistem, supaya
//! folder bisa dipindah atau disalin ke USB dan tetap jalan.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::error::{Error, Result};

pub const ROOT_ENV: &str = "LARASAN_ROOT";

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Menulis berkas lewat berkas sementara di folder yang sama, lalu rename.
/// Kalau penulisan gagal, berkas lama tidak tersentuh dan berkas sementara
/// dibersihkan. Galat selalu menunjuk path tujuan, bukan path sementara, supaya
/// pesan ke pengguna menyebut berkas yang mereka kenal.
/// Kalimat galat untuk kegagalan menulis berkas, dengan sebab yang bisa
/// ditindaklanjuti.
///
/// Windows 32/33 berarti berkasnya sedang dibuka program lain (antivirus,
/// editor, klien sinkron). Itu bukan soal izin: menyuruh pengguna memeriksa
/// izin folder membuatnya mencari masalah di tempat yang salah.
pub fn pesan_galat_tulis(path: &Path, err: &std::io::Error) -> String {
    // Windows 32 (sharing violation) dan 33 (lock violation): berkasnya sedang
    // dibuka program lain, termasuk lewat share jaringan atau klien sinkron.
    if matches!(err.raw_os_error(), Some(32) | Some(33)) {
        return format!(
            "could not write {}: the file is open in another program (an antivirus, an editor, a sync client, or a program reading it over the network). Close that program and try again",
            path.display()
        );
    }
    match err.kind() {
        // Windows 112 dan Linux 28 sama-sama sampai di sini.
        std::io::ErrorKind::StorageFull => format!(
            "could not write {}: the disk is full. Free some space and try again ({err})",
            path.display()
        ),
        std::io::ErrorKind::PermissionDenied => format!(
            "could not write {}: the file or its folder is read-only, or this Windows user may not write it. Clear the read-only attribute on the file, check the folder permissions, and run Larasan as Administrator if the file belongs to Windows ({err})",
            path.display()
        ),
        _ => format!("could not write {}: {err}", path.display()),
    }
}

/// Kalimat galat saat folder dasar Larasan tidak bisa dibuat.
///
/// Folder yang tidak bisa ditulis bukan kesalahan pengguna, tetapi juga tidak
/// bisa diperbaiki aplikasi: satu-satunya jalan keluar adalah memindahkan
/// folder Larasan, dan itu harus disebutkan, bukan disimpulkan sendiri.
pub fn pesan_folder_tidak_bisa_dibuat(dir: &Path, err: &std::io::Error) -> String {
    format!(
        "Larasan cannot create the folder {}: {err}. Larasan must live in a folder your user can write to: move the Larasan folder somewhere like Documents, then start Larasan again",
        dir.display()
    )
}

pub fn write_atomic(path: &Path, contents: &[u8]) -> Result<()> {
    let dir = path
        .parent()
        .ok_or_else(|| Error::config(format!("{} has no parent folder", path.display())))?;
    let name = path
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_default();
    // N-23: nama sementara bisa bentrok dengan sisa proses yang dibunuh
    // sebelum rename, terutama karena PID bisa dipakai ulang. Coba beberapa
    // nama, dan laporkan galat atas nama berkas sementara yang benar-benar
    // bentrok, bukan nama tujuan.
    let mut berkas = None;
    // Galat mentah disimpan, bukan Error yang sudah membawa nama berkas
    // sementara: pesan akhir harus menyebut berkas TUJUAN, karena itulah yang
    // ingin ditulis pengguna.
    let mut last_error: Option<std::io::Error> = None;
    for _ in 0..3 {
        let urut = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let mut nama = name.clone();
        nama.push(format!(".larasan-{}-{urut}.tmp", std::process::id()));
        let calon = dir.join(nama);
        // create_new, bukan create: symlink yang ditanam di nama berkas
        // sementara tidak boleh diikuti dan ditulisi.
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&calon)
        {
            Ok(file) => {
                berkas = Some((file, calon));
                break;
            }
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                // Sisa berkas sementara milik kita sendiri: buang lalu coba
                // nama berikutnya.
                let _ = std::fs::remove_file(&calon);
                last_error = Some(err);
            }
            Err(err) => {
                last_error = Some(err);
                break;
            }
        }
    }
    let Some((file, temp)) = berkas else {
        // Pesan menyebut berkas tujuan dan sebabnya. Nama berkas sementara
        // tidak berarti apa pun bagi pengguna, dan dulu itulah yang muncul di
        // layar.
        let sebab = last_error
            .map(|err| err.to_string())
            .unwrap_or_else(|| "no temporary file could be created".to_string());
        return Err(Error::msg(format!(
            "could not write {}: a temporary file could not be created in the same folder ({sebab})",
            path.display()
        )));
    };

    let hasil = (|| -> Result<()> {
        let mut file = file;
        file.write_all(contents).map_err(|e| Error::io(path, e))?;
        file.sync_all().map_err(|e| Error::io(path, e))?;
        drop(file);
        std::fs::rename(&temp, path).map_err(|e| Error::msg(pesan_galat_tulis(path, &e)))
    })();
    if hasil.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    hasil
}

/// Memindahkan folder ke lokasi baru. `rename` dipakai lebih dulu karena
/// cepat dan atomik; kalau gagal karena beda volume, isinya disalin lalu
/// sumbernya dihapus. Salinan ganda tanpa pemberitahuan tidak boleh terjadi:
/// kegagalan apa pun dikembalikan sebagai galat.
/// Nama path yang belum dipakai, dengan akhiran `-lama`, `-lama2`, dan
/// seterusnya. Dipakai untuk menyimpan sisa folder yang tidak boleh dihapus.
fn path_unik(dasar: &Path) -> PathBuf {
    let mut kandidat = {
        let mut nama = dasar.as_os_str().to_os_string();
        nama.push("-lama");
        PathBuf::from(nama)
    };
    let mut nomor = 2;
    while kandidat.exists() {
        let mut nama = dasar.as_os_str().to_os_string();
        nama.push(format!("-lama{nomor}"));
        kandidat = PathBuf::from(nama);
        nomor += 1;
    }
    kandidat
}

fn pindahkan_folder(lama: &Path, baru: &Path) -> std::io::Result<()> {
    if let Some(parent) = baru.parent() {
        std::fs::create_dir_all(parent)?;
    }
    match std::fs::rename(lama, baru) {
        Ok(()) => Ok(()),
        Err(_) => {
            // P2-1 audit: salinan dibuat di folder saudara sementara
            // (`<tujuan>.migrasi`) lalu di-rename ke tempat akhir hanya setelah
            // lengkap. Kegagalan di tengah tidak boleh meninggalkan folder
            // tujuan setengah isi yang kemudian dipakai aplikasi.
            // Nama sementara sendiri, bukan `<tujuan>.migrasi`: nama itu milik
            // sisa migrasi pengguna dan tidak boleh disentuh proses ini (B-34).
            let sementara = {
                let mut nama = baru.as_os_str().to_os_string();
                nama.push(".larasan-baru");
                PathBuf::from(nama)
            };
            // B-34: sisa `.migrasi` tidak boleh dihapus di sini. Dulu baris ini
            // menghapus folder sisa yang mungkin satu-satunya salinan berkas
            // pengguna, padahal catatan aplikasi baru saja menyebutnya
            // "disimpan". Sisa dipindahkan ke nama lain, bukan dibuang.
            if sementara.exists() {
                let simpan = path_unik(&sementara);
                std::fs::rename(&sementara, &simpan)?;
            }
            if let Err(err) = salin_folder(lama, &sementara) {
                let _ = std::fs::remove_dir_all(&sementara);
                return Err(err);
            }
            if let Err(err) = std::fs::rename(&sementara, baru) {
                let _ = std::fs::remove_dir_all(&sementara);
                return Err(err);
            }
            std::fs::remove_dir_all(lama)
        }
    }
}

/// Membatasi izin folder hasil migrasi. `secrets` dan kunci privat sertifikat
/// hanya boleh dibaca pengguna sendiri; kegagalan dilaporkan, bukan diabaikan.
fn kunci_izin(folder: &Path, label: &str, catatan: &mut Vec<String>) {
    if label != "settings and data" && label != "site certificates" {
        return;
    }
    let rahasia = folder.join("secrets");
    let sasaran: Vec<PathBuf> = if label == "settings and data" {
        let mut daftar = vec![rahasia.clone()];
        if let Ok(isi) = std::fs::read_dir(&rahasia) {
            daftar.extend(isi.flatten().map(|item| item.path()));
        }
        daftar
    } else {
        // Sertifikat: hanya kunci privat yang dibatasi (berakhiran -key.pem),
        // sertifikat publiknya boleh dibaca siapa pun.
        let mut daftar = Vec::new();
        if let Ok(isi) = std::fs::read_dir(folder) {
            daftar.extend(isi.flatten().map(|item| item.path()).filter(|path| {
                path.file_name()
                    .map(|nama| nama.to_string_lossy().ends_with("-key.pem"))
                    .unwrap_or(false)
            }));
        }
        daftar
    };
    for path in sasaran {
        // Path yang tidak ada bukan kegagalan: folder `secrets` memang baru
        // dibuat saat rahasia pertama ditulis.
        if !path.exists() {
            continue;
        }
        // Folder memakai izin folder, berkas memakai izin berkas: 0600 pada
        // folder menghapus izin menelusuri di Unix, sehingga rahasia di
        // dalamnya tidak bisa dibuka siapa pun termasuk pemiliknya.
        let batasi = if path.is_dir() {
            crate::secret::restrict_acl_folder(&path)
        } else {
            crate::secret::restrict_acl(&path)
        };
        if let Err(err) = batasi {
            catatan.push(format!(
                "the permissions of {} could not be restricted ({err}); check that only your user can read it",
                path.display()
            ));
        }
    }
}

/// Nama isi sebuah folder (maksimal delapan), untuk menyebut apa yang
/// tertinggal saat pemindahan gagal.
fn daftar_isi(folder: &Path) -> Vec<String> {
    let Ok(isi) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut nama: Vec<String> = isi
        .flatten()
        .map(|item| item.file_name().to_string_lossy().to_string())
        .collect();
    nama.sort();
    nama.truncate(8);
    nama
}

/// Berkas di dalam `sisa` yang tidak punya pasangan berisi sama di `tujuan`
/// atau `sumber`. Dipakai sebelum menghapus sisa folder .migrasi: berkas yang
/// hanya ada di situ adalah satu-satunya salinan milik pengguna.
fn berkas_tanpa_pasangan(sisa: &Path, tujuan: &Path, sumber: &Path) -> Vec<String> {
    let mut hasil = Vec::new();
    let mut tumpuk = vec![sisa.to_path_buf()];
    while let Some(dir) = tumpuk.pop() {
        let Ok(isi) = std::fs::read_dir(&dir) else {
            continue;
        };
        for item in isi.flatten() {
            let path = item.path();
            if path.is_dir() {
                tumpuk.push(path);
                continue;
            }
            let relatif = match path.strip_prefix(sisa) {
                Ok(rel) => rel.to_path_buf(),
                Err(_) => continue,
            };
            let isi_berkas = std::fs::read(&path).unwrap_or_default();
            let ada_di = |dasar: &Path| {
                let kandidat = dasar.join(&relatif);
                std::fs::read(&kandidat)
                    .map(|isi| isi == isi_berkas)
                    .unwrap_or(false)
            };
            if !ada_di(tujuan) && !ada_di(sumber) {
                hasil.push(relatif.display().to_string());
            }
        }
    }
    hasil
}

/// Apakah path ini kosong: tidak ada berkas, dan tidak ada folder yang berisi.
/// Dipakai supaya folder kosong sisa pemindahan tidak dianggap sebagai isi.
pub(crate) fn folder_kosong(path: &Path) -> bool {
    if path.is_dir() {
        std::fs::read_dir(path)
            .map(|isi| isi.flatten().all(|item| folder_kosong(&item.path())))
            .unwrap_or(true)
    } else {
        false
    }
}

/// Apakah path ini tautan (symlink, atau junction di Windows) dan bukan folder
/// biasa. Junction tidak dilaporkan sebagai symlink oleh symlink_metadata,
/// tetapi read_link berhasil membacanya, jadi keduanya diperiksa.
fn adalah_tautan(path: &Path) -> bool {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => true,
        _ => std::fs::read_link(path).is_ok(),
    }
}

/// Hasil satu putaran penggabungan folder.
///
/// B-18: penyalinan dan penghapusan sengaja dipisah. Fase salin tidak
/// menghapus apa pun, jadi kalau satu berkas gagal disalin, folder lama masih
/// utuh dan pesan "the old files are still in the app folder" tetap benar.
/// Penghapusan sumber baru dijalankan setelah seluruh salinan berhasil.
#[derive(Default)]
struct HasilGabung {
    /// Nama relatif yang sudah ada di tujuan dan dibiarkan di folder lama.
    bentrok: Vec<String>,
    /// Berkas sumber yang isinya sudah ada di tujuan, siap dihapus.
    disalin: Vec<PathBuf>,
    /// Berkas atau folder tujuan yang baru dibuat, dipakai untuk gulung balik.
    dibuat: Vec<PathBuf>,
    /// Tautan yang sengaja dilewati beserta alasannya.
    tautan_dilewati: Vec<String>,
    /// Berkas lama yang isinya sudah sama persis di tujuan, jadi salinan
    /// lamanya dilepas.
    sama: Vec<String>,
}

/// Boleh tidaknya isi sebuah tautan disalin ke tujuan.
///
/// Tautan tidak pernah dibuat ulang: yang disalin isinya. Tetapi tautan yang
/// menunjuk ke dalam folder tujuan (atau ke folder induk tujuan) akan menyalin
/// folder ke dalam dirinya sendiri tanpa henti, dan tautan ke folder induknya
/// sendiri juga berputar. Ketiga keadaan itu ditolak; sisanya, termasuk tautan
/// ke luar folder sumber, disalin isinya.
fn boleh_disalin_tautan(tautan: &Path, sasaran: &Path, tujuan: &Path) -> bool {
    !(sasaran.starts_with(tujuan) || tujuan.starts_with(sasaran) || tautan.starts_with(sasaran))
}

/// Apakah dua berkas berisi byte yang sama. Dipakai untuk membedakan sisa
/// salinan yang aman dilepas dari berkas yang isinya berbeda.
fn berkas_sama(a: &Path, b: &Path) -> bool {
    match (std::fs::read(a), std::fs::read(b)) {
        (Ok(isi_a), Ok(isi_b)) => isi_a == isi_b,
        _ => false,
    }
}

/// Apakah folder ini berisi tautan yang menunjuk ke dalam folder tujuan, ke
/// folder induk tujuan, atau ke dirinya sendiri.
///
/// Dipakai untuk memilih jalur gabung, bukan jalur pindah: memindahkan folder
/// seperti itu apa adanya membawa tautannya ke folder situs, dan dengan
/// `Options FollowSymLinks` situs bisa menyajikan berkas situs lain lewat
/// `/tautan/<situs-lain>/`. Tautan rusak biasa (sasarannya sudah tidak ada)
/// tidak dihitung: memindahkannya tidak berbahaya.
fn ada_tautan_berbahaya(folder: &Path, tujuan: &Path) -> bool {
    fn jalan(folder: &Path, tujuan: &Path, kedalaman: u32) -> bool {
        if kedalaman > 32 {
            return false;
        }
        let Ok(isi) = std::fs::read_dir(folder) else {
            return false;
        };
        for item in isi.flatten() {
            let path = item.path();
            if adalah_tautan(&path) {
                match std::fs::canonicalize(&path) {
                    Ok(sasaran) => {
                        if !boleh_disalin_tautan(&path, &sasaran, tujuan) {
                            return true;
                        }
                    }
                    // Sasarannya tidak bisa diikuti. Kalau tautannya menunjuk
                    // ke dirinya sendiri, itu berbahaya; kalau sasarannya
                    // hilang, itu tautan rusak biasa.
                    Err(_) => {
                        if let Ok(mentah) = std::fs::read_link(&path) {
                            let mut dasar = mentah;
                            if dasar.is_relative() {
                                if let Some(induk) = path.parent() {
                                    dasar = induk.join(dasar);
                                }
                            }
                            if dasar == path {
                                return true;
                            }
                        }
                    }
                }
                continue;
            }
            if path.is_dir() && jalan(&path, tujuan, kedalaman + 1) {
                return true;
            }
        }
        false
    }
    jalan(folder, tujuan, 0)
}

/// Menggabungkan isi folder lama ke folder tujuan yang sudah berisi, per berkas,
/// tanpa menimpa apa pun. Nama yang sudah ada di tujuan dilaporkan dan berkas
/// lamanya dibiarkan di tempatnya, supaya tidak ada berkas pengguna yang hilang
/// atau tertimpa.
fn gabung_folder(
    lama: &Path,
    baru: &Path,
    dasar: &Path,
    hasil: &mut HasilGabung,
    gagal_hapus: &mut Vec<String>,
) -> std::io::Result<()> {
    let mut jalan = HasilGabung::default();
    match salin_gabung(lama, baru, dasar, &mut jalan) {
        Ok(()) => {
            hasil.bentrok.append(&mut jalan.bentrok);
            hasil.tautan_dilewati.append(&mut jalan.tautan_dilewati);
            hasil.sama.append(&mut jalan.sama);
            hapus_sumber(&jalan.disalin, gagal_hapus);
            // Folder sumber yang isinya sudah pindah semua ikut dilepas. Dulu
            // folder kosongnya tertinggal, dan folder lama yang "masih berisi"
            // memicu layar kegagalan padahal migrasinya berhasil.
            bersihkan_folder_kosong(lama);
            Ok(())
        }
        Err(err) => {
            // Gulung balik: hanya berkas tujuan yang benar-benar baru dibuat
            // yang dilepas, dan folder lama tidak pernah disentuh.
            for path in jalan.dibuat.iter().rev() {
                let _ = std::fs::remove_file(path).or_else(|_| std::fs::remove_dir_all(path));
            }
            Err(err)
        }
    }
}

/// Fase salin: menyalin semua yang belum ada di tujuan, tanpa menghapus apa pun
/// di folder lama.
fn salin_gabung(
    lama: &Path,
    baru: &Path,
    dasar: &Path,
    hasil: &mut HasilGabung,
) -> std::io::Result<()> {
    std::fs::create_dir_all(baru)?;
    for item in std::fs::read_dir(lama)? {
        let item = item?;
        let path = item.path();
        let relatif = path
            .strip_prefix(dasar)
            .map(|rel| rel.to_path_buf())
            .unwrap_or_else(|_| path.clone());
        let tujuan = baru.join(item.file_name());
        let tautan = adalah_tautan(&path);
        let jenis = item.file_type()?;
        if jenis.is_dir() && !tautan {
            salin_gabung(&path, &tujuan, dasar, hasil)?;
            continue;
        }
        if tujuan.exists() {
            // M-1: crash di antara menyalin dan menghapus meninggalkan dua
            // salinan. Kalau isi tujuan sama persis, sumber ini hanya sisa:
            // salinannya sudah lengkap, jadi berkas lama boleh dilepas. Berkas
            // yang isinya BERBEDA tidak pernah dilepas, karena bisa jadi
            // suntingan pengguna sesudah salinan dibuat.
            if berkas_sama(&path, &tujuan) {
                hasil.sama.push(relatif.display().to_string());
                hasil.disalin.push(path);
                continue;
            }
            hasil.bentrok.push(relatif.display().to_string());
            continue;
        }
        if tautan {
            // B-18: dulu tautan jatuh ke fs::copy. Untuk tautan ke folder,
            // fs::copy gagal dan penggabungan berhenti di tengah; untuk tautan
            // ke berkas, isi sasarannya disalin tanpa diperiksa ke mana
            // tautannya menunjuk.
            let sasaran = match std::fs::canonicalize(&path) {
                Ok(sasaran) => sasaran,
                Err(err) => {
                    // Tautan rusak: sasarannya sudah tidak ada, jadi tidak ada
                    // yang bisa disalin. Tautannya dibiarkan di folder lama dan
                    // dilaporkan, bukan menggagalkan seluruh migrasi.
                    hasil
                        .tautan_dilewati
                        .push(format!("{} (target is gone: {err})", relatif.display()));
                    continue;
                }
            };
            if !boleh_disalin_tautan(&path, &sasaran, baru) {
                hasil.tautan_dilewati.push(format!(
                    "{} (points inside the new folder)",
                    relatif.display()
                ));
                continue;
            }
            if sasaran.is_dir() {
                salin_folder_dalam(&sasaran, &tujuan, baru, 0)?;
            } else {
                std::fs::copy(&sasaran, &tujuan)?;
            }
        } else if jenis.is_dir() {
            salin_folder_dalam(&path, &tujuan, baru, 0)?;
        } else {
            std::fs::copy(&path, &tujuan)?;
        }
        hasil.dibuat.push(tujuan);
        hasil.disalin.push(path);
    }
    Ok(())
}

/// Fase hapus: hanya berkas yang salinannya sudah lengkap di tujuan. Kegagalan
/// di sini tidak menghilangkan data (kedua salinan ada), jadi dilaporkan
/// sebagai catatan, bukan sebagai kegagalan migrasi.
fn hapus_sumber(disalin: &[PathBuf], gagal_hapus: &mut Vec<String>) {
    for path in disalin {
        let hasil = std::fs::remove_file(path).or_else(|_| std::fs::remove_dir(path));
        if let Err(err) = hasil {
            gagal_hapus.push(format!("{} ({err})", path.display()));
        }
    }
}

/// Melepas folder sumber yang sudah kosong, dari yang paling dalam.
fn bersihkan_folder_kosong(dir: &Path) {
    let Ok(isi) = std::fs::read_dir(dir) else {
        return;
    };
    for item in isi.flatten() {
        let path = item.path();
        if path.is_dir() && !adalah_tautan(&path) {
            bersihkan_folder_kosong(&path);
        }
    }
    let kosong = std::fs::read_dir(dir)
        .map(|isi| isi.flatten().next().is_none())
        .unwrap_or(false);
    if kosong && dir.parent().is_some() {
        let _ = std::fs::remove_dir(dir);
    }
}

fn salin_folder(lama: &Path, baru: &Path) -> std::io::Result<()> {
    salin_folder_dalam(lama, baru, baru, 0)
}

/// Menyalin isi folder, mengikuti tautan yang ada di dalamnya.
///
/// `akar` adalah folder tujuan tingkat atas, dipakai untuk menolak tautan yang
/// menunjuk ke dalam tujuan itu sendiri. `kedalaman` adalah jaring pengaman
/// terakhir: tautan yang saling menunjuk akan berputar tanpa henti, dan
/// kedalaman yang wajar sudah cukup untuk menghentikannya.
fn salin_folder_dalam(
    lama: &Path,
    baru: &Path,
    akar: &Path,
    kedalaman: u32,
) -> std::io::Result<()> {
    if kedalaman > 32 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!(
                "folder {} is nested too deeply; a link inside it probably points back to a parent",
                lama.display()
            ),
        ));
    }
    std::fs::create_dir_all(baru)?;
    for item in std::fs::read_dir(lama)? {
        let item = item?;
        let sumber = item.path();
        let tujuan = baru.join(item.file_name());
        // M-4: tautan di dalam folder proyek dulu jatuh ke fs::copy dan
        // menggagalkan seluruh migrasi. Isi yang ditunjuk disalin, tautannya
        // tidak dibuat ulang, supaya hasilnya bisa dipindah dan dicadangkan.
        if adalah_tautan(&sumber) {
            let Ok(sasaran) = std::fs::canonicalize(&sumber) else {
                // Tautan rusak: tidak ada isi untuk disalin.
                continue;
            };
            if !boleh_disalin_tautan(&sumber, &sasaran, akar) {
                continue;
            }
            if sasaran.is_dir() {
                salin_folder_dalam(&sasaran, &tujuan, akar, kedalaman + 1)?;
            } else {
                std::fs::copy(&sasaran, &tujuan)?;
            }
            continue;
        }
        if item.file_type()?.is_dir() {
            salin_folder_dalam(&sumber, &tujuan, akar, kedalaman + 1)?;
        } else {
            std::fs::copy(&sumber, &tujuan)?;
        }
    }
    Ok(())
}

/// Menentukan root folder aplikasi dari nilai `LARASAN_ROOT`. Root relatif
/// tidak dipakai apa adanya: kalau dibiarkan, `data` dan `www` mengikuti folder
/// kerja proses dan Apache menerima DocumentRoot relatif. Root relatif
/// diabsolutkan terhadap folder executable.
pub fn resolve_root(value: Option<PathBuf>, exe_dir: Option<&Path>) -> Result<PathBuf> {
    let Some(path) = value else {
        let dir =
            exe_dir.ok_or_else(|| Error::config("could not determine the application folder"))?;
        return Ok(dir.to_path_buf());
    };
    if path.as_os_str().is_empty() {
        return Err(Error::config("LARASAN_ROOT is empty"));
    }
    let absolut = if path.is_absolute() {
        path
    } else {
        let dir = exe_dir.ok_or_else(|| {
            Error::config(format!(
                "LARASAN_ROOT must be an absolute path; got '{}'",
                path.display()
            ))
        })?;
        dir.join(path)
    };
    let mut bersih = PathBuf::new();
    for komponen in absolut.components() {
        match komponen {
            std::path::Component::CurDir => {}
            other => bersih.push(other.as_os_str()),
        }
    }
    if !bersih.is_absolute() {
        return Err(Error::config(format!(
            "LARASAN_ROOT must be an absolute path; got '{}'",
            bersih.display()
        )));
    }
    Ok(bersih)
}

/// Folder data dan proyek pengguna di luar folder pemasangan.
///
/// Windows: data di `%APPDATA%\Larasan`, proyek di folder Documents milik
/// pengguna (bisa dialihkan ke OneDrive) di bawah `Larasan\www`. Sistem lain
/// memakai XDG/HOME untuk tes di Linux.
fn lokasi_pengguna() -> (PathBuf, PathBuf, bool) {
    #[cfg(windows)]
    {
        let appdata = std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let profil = std::env::var_os("USERPROFILE")
            .map(PathBuf::from)
            .unwrap_or_else(|| appdata.clone());
        let dokumen = documents_pengguna().unwrap_or_else(|| profil.join("Documents"));
        // OneDrive Known Folder Move memindahkan Documents ke folder cloud.
        // Proyek berisi .env, jadi pengguna harus tahu sebelum dipakai.
        let onedrive = dokumen
            .to_string_lossy()
            .to_ascii_lowercase()
            .contains("onedrive");
        (
            appdata.join("Larasan"),
            dokumen.join("Larasan").join("www"),
            onedrive,
        )
    }
    #[cfg(not(windows))]
    {
        let dasar = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share"))
            })
            .unwrap_or_else(std::env::temp_dir);
        let dokumen = std::env::var_os("HOME")
            .map(|home| PathBuf::from(home).join("Documents"))
            .unwrap_or_else(std::env::temp_dir);
        (
            dasar.join("larasan"),
            dokumen.join("Larasan").join("www"),
            false,
        )
    }
}

/// Folder Documents yang benar-benar dipakai pengguna.
///
/// `%USERPROFILE%\Documents` bukan selalu Documents pengguna: OneDrive Known
/// Folder Move mengalihkannya lewat `User Shell Folders`. Nilainya dibaca dari
/// registri lewat `reg query`, tanpa dependency baru; kalau gagal, pemanggil
/// memakai jalur bawaan.
#[cfg(windows)]
fn documents_pengguna() -> Option<PathBuf> {
    let output = std::process::Command::new("reg")
        .args([
            "query",
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\User Shell Folders",
            "/v",
            "Personal",
        ])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    urai_documents(&String::from_utf8_lossy(&output.stdout))
}

/// Membaca nilai `Personal` dari keluaran `reg query`.
///
/// Nilainya `REG_EXPAND_SZ`, jadi bisa masih berisi `%USERPROFILE%`; variabel
/// diperluas di sini. Nilai kosong, jalur relatif, atau folder yang tidak ada
/// menghasilkan `None`, supaya pemanggil memakai `%USERPROFILE%\Documents`
/// dan tidak pernah mendapat jalur aneh seperti "Documents" relatif.
///
/// Dipakai kode Windows dan tes di semua platform; di Linux tanpa tes fungsi
/// ini tidak dikompilasi, supaya tidak jadi dead code yang menggagalkan
/// clippy -D warnings.
#[cfg(any(windows, test))]
fn urai_documents(teks: &str) -> Option<PathBuf> {
    for baris in teks.lines() {
        let Some(posisi) = baris.find("REG_") else {
            continue;
        };
        let nilai = baris[posisi..].split_whitespace().nth(1);
        let Some(nilai) = nilai else {
            continue;
        };
        let path = PathBuf::from(perluas_env(nilai));
        if !path.is_absolute() || !path.is_dir() {
            return None;
        }
        return Some(path);
    }
    None
}

/// Mengganti `%VAR%` di nilai registri dengan nilai lingkungannya.
#[cfg(any(windows, test))]
fn perluas_env(nilai: &str) -> String {
    let mut hasil = String::new();
    let mut sisa = nilai;
    while let Some(mulai) = sisa.find('%') {
        hasil.push_str(&sisa[..mulai]);
        let sesudah = &sisa[mulai + 1..];
        match sesudah.find('%') {
            Some(akhir) => {
                let nama = &sesudah[..akhir];
                match std::env::var(nama) {
                    Ok(isi) => hasil.push_str(&isi),
                    Err(_) => {
                        hasil.push('%');
                        hasil.push_str(nama);
                        hasil.push('%');
                    }
                }
                sisa = &sesudah[akhir + 1..];
            }
            None => {
                hasil.push_str(&sisa[mulai..]);
                sisa = "";
            }
        }
    }
    hasil.push_str(sisa);
    hasil
}

/// Berkas penunjuk lokasi data: satu baris jalur absolut folder data, dan
/// baris kedua (opsional) jalur absolut folder proyek.
///
/// Disimpan di `%APPDATA%\Larasan\home.txt`, bukan di folder pemasangan:
/// lokasi itu tetap sama berapa pun folder data yang dipilih, dan tidak hilang
/// saat aplikasi dipasang ulang.
pub fn penunjuk_path() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        let appdata = std::env::var_os("APPDATA").map(PathBuf::from)?;
        Some(appdata.join("Larasan").join("home.txt"))
    }
    #[cfg(not(windows))]
    {
        let dasar = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share"))
            })?;
        Some(dasar.join("larasan").join("home.txt"))
    }
}

/// Hasil membaca berkas penunjuk.
pub struct Penunjuk {
    pub home: Option<PathBuf>,
    pub projects: Option<PathBuf>,
    /// Sebab berkas penunjuk tidak bisa dipakai. Selama ini terisi, aplikasi
    /// TIDAK boleh diam-diam memakai lokasi bawaan.
    pub masalah: Option<String>,
}

/// Membaca berkas penunjuk. Berkas yang tidak ada bukan masalah: itu artinya
/// pengguna belum pernah memilih folder.
pub fn baca_penunjuk(path: &Path) -> Penunjuk {
    let kosong = Penunjuk {
        home: None,
        projects: None,
        masalah: None,
    };
    let teks = match std::fs::read_to_string(path) {
        Ok(teks) => teks,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return kosong,
        Err(err) => {
            return Penunjuk {
                masalah: Some(format!(
                    "the folder pointer {} could not be read ({err}), so Larasan does not know where your data is",
                    path.display()
                )),
                ..kosong
            }
        }
    };
    let mut baris = teks
        .lines()
        .map(str::trim)
        .filter(|baris| !baris.is_empty());
    let Some(home) = baris.next() else {
        return Penunjuk {
            masalah: Some(format!(
                "the folder pointer {} is empty, so Larasan does not know where your data is",
                path.display()
            )),
            ..kosong
        };
    };
    let home = PathBuf::from(home);
    if !home.is_absolute() {
        return Penunjuk {
            masalah: Some(format!(
                "the folder pointer {} does not contain an absolute path (it says {}), so Larasan does not know where your data is",
                path.display(),
                home.display()
            )),
            ..kosong
        };
    }
    let projects = baris
        .next()
        .map(PathBuf::from)
        .filter(|path| path.is_absolute());
    Penunjuk {
        home: Some(home),
        projects,
        masalah: None,
    }
}

/// Menulis berkas penunjuk. Jalur harus absolut: jalur relatif akan mengikuti
/// folder kerja proses dan menunjuk tempat yang berbeda setiap kali dijalankan.
pub fn tulis_penunjuk(path: &Path, home: &Path, projects: Option<&Path>) -> Result<()> {
    if !home.is_absolute() {
        return Err(Error::config(format!(
            "the data folder must be an absolute path; got {}",
            home.display()
        )));
    }
    if let Some(projects) = projects {
        if !projects.is_absolute() {
            return Err(Error::config(format!(
                "the projects folder must be an absolute path; got {}",
                projects.display()
            )));
        }
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|err| Error::io(parent, err))?;
    }
    let mut isi = format!("{}\n", home.to_string_lossy());
    if let Some(projects) = projects {
        isi.push_str(&format!("{}\n", projects.to_string_lossy()));
    }
    write_atomic(path, isi.as_bytes())
}

/// Ukuran isi sebuah folder, dipakai untuk menyebut berapa besar data yang
/// akan dipindah sebelum memindahkannya.
pub fn ukuran_folder(folder: &Path) -> u64 {
    let Ok(isi) = std::fs::read_dir(folder) else {
        return 0;
    };
    let mut total = 0u64;
    for item in isi.flatten() {
        let path = item.path();
        match item.file_type() {
            Ok(tipe) if tipe.is_dir() => total += ukuran_folder(&path),
            Ok(_) => total += item.metadata().map(|meta| meta.len()).unwrap_or(0),
            Err(_) => {}
        }
    }
    total
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    root: PathBuf,
    /// Folder data pengguna di luar folder pemasangan (`%APPDATA%\Larasan`).
    /// `None` berarti mode portabel: semuanya di dalam root.
    home: Option<PathBuf>,
    /// Folder proyek pengguna di luar folder pemasangan
    /// (`Documents\Larasan\www`). `None` berarti mode portabel.
    projects: Option<PathBuf>,
    /// Folder proyek berada di bawah OneDrive: proyek berisi `.env` dan akan
    /// ikut tersinkron ke cloud. Pengguna diberi tahu sekali, bukan diblokir.
    onedrive: bool,
    /// Berkas penunjuk folder ada tetapi tidak bisa dipakai. Selama ini
    /// terisi, aplikasi tidak boleh memakai lokasi bawaan secara diam-diam.
    penunjuk_gagal: Option<String>,
}

impl Layout {
    /// Mode portabel: seluruh isi di dalam satu folder. Dipakai tes dan
    /// pemakaian dari USB.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            home: None,
            projects: None,
            onedrive: false,
            penunjuk_gagal: None,
        }
    }

    /// Mode terpasang: data dan proyek di luar folder pemasangan, karena
    /// uninstaller menghapus folder pemasangan.
    pub fn with_home(
        root: impl Into<PathBuf>,
        home: impl Into<PathBuf>,
        projects: impl Into<PathBuf>,
    ) -> Self {
        Self {
            root: root.into(),
            home: Some(home.into()),
            projects: Some(projects.into()),
            onedrive: false,
            penunjuk_gagal: None,
        }
    }

    /// Sama seperti `with_home`, dengan keterangan tambahan untuk pengujian:
    /// peringatan OneDrive dan kegagalan berkas penunjuk.
    pub fn with_detail(
        root: impl Into<PathBuf>,
        home: impl Into<PathBuf>,
        projects: impl Into<PathBuf>,
        onedrive: bool,
        penunjuk_gagal: Option<String>,
    ) -> Self {
        Self {
            root: root.into(),
            home: Some(home.into()),
            projects: Some(projects.into()),
            onedrive,
            penunjuk_gagal,
        }
    }

    pub fn proyek_di_onedrive(&self) -> bool {
        self.onedrive
    }

    pub fn penunjuk_gagal(&self) -> Option<&str> {
        self.penunjuk_gagal.as_deref()
    }

    pub fn home(&self) -> Option<&Path> {
        self.home.as_deref()
    }

    pub fn projects(&self) -> Option<&Path> {
        self.projects.as_deref()
    }

    /// Root folder aplikasi: `LARASAN_ROOT` kalau diset (dipakai tes dan
    /// pemakaian portabel), kalau tidak folder tempat larasan.exe berada.
    pub fn discover() -> Result<Self> {
        let value = std::env::var_os(ROOT_ENV).map(PathBuf::from);
        let portabel = value.is_some();
        let exe = std::env::current_exe().ok();
        let exe_dir = exe.as_deref().and_then(Path::parent);
        let root = resolve_root(value, exe_dir)?;
        if portabel {
            // LARASAN_ROOT berarti pengguna memilih mode portabel: semua di
            // dalam satu folder, termasuk data dan proyek.
            return Ok(Self::new(root));
        }
        let (home, projects, onedrive) = lokasi_pengguna();
        let mut layout = Self::with_detail(root, home, projects, onedrive, None);
        // Berkas penunjuk di %APPDATA%\Larasan\home.txt: pengguna boleh
        // memilih folder data lain, dan pilihan itu harus dibaca sebelum data
        // dimuat. Berkas yang rusak atau menunjuk folder hilang TIDAK boleh
        // membuat aplikasi memakai lokasi bawaan secara diam-diam.
        if let Some(pointer) = penunjuk_path() {
            let hasil = baca_penunjuk(&pointer);
            if let Some(masalah) = hasil.masalah {
                layout.penunjuk_gagal = Some(masalah);
            }
            if let Some(home) = hasil.home {
                if home.is_dir() {
                    layout.home = Some(home);
                } else {
                    layout.penunjuk_gagal = Some(format!(
                        "the data folder chosen in {} was not found ({}), so Larasan does not know where your data is",
                        pointer.display(),
                        home.display()
                    ));
                    layout.home = Some(home);
                }
            }
            if let Some(projects) = hasil.projects {
                layout.projects = Some(projects);
            }
        }
        Ok(layout)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn bin(&self) -> PathBuf {
        self.root.join("bin")
    }

    pub fn www(&self) -> PathBuf {
        match &self.projects {
            Some(projects) => projects.clone(),
            None => self.root.join("www"),
        }
    }

    pub fn data(&self) -> PathBuf {
        match &self.home {
            Some(home) => home.join("data"),
            None => self.root.join("data"),
        }
    }

    pub fn etc(&self) -> PathBuf {
        self.root.join("etc")
    }

    pub fn logs(&self) -> PathBuf {
        self.root.join("logs")
    }

    pub fn tmp(&self) -> PathBuf {
        self.root.join("tmp")
    }

    pub fn backups(&self) -> PathBuf {
        self.data().join("backups")
    }

    pub fn run_dir(&self) -> PathBuf {
        self.data().join("run")
    }

    pub fn secrets(&self) -> PathBuf {
        self.data().join("secrets")
    }

    /// Berkas kunci satu instance.
    pub fn lock_file(&self) -> PathBuf {
        self.data().join("larasan.lock")
    }

    pub fn state_file(&self) -> PathBuf {
        self.data().join("state.json")
    }

    pub fn vhost_dir(&self) -> PathBuf {
        self.etc().join("vhosts")
    }

    pub fn cert_dir(&self) -> PathBuf {
        match &self.home {
            // Sertifikat ikut data: pembaruan atau pemasangan ulang aplikasi
            // tidak boleh membuat pengguna membuat ulang sertifikat situsnya.
            Some(home) => home.join("certs"),
            None => self.etc().join("certs"),
        }
    }

    pub fn component_dir(&self, id: &str) -> PathBuf {
        self.bin().join(id)
    }

    pub fn component_version_dir(&self, id: &str, version: &str) -> PathBuf {
        self.component_dir(id).join(version)
    }

    /// Apakah folder proyek masih di dalam folder pemasangan. Kalau ya, proyek
    /// pengguna akan hilang saat aplikasi dicopot, jadi UI harus memperingatkan
    /// terus, bukan sekali.
    pub fn proyek_di_folder_aplikasi(&self) -> bool {
        self.home.is_some() && self.www().starts_with(&self.root)
    }

    /// Memindahkan folder lama dari dalam folder pemasangan ke lokasi pengguna.
    /// Hanya untuk pemasangan yang sudah ada: folder tujuan yang sudah berisi
    /// tidak ditimpa, dan folder lama yang tidak bisa dipindah dilaporkan
    /// apa adanya, bukan dibiarkan tanpa catatan.
    pub fn migrasi_sekali(&self) -> Vec<String> {
        let mut catatan = Vec::new();
        if self.home.is_none() {
            return catatan;
        }
        let pasangan = [
            (self.root.join("www"), self.www(), "projects"),
            (self.root.join("data"), self.data(), "settings and data"),
            (
                self.etc().join("certs"),
                self.cert_dir(),
                "site certificates",
            ),
        ];
        for (lama, baru, label) in pasangan {
            // M-5: sisa folder sementara dari migrasi yang terputus tidak
            // pernah dibersihkan. Kalau tujuan sebenarnya sudah ada, sisanya
            // dibuang; kalau tujuan belum ada, sisanya dibiarkan untuk
            // diperiksa dan dilaporkan, bukan dihapus diam-diam.
            let mut sementara = baru.as_os_str().to_os_string();
            sementara.push(".migrasi");
            let sementara = PathBuf::from(sementara);
            // B-07/B-34: sisa .migrasi tidak pernah dihapus. Ia dipindahkan ke
            // nama simpanan lebih dulu, dan catatan tentangnya ditulis SESUDAH
            // pemindahan selesai, supaya kalimat "disimpan" selalu benar.
            if sementara.exists() {
                let tanpa_pasangan = berkas_tanpa_pasangan(&sementara, &baru, &lama);
                if tanpa_pasangan.is_empty() {
                    // Setiap berkas di sisa punya pasangan berisi sama di tujuan
                    // atau di sumber, jadi tidak ada yang hilang bila dibuang.
                    let _ = std::fs::remove_dir_all(&sementara);
                } else {
                    // Ada berkas yang hanya ada di sini: sisa dibiarkan di
                    // tempatnya dan dilaporkan. Nama sementaranya sendiri
                    // (`.larasan-baru`) memastikan langkah berikutnya tidak
                    // menyentuhnya.
                    catatan.push(format!(
                        "an interrupted move left {} behind; {} file(s) in it exist nowhere else and were kept there: {}",
                        sementara.display(),
                        tanpa_pasangan.len(),
                        tanpa_pasangan.join(", ")
                    ));
                }
            }
            if lama == baru || !lama.exists() {
                continue;
            }
            // P1 audit: tujuan hanya dianggap sudah terisi kalau benar-benar
            // memuat keadaan yang dipakai. Folder kosong (mis. dibuat percobaan
            // migrasi sebelumnya) tidak boleh membuat state lama diabaikan,
            // karena aplikasi lalu memakai pengaturan bawaan selamanya.
            let tujuan_terisi = if label == "settings and data" {
                // B-02: folder data yang sudah berisi apa pun digabung, bukan
                // ditolak. Dulu syaratnya hanya state.json, sehingga folder
                // tujuan yang berisi hal lain menggagalkan seluruh migrasi
                // dengan "Directory not empty" yang tidak bisa dipulihkan.
                baru.join("state.json").is_file()
                    || (baru.exists()
                        && std::fs::read_dir(&baru)
                            .map(|isi| isi.flatten().next().is_some())
                            .unwrap_or(false))
            } else if label == "site certificates" {
                baru.exists()
                    && std::fs::read_dir(&baru)
                        .map(|isi| isi.flatten().next().is_some())
                        .unwrap_or(false)
            } else {
                // Proyek: folder tujuan yang kosong berarti percobaan migrasi
                // sebelumnya sudah membuatnya tetapi pemindahannya tidak
                // selesai. Dulu syaratnya hanya "folder tujuan ada", sehingga
                // percobaan berikutnya selalu menolak dan situs pengguna
                // tertinggal di folder aplikasi tanpa layar gagal.
                baru.exists()
                    && std::fs::read_dir(&baru)
                        .map(|isi| isi.flatten().next().is_some())
                        .unwrap_or(false)
            };
            // Folder proyek yang tujuan sudah berisi tidak ditolak lagi:
            // digabung per berkas tanpa menimpa, dan nama yang bertabrakan
            // dilaporkan. Dulu keadaan ini permanen: proyek tidak akan pernah
            // pindah dan hilang saat Larasan dicopot.
            // B-18: folder yang berisi tautan ke dalam atau ke atas tujuan
            // tidak boleh dipindah utuh. Jalur gabung menyalin isinya dan
            // melewati tautan itu, lalu melaporkannya.
            let tujuan_terisi = tujuan_terisi || ada_tautan_berbahaya(&lama, &baru);
            if tujuan_terisi {
                {
                    let mut hasil = HasilGabung::default();
                    let mut gagal_hapus = Vec::new();
                    match gabung_folder(&lama, &baru, &lama, &mut hasil, &mut gagal_hapus) {
                        Ok(()) => {
                            let sisa = daftar_isi(&lama);
                            if sisa.is_empty() {
                                let _ = std::fs::remove_dir(&lama);
                            }
                            kunci_izin(&baru, label, &mut catatan);
                            let mut tambahan = String::new();
                            if !hasil.bentrok.is_empty() {
                                tambahan.push_str(&format!(
                                    " {} file(s) were already in {} and were kept there; the old copies stay in {}: {}",
                                    hasil.bentrok.len(),
                                    baru.display(),
                                    lama.display(),
                                    hasil.bentrok.join(", ")
                                ));
                            }
                            if !hasil.sama.is_empty() {
                                tambahan.push_str(&format!(
                                    " {} old file(s) already had an identical copy in {}, so the old copies were removed: {}",
                                    hasil.sama.len(),
                                    baru.display(),
                                    hasil.sama.join(", ")
                                ));
                            }
                            if !hasil.tautan_dilewati.is_empty() {
                                tambahan.push_str(&format!(
                                    " {} link(s) stay in {}: {}",
                                    hasil.tautan_dilewati.len(),
                                    lama.display(),
                                    hasil.tautan_dilewati.join(", ")
                                ));
                            }
                            if !gagal_hapus.is_empty() {
                                tambahan.push_str(&format!(
                                    " the copy in {} is complete, but {} old file(s) could not be removed from {}: {}; both copies exist",
                                    baru.display(),
                                    gagal_hapus.len(),
                                    lama.display(),
                                    gagal_hapus.join(", ")
                                ));
                            }
                            catatan.push(format!(
                                "merged {label} from {} into {}{tambahan}",
                                lama.display(),
                                baru.display()
                            ));
                        }
                        Err(err) => {
                            catatan.push(format!(
                            "{label} could not be merged from {} into {} ({err}); nothing was overwritten and the old files are still in the app folder",
                            lama.display(),
                            baru.display()
                        ));
                        }
                    }
                }
                // B-17: cabang gabung tidak boleh jatuh ke pindahkan_folder.
                // Dulu jatuh, dan sesudah gabung yang BERHASIL muncul
                // peringatan "could not be moved ... will be lost".
                continue;
            }
            // Folder tujuan yang kosong dilepas dulu: rename ke folder yang
            // sudah ada gagal, dan jalur salin pun tidak bisa mengganti folder
            // kosong itu. Hanya folder kosong yang dilepas; folder berisi
            // sudah ditolak di atas.
            if baru.is_dir()
                && std::fs::read_dir(&baru)
                    .map(|isi| isi.flatten().next().is_none())
                    .unwrap_or(false)
            {
                let _ = std::fs::remove_dir(&baru);
            }
            // M-3: folder lama yang berupa tautan (symlink/junction) hanya
            // memindahkan tautannya, bukan isinya. Setelah folder pemasangan
            // dihapus, proyeknya ikut hilang. Isi yang ditunjuk disalin lebih
            // dulu, lalu tautannya dilepas.
            if adalah_tautan(&lama) {
                // Tautan dilepas dengan remove_file lebih dulu: di Unix
                // remove_dir pada symlink gagal dengan ENOTDIR.
                let lepas =
                    |path: &Path| std::fs::remove_file(path).or_else(|_| std::fs::remove_dir(path));
                match salin_folder(&lama, &baru).and_then(|()| lepas(&lama)) {
                    Ok(()) => {
                        kunci_izin(&baru, label, &mut catatan);
                        catatan.push(format!(
                            "copied {label} from the folder linked by {} into {}, then removed the link",
                            lama.display(),
                            baru.display()
                        ));
                    }
                    Err(err) => catatan.push(format!(
                        "{label} could not be copied from the folder linked by {} into {} ({err}); the link and everything it points to are still in the app folder",
                        lama.display(),
                        baru.display()
                    )),
                }
                continue;
            }
            match pindahkan_folder(&lama, &baru) {
                Ok(()) => {
                    // P3-1/P3-2 audit: jangan bergantung pada ACL warisan
                    // folder tujuan. Rahasia dan kunci privat sertifikat sama
                    // sensitifnya dengan kata sandi database.
                    kunci_izin(&baru, label, &mut catatan);
                    catatan.push(format!(
                        "moved {label} from {} to {}",
                        lama.display(),
                        baru.display()
                    ));
                }
                Err(err) => {
                    // Sebut berkas yang tertinggal, bukan hanya "gagal":
                    // pengguna yang melihat folder lama masih ada perlu tahu
                    // isinya apa.
                    let sisa = daftar_isi(&lama);
                    let rincian = if sisa.is_empty() {
                        String::new()
                    } else {
                        format!(" The files still there: {}.", sisa.join(", "))
                    };
                    catatan.push(format!(
                        "{label} could not be moved from {} to {} ({err}), so they stay in the app folder and will be lost if Larasan is uninstalled.{rincian}",
                        lama.display(),
                        baru.display()
                    ))
                }
            }
        }
        catatan
    }

    /// Membuat semua folder dasar. Aman dipanggil berulang.
    pub fn ensure(&self) -> Result<()> {
        let dirs = [
            self.bin(),
            self.www(),
            self.data(),
            self.etc(),
            self.logs(),
            self.tmp(),
            self.backups(),
            self.run_dir(),
            self.secrets(),
            self.vhost_dir(),
            self.cert_dir(),
        ];
        for dir in dirs {
            std::fs::create_dir_all(&dir)
                .map_err(|e| Error::msg(pesan_folder_tidak_bisa_dibuat(&dir, &e)))?;
        }
        Ok(())
    }

    /// Path relatif terhadap root, untuk ditampilkan di UI dan di config.
    pub fn relative(&self, path: &Path) -> Option<PathBuf> {
        path.strip_prefix(&self.root).ok().map(Path::to_path_buf)
    }

    /// Path dengan pemisah `/`, karena Apache dan Nginx di Windows menerima
    /// forward slash dan ini menghindari escaping backslash di config.
    pub fn config_path(&self, path: &Path) -> String {
        path.to_string_lossy().replace('\\', "/")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn susunan_folder_mengikuti_root() {
        let layout = Layout::new("/srv/larasan");
        assert_eq!(layout.bin(), PathBuf::from("/srv/larasan/bin"));
        assert_eq!(
            layout.state_file(),
            PathBuf::from("/srv/larasan/data/state.json")
        );
        assert_eq!(
            layout.component_version_dir("php", "8.3.14"),
            PathBuf::from("/srv/larasan/bin/php/8.3.14")
        );
    }

    #[test]
    fn ensure_membuat_semua_folder() {
        let dir = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(dir.path());
        layout.ensure().expect("ensure");
        assert!(layout.www().is_dir());
        assert!(layout.logs().is_dir());
        assert!(layout.vhost_dir().is_dir());
        assert!(layout.cert_dir().is_dir());
    }

    #[test]
    fn relative_hanya_untuk_path_di_dalam_root() {
        let layout = Layout::new("/srv/larasan");
        assert_eq!(
            layout.relative(Path::new("/srv/larasan/www/blog")),
            Some(PathBuf::from("www/blog"))
        );
        assert_eq!(layout.relative(Path::new("/opt/lain")), None);
    }

    #[test]
    fn config_path_memakai_forward_slash() {
        let layout = Layout::new("/srv/larasan");
        let rendered = layout.config_path(&PathBuf::from(r"C:\larasan\www\blog"));
        assert_eq!(rendered, "C:/larasan/www/blog");
    }

    #[test]
    fn root_relatif_diabsolutkan_terhadap_folder_exe() {
        // Satu-satunya tes yang menyentuh variabel lingkungan ini.
        std::env::set_var(ROOT_ENV, "data");
        let hasil = Layout::discover();
        std::env::remove_var(ROOT_ENV);

        let layout = hasil.expect("discover");
        let exe = std::env::current_exe().expect("exe");
        let folder = exe.parent().expect("folder exe");
        assert!(
            layout.root().is_absolute(),
            "root relatif harus diabsolutkan, bukan dipakai apa adanya: {:?}",
            layout.root()
        );
        assert!(
            crate::testutil::sama_path(layout.root(), &folder.join("data")),
            "root {:?} harus menunjuk {:?}",
            layout.root(),
            folder.join("data")
        );
    }

    #[test]
    fn u1_proyek_dan_data_di_luar_folder_pemasangan() {
        let dir = crate::testutil::tempdir_aman();
        let root = dir.path().join("Program Files/Larasan");
        let home = dir.path().join("AppData/Larasan");
        let projects = dir.path().join("Documents/Larasan/www");
        let layout = Layout::with_home(&root, &home, &projects);
        assert_eq!(layout.www(), projects);
        assert_eq!(layout.data(), home.join("data"));
        assert_eq!(layout.cert_dir(), home.join("certs"));
        // Yang bisa diunduh ulang tetap di folder pemasangan.
        assert_eq!(layout.bin(), root.join("bin"));
        assert_eq!(layout.etc(), root.join("etc"));
        assert!(!layout.proyek_di_folder_aplikasi());
    }

    #[test]
    fn u1_portabel_tetap_di_dalam_satu_folder() {
        let dir = crate::testutil::tempdir_aman();
        let layout = Layout::new(dir.path());
        assert_eq!(layout.www(), dir.path().join("www"));
        assert_eq!(layout.data(), dir.path().join("data"));
        assert_eq!(layout.cert_dir(), dir.path().join("etc/certs"));
        // Mode portabel tidak punya uninstaller, jadi tidak ada peringatan.
        assert!(!layout.proyek_di_folder_aplikasi());
    }

    #[test]
    fn u1_migrasi_memindahkan_proyek_data_dan_sertifikat() {
        let dir = crate::testutil::tempdir_aman();
        let root = dir.path().join("app");
        let home = dir.path().join("AppData/Larasan");
        let projects = dir.path().join("Documents/Larasan/www");
        std::fs::create_dir_all(root.join("www/blog")).expect("www");
        std::fs::write(root.join("www/blog/index.php"), "<?php").expect("index");
        std::fs::create_dir_all(root.join("data")).expect("data");
        std::fs::write(root.join("data/state.json"), "{}").expect("state");
        std::fs::create_dir_all(root.join("etc/certs")).expect("certs");
        std::fs::write(root.join("etc/certs/blog.pem"), "pem").expect("pem");

        let layout = Layout::with_home(&root, &home, &projects);
        let catatan = layout.migrasi_sekali();
        assert_eq!(catatan.len(), 3, "{catatan:?}");
        assert!(
            catatan.iter().all(|baris| baris.starts_with("moved")),
            "{catatan:?}"
        );
        assert!(projects.join("blog/index.php").is_file());
        assert!(home.join("data/state.json").is_file());
        assert!(home.join("certs/blog.pem").is_file());
        // Tidak ada salinan ganda.
        assert!(!root.join("www").exists());
        assert!(!root.join("data").exists());
        assert!(!root.join("etc/certs").exists());
        // Sekali jalan: pemanggilan kedua tidak melakukan apa pun.
        assert!(layout.migrasi_sekali().is_empty());
    }

    #[test]
    fn u1_migrasi_www_dengan_folder_tujuan_kosong_tetap_memindahkan() {
        // Keadaan yang dilaporkan: ensure() sudah membuat folder tujuan kosong
        // sesudah percobaan migrasi yang gagal, lalu pengguna menekan Try
        // again. Dulu syaratnya hanya "folder tujuan ada", jadi percobaan itu
        // menolak dan situs tertinggal di folder aplikasi.
        let dir = crate::testutil::tempdir_aman();
        let root = dir.path().join("app");
        let home = dir.path().join("AppData/Larasan");
        let projects = dir.path().join("Documents/Larasan/www");
        let layout = Layout::with_home(&root, &home, &projects);
        layout.ensure().expect("ensure");
        assert!(projects.is_dir(), "ensure membuat folder tujuan kosong");
        std::fs::create_dir_all(root.join("www/blog")).expect("www");
        std::fs::write(root.join("www/blog/index.php"), "<?php").expect("index");
        let catatan = layout.migrasi_sekali();
        assert!(
            catatan
                .iter()
                .any(|baris| baris.starts_with("moved projects")),
            "{catatan:?}"
        );
        assert!(
            !catatan.iter().any(|baris| baris.contains("already exists")),
            "{catatan:?}"
        );
        assert!(projects.join("blog/index.php").is_file());
        assert!(
            !root.join("www").exists(),
            "folder lama tidak boleh tertinggal"
        );
        // Pemanggilan berikutnya tidak melakukan apa pun: tidak ada folder lama.
        assert!(layout.migrasi_sekali().is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn m4_tautan_di_dalam_folder_proyek_tidak_menggagalkan_migrasi() {
        let dir = crate::testutil::tempdir_aman();
        let root = dir.path().join("app");
        let home = dir.path().join("AppData/Larasan");
        let projects = dir.path().join("Documents/Larasan/www");
        let asli = dir.path().join("aset-bersama");
        std::fs::create_dir_all(&asli).expect("aset");
        std::fs::write(asli.join("gambar.png"), "png").expect("gambar");
        std::fs::create_dir_all(root.join("www/toko")).expect("www");
        std::fs::write(root.join("www/toko/index.php"), "<?php").expect("index");
        // Tautan ke folder lain di dalam proyek: dulu menggagalkan seluruh
        // migrasi karena jatuh ke fs::copy.
        std::os::unix::fs::symlink(&asli, root.join("www/toko/aset")).expect("tautan");

        let layout = Layout::with_home(&root, &home, &projects);
        let catatan = layout.migrasi_sekali();
        assert!(
            catatan
                .iter()
                .any(|baris| baris.starts_with("moved projects")),
            "{catatan:?}"
        );
        // Isi tautan ikut tersalin ke tujuan.
        assert!(projects.join("toko/aset/gambar.png").is_file());
        assert!(projects.join("toko/index.php").is_file());
    }

    #[test]
    fn b07_sisa_migrasi_dengan_berkas_tanpa_pasangan_tidak_dihapus() {
        let dir = crate::testutil::tempdir_aman();
        let root = dir.path().join("app");
        let home = dir.path().join("AppData/Larasan");
        let projects = dir.path().join("Documents/Larasan/www");
        std::fs::create_dir_all(&projects).expect("tujuan");
        std::fs::write(projects.join("ada.txt"), "ada").expect("isi");
        let sisa = dir.path().join("Documents/Larasan/www.migrasi");
        std::fs::create_dir_all(&sisa).expect("sisa");
        // Satu berkas ada pasangannya di tujuan, satu tidak: satu-satunya
        // salinan berkas kedua ada di sisa ini.
        std::fs::write(sisa.join("ada.txt"), "ada").expect("pasangan");
        std::fs::write(sisa.join("hanya-di-sini.txt"), "penting").expect("yatim");

        let layout = Layout::with_home(&root, &home, &projects);
        let catatan = layout.migrasi_sekali();
        // B-34: berkas yang tidak punya pasangan harus benar-benar masih ada
        // SETELAH catatan ditulis. Sisa dibiarkan di tempatnya, bukan
        // dipindahkan lalu dihapus.
        assert!(
            sisa.join("hanya-di-sini.txt").is_file(),
            "satu-satunya salinan berkas harus tetap ada: {catatan:?}"
        );
        assert_eq!(
            std::fs::read_to_string(sisa.join("hanya-di-sini.txt")).expect("baca"),
            "penting"
        );
        // Nama simpanan lama tidak boleh dipakai lagi.
        assert!(
            !dir.path()
                .join("Documents/Larasan/www.migrasi-lama")
                .exists(),
            "{catatan:?}"
        );
        assert!(
            catatan
                .iter()
                .any(|baris| baris.contains("hanya-di-sini.txt")),
            "path berkas yang diselamatkan harus disebut: {catatan:?}"
        );
        assert!(
            catatan
                .iter()
                .any(|baris| baris.contains("were kept there")),
            "{catatan:?}"
        );
    }

    #[test]
    fn m5_sisa_folder_migrasi_dibersihkan_kalau_tujuan_sudah_ada() {
        let dir = crate::testutil::tempdir_aman();
        let root = dir.path().join("app");
        let home = dir.path().join("AppData/Larasan");
        let projects = dir.path().join("Documents/Larasan/www");
        std::fs::create_dir_all(&projects).expect("tujuan");
        std::fs::write(projects.join("ada.txt"), "ada").expect("isi");
        // Sisa folder sementara dari migrasi yang terputus.
        let sisa = dir.path().join("Documents/Larasan/www.migrasi");
        std::fs::create_dir_all(&sisa).expect("sisa");
        // Berkas di sisa punya pasangan berisi sama di tujuan: aman dihapus.
        std::fs::write(sisa.join("ada.txt"), "ada").expect("isi sisa");

        let layout = Layout::with_home(&root, &home, &projects);
        let catatan = layout.migrasi_sekali();
        // B-34: semua berkas di sisa punya pasangan berisi sama, jadi tidak
        // ada satu-satunya salinan di sana dan sisanya boleh dibuang.
        assert!(
            !sisa.exists(),
            "sisa tanpa berkas yatim harus dibuang: {catatan:?}"
        );
        assert!(
            !catatan.iter().any(|baris| baris.contains("kept")),
            "tidak boleh ada catatan simpanan: {catatan:?}"
        );
        assert!(projects.join("ada.txt").is_file());
    }

    #[test]
    fn b18_tautan_yang_berputar_atau_masuk_ke_tujuan_dilewati() {
        let tujuan = Path::new("/home/u/www");
        // Tautan ke folder lain di luar: isinya boleh disalin.
        assert!(boleh_disalin_tautan(
            Path::new("/app/www/blog/tautan"),
            Path::new("/srv/proyek-besar"),
            tujuan
        ));
        // Tautan ke dalam folder tujuan: menyalin tujuan ke dalam dirinya.
        assert!(!boleh_disalin_tautan(
            Path::new("/app/www/blog/tautan"),
            Path::new("/home/u/www/blog"),
            tujuan
        ));
        // Sasaran memuat folder tujuan: menyalin induk tujuan.
        assert!(!boleh_disalin_tautan(
            Path::new("/app/www/tautan"),
            Path::new("/home/u"),
            tujuan
        ));
        // Tautan ke folder induknya sendiri: berputar tanpa henti.
        assert!(!boleh_disalin_tautan(
            Path::new("/app/www/blog/tautan"),
            Path::new("/app/www"),
            tujuan
        ));
    }

    /// Fase salin tidak boleh menghapus apa pun. Kalau penghapusan dikembalikan
    /// ke dalam fase ini, uji ini merah: berkas yang sudah tersalin akan hilang
    /// dari folder lama sebelum penggabungan selesai.
    #[cfg(unix)]
    #[test]
    fn b18_fase_salin_tidak_menghapus_berkas_lama() {
        use std::os::unix::fs::PermissionsExt;
        let dir = crate::testutil::tempdir_aman();
        let lama = dir.path().join("lama/blog");
        let baru = dir.path().join("baru/blog");
        std::fs::create_dir_all(&lama).expect("lama");
        std::fs::create_dir_all(&baru).expect("baru");
        std::fs::write(lama.join("a.php"), "<?php").expect("a");
        std::fs::write(lama.join("z.php"), "<?php").expect("z");
        // z.php tidak bisa dibaca, jadi fase salin pasti gagal.
        std::fs::set_permissions(lama.join("z.php"), std::fs::Permissions::from_mode(0o000))
            .expect("izin");

        let mut hasil = HasilGabung::default();
        let galat = salin_gabung(&lama, &baru, &lama, &mut hasil);
        assert!(
            galat.is_err(),
            "salin harus gagal karena z.php tidak terbaca"
        );
        assert!(
            lama.join("a.php").is_file() && lama.join("z.php").is_file(),
            "fase salin tidak boleh menghapus berkas di folder lama"
        );
        // Gulung balik juga tidak boleh menyentuh folder lama.
        std::fs::set_permissions(lama.join("z.php"), std::fs::Permissions::from_mode(0o644))
            .expect("izin balik");
    }

    #[cfg(unix)]
    #[test]
    fn b18_gabung_gagal_tidak_memindah_sebagian() {
        use std::os::unix::fs::PermissionsExt;
        let dir = crate::testutil::tempdir_aman();
        let root = dir.path().join("app");
        let home = dir.path().join("home");
        let lama = root.join("www");
        std::fs::create_dir_all(lama.join("blog")).expect("lama");
        std::fs::create_dir_all(home.join("www")).expect("tujuan");
        std::fs::write(home.join("www/index.html"), "berkas pengguna").expect("tujuan isi");
        for nama in ["a.php", "b.php", "c.php"] {
            std::fs::write(lama.join("blog").join(nama), "<?php").expect("berkas");
        }
        std::fs::write(lama.join("blog/z.php"), "<?php").expect("z");
        std::fs::set_permissions(
            lama.join("blog/z.php"),
            std::fs::Permissions::from_mode(0o000),
        )
        .expect("izin");
        let layout = Layout::with_home(&root, &home, home.join("www"));
        let catatan = layout.migrasi_sekali();
        std::fs::set_permissions(
            lama.join("blog/z.php"),
            std::fs::Permissions::from_mode(0o644),
        )
        .expect("izin balik");
        let gagal = catatan.iter().any(|b| b.contains("could not be merged"));
        assert!(gagal, "prasyarat: penggabungan harus gagal: {catatan:?}");
        // Pesan "the old files are still in the app folder" harus benar untuk
        // SEMUA berkas, bukan hanya yang kebetulan belum tersalin.
        for nama in ["a.php", "b.php", "c.php", "z.php"] {
            assert!(
                lama.join("blog").join(nama).is_file(),
                "{nama} hilang dari folder lama padahal pesannya bilang masih di sana: {catatan:?}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn m3_folder_lama_yang_berupa_tautan_disalin_isinya_bukan_tautannya() {
        let dir = crate::testutil::tempdir_aman();
        let root = dir.path().join("app");
        let home = dir.path().join("AppData/Larasan");
        let projects = dir.path().join("Documents/Larasan/www");
        // Isi situs sebenarnya ada di luar folder pemasangan, dan www hanyalah
        // tautan ke sana.
        let asli = dir.path().join("situs-asli");
        std::fs::create_dir_all(asli.join("toko")).expect("situs");
        std::fs::write(asli.join("toko/index.php"), "<?php").expect("index");
        std::fs::create_dir_all(&root).expect("app");
        // Folder www di folder pemasangan hanyalah tautan ke isi situs yang
        // sebenarnya ada di luar.
        std::os::unix::fs::symlink(&asli, root.join("www")).expect("tautan");

        let layout = Layout::with_home(&root, &home, &projects);
        let catatan = layout.migrasi_sekali();
        assert!(
            catatan
                .iter()
                .any(|baris| baris.starts_with("copied projects") && baris.contains("link")),
            "{catatan:?}"
        );
        // Isi yang ditunjuk ikut pindah, jadi tidak hilang saat folder
        // pemasangan dihapus.
        assert!(projects.join("toko/index.php").is_file());
        // Tautannya sendiri sudah dilepas dari folder pemasangan.
        assert!(!root.join("www").exists());
        // Isi asli tetap ada: yang disalin, bukan dipindah.
        assert!(asli.join("toko/index.php").is_file());
    }

    #[test]
    fn m2_gabung_melaporkan_berkas_yang_bertabrakan_tanpa_menimpa() {
        let dir = crate::testutil::tempdir_aman();
        let root = dir.path().join("app");
        let home = dir.path().join("AppData/Larasan");
        let projects = dir.path().join("Documents/Larasan/www");
        std::fs::create_dir_all(root.join("www/toko")).expect("www");
        std::fs::write(root.join("www/toko/index.php"), "lama").expect("index lama");
        std::fs::create_dir_all(projects.join("toko")).expect("tujuan");
        std::fs::write(projects.join("toko/index.php"), "baru").expect("index baru");
        let layout = Layout::with_home(&root, &home, &projects);
        let catatan = layout.migrasi_sekali();
        let gabung = catatan
            .iter()
            .find(|baris| baris.starts_with("merged projects"))
            .expect("gabungan harus dilaporkan");
        assert!(
            gabung.contains("toko"),
            "nama yang bentrok harus disebut: {gabung}"
        );
        assert!(gabung.contains("index.php"), "{gabung}");
        // Berkas tujuan tidak ditimpa, berkas lama tetap ada di folder aplikasi.
        assert_eq!(
            std::fs::read_to_string(projects.join("toko/index.php")).expect("baca"),
            "baru"
        );
        assert_eq!(
            std::fs::read_to_string(root.join("www/toko/index.php")).expect("baca"),
            "lama",
            "berkas yang bentrok tidak boleh dihapus"
        );
    }

    #[test]
    fn u1_migrasi_www_tidak_menyentuh_tujuan_yang_sudah_berisi() {
        let dir = crate::testutil::tempdir_aman();
        let root = dir.path().join("app");
        let home = dir.path().join("AppData/Larasan");
        let projects = dir.path().join("Documents/Larasan/www");
        std::fs::create_dir_all(root.join("www/lama")).expect("www");
        std::fs::create_dir_all(&projects).expect("tujuan");
        std::fs::write(projects.join("milik-pengguna.txt"), "jangan disentuh").expect("isi");
        let layout = Layout::with_home(&root, &home, &projects);
        let catatan = layout.migrasi_sekali();
        assert!(
            catatan
                .iter()
                .any(|baris| baris.starts_with("merged projects")),
            "{catatan:?}"
        );
        assert_eq!(
            std::fs::read_to_string(projects.join("milik-pengguna.txt")).expect("baca"),
            "jangan disentuh"
        );
        assert!(
            projects.join("lama").is_dir(),
            "isi lama harus ikut ke tujuan"
        );
        // P1-2: folder lama yang isinya sudah pindah semua ikut dihapus,
        // supaya layar kegagalan tidak muncul sesudah migrasi yang berhasil.
        assert!(
            !root.join("www/lama").exists(),
            "folder lama yang kosong harus ikut dihapus"
        );
    }

    #[test]
    fn u1_migrasi_tidak_menimpa_dan_melaporkannya() {
        let dir = crate::testutil::tempdir_aman();
        let root = dir.path().join("app");
        let home = dir.path().join("AppData/Larasan");
        let projects = dir.path().join("Documents/Larasan/www");
        std::fs::create_dir_all(root.join("www/lama")).expect("www");
        std::fs::create_dir_all(&projects).expect("tujuan");
        std::fs::write(projects.join("baru.txt"), "baru").expect("isi");
        let layout = Layout::with_home(&root, &home, &projects);
        let catatan = layout.migrasi_sekali();
        // M-2/M-1b: tujuan yang sudah berisi digabung per berkas, bukan
        // ditolak. Berkas pengguna di tujuan tidak ditimpa.
        assert!(
            catatan
                .iter()
                .any(|baris| baris.starts_with("merged projects")),
            "{catatan:?}"
        );
        assert_eq!(
            std::fs::read_to_string(projects.join("baru.txt")).expect("baca"),
            "baru",
            "berkas pengguna di tujuan tidak boleh ditimpa"
        );
        assert!(
            projects.join("lama").is_dir(),
            "folder lama harus ikut pindah ke tujuan"
        );
        assert!(
            projects.join("baru.txt").is_file(),
            "folder tujuan tidak boleh ditimpa"
        );
    }

    #[test]
    fn u1_peringatan_tetap_kalau_proyek_masih_di_folder_aplikasi() {
        let dir = crate::testutil::tempdir_aman();
        let root = dir.path().join("app");
        let layout = Layout::with_home(&root, dir.path().join("AppData/Larasan"), root.join("www"));
        assert!(layout.proyek_di_folder_aplikasi());
    }

    #[test]
    fn p1_folder_tujuan_kosong_tidak_menghalangi_migrasi_state() {
        let dir = crate::testutil::tempdir_aman();
        let root = dir.path().join("app");
        let home = dir.path().join("AppData/Larasan");
        let projects = dir.path().join("Documents/Larasan/www");
        std::fs::create_dir_all(root.join("data")).expect("data lama");
        std::fs::write(root.join("data/state.json"), "{\"http_port\":8080}").expect("state lama");
        // Folder tujuan sudah ada dan kosong, seperti sisa percobaan sebelumnya.
        std::fs::create_dir_all(home.join("data")).expect("tujuan kosong");

        let layout = Layout::with_home(&root, &home, &projects);
        let catatan = layout.migrasi_sekali();
        assert!(
            catatan.iter().any(|baris| baris.starts_with("moved")),
            "{catatan:?}"
        );
        let baru = std::fs::read_to_string(home.join("data/state.json")).expect("state baru");
        assert!(
            baru.contains("8080"),
            "state lama harus terbaca di lokasi baru: {baru}"
        );
        assert!(
            !root.join("data/state.json").exists(),
            "tidak boleh ada salinan ganda"
        );
    }

    #[test]
    fn p1_tujuan_yang_sudah_punya_state_tidak_ditimpa() {
        let dir = crate::testutil::tempdir_aman();
        let root = dir.path().join("app");
        let home = dir.path().join("AppData/Larasan");
        let projects = dir.path().join("Documents/Larasan/www");
        std::fs::create_dir_all(root.join("data")).expect("data lama");
        std::fs::write(root.join("data/state.json"), "{\"http_port\":8080}").expect("state lama");
        std::fs::create_dir_all(home.join("data")).expect("tujuan");
        std::fs::write(home.join("data/state.json"), "{\"http_port\":9090}").expect("state baru");

        let layout = Layout::with_home(&root, &home, &projects);
        let catatan = layout.migrasi_sekali();
        // B-02: folder data juga memakai jalur gabung, dan state.json yang
        // sudah ada di tujuan tidak ditimpa.
        assert!(
            catatan.iter().any(|baris| baris.starts_with("merged")),
            "{catatan:?}"
        );
        let isi = std::fs::read_to_string(home.join("data/state.json")).expect("state");
        assert!(
            isi.contains("9090"),
            "state di lokasi baru tidak boleh ditimpa: {isi}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn p2_1_salinan_yang_gagal_tidak_meninggalkan_folder_tujuan() {
        use std::os::unix::fs::PermissionsExt;
        let dir = crate::testutil::tempdir_aman();
        let sumber = dir.path().join("www");
        std::fs::create_dir_all(sumber.join("situs-a")).expect("a");
        std::fs::write(sumber.join("situs-a/index.php"), "<?php").expect("a");
        std::fs::create_dir_all(sumber.join("situs-b")).expect("b");
        // Tujuan di "volume lain": rename tidak mungkin, jadi jalur salin
        // dipakai. Folder induk dibuat hanya-baca supaya salinan gagal.
        let induk = dir.path().join("Documents/Larasan");
        std::fs::create_dir_all(&induk).expect("induk");
        let tujuan = induk.join("www");
        let mut perms = std::fs::metadata(&induk).expect("meta").permissions();
        perms.set_mode(0o555);
        std::fs::set_permissions(&induk, perms).expect("kunci induk");

        let hasil = pindahkan_folder(&sumber, &tujuan);
        let mut perms = std::fs::metadata(&induk).expect("meta").permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&induk, perms).expect("buka induk");

        assert!(hasil.is_err(), "salinan harus gagal pada folder hanya-baca");
        assert!(
            !tujuan.exists(),
            "folder tujuan tidak boleh ada setelah gagal"
        );
        assert!(
            !induk.join("www.migrasi").exists(),
            "folder sementara harus dibersihkan"
        );
        assert!(
            sumber.join("situs-a/index.php").is_file(),
            "sumber tetap utuh"
        );
        assert!(sumber.join("situs-b").is_dir(), "sumber tetap utuh");
    }

    #[test]
    fn penunjuk_folder_dibaca_dan_ditulis_bolak_balik() {
        let dir = crate::testutil::tempdir_aman();
        let pointer = dir.path().join("home.txt");
        let home = dir.path().join("data-pilihan");
        let projects = dir.path().join("www-pilihan");
        tulis_penunjuk(&pointer, &home, Some(&projects)).expect("tulis penunjuk");
        let hasil = baca_penunjuk(&pointer);
        assert!(hasil.masalah.is_none(), "{:?}", hasil.masalah);
        assert_eq!(hasil.home.as_deref(), Some(home.as_path()));
        assert_eq!(hasil.projects.as_deref(), Some(projects.as_path()));
        // Isinya satu baris jalur data, dan baris kedua opsional.
        let isi = std::fs::read_to_string(&pointer).expect("isi");
        assert_eq!(isi.lines().count(), 2, "{isi}");
    }

    #[test]
    fn penunjuk_relatif_atau_kosong_dilaporkan_bukan_ditebak() {
        let dir = crate::testutil::tempdir_aman();
        let pointer = dir.path().join("home.txt");
        // Relatif: ditolak saat ditulis.
        assert!(tulis_penunjuk(&pointer, Path::new("data"), None).is_err());
        // Isi yang bukan jalur absolut: dibaca sebagai masalah, bukan ditebak.
        std::fs::write(&pointer, "data\n").expect("tulis");
        let hasil = baca_penunjuk(&pointer);
        assert!(hasil.masalah.is_some(), "jalur relatif harus dilaporkan");
        assert!(hasil.home.is_none());
        // Berkas kosong: juga masalah.
        std::fs::write(&pointer, "\n\n").expect("tulis");
        assert!(baca_penunjuk(&pointer).masalah.is_some());
        // Berkas tidak ada: bukan masalah, pengguna belum pernah memilih.
        std::fs::remove_file(&pointer).expect("hapus");
        let hasil = baca_penunjuk(&pointer);
        assert!(hasil.masalah.is_none() && hasil.home.is_none());
    }

    #[test]
    fn ukuran_folder_menjumlahkan_isi() {
        let dir = crate::testutil::tempdir_aman();
        let folder = dir.path().join("data");
        std::fs::create_dir_all(folder.join("sub")).expect("sub");
        std::fs::write(folder.join("a.bin"), vec![0u8; 1000]).expect("a");
        std::fs::write(folder.join("sub/b.bin"), vec![0u8; 24]).expect("b");
        assert_eq!(ukuran_folder(&folder), 1024);
    }

    #[test]
    fn documents_kosong_atau_hilang_jatuh_ke_bawaan() {
        // Nilai kosong: bukan jalur, jadi None (pemanggil memakai Documents).
        let kosong = "HKEY_CURRENT_USER\\Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\User Shell Folders\r\n    Personal    REG_EXPAND_SZ    \r\n";
        assert!(urai_documents(kosong).is_none(), "nilai kosong bukan jalur");
        // Jalur relatif: ditolak, jangan sampai menghasilkan "Documents" relatif.
        let relatif = "    Personal    REG_EXPAND_SZ    Documents\r\n";
        assert!(urai_documents(relatif).is_none(), "jalur relatif ditolak");
        // Jalur absolut yang foldernya tidak ada: ditolak juga.
        let dir = crate::testutil::tempdir_aman();
        let hilang = dir.path().join("tidak-ada");
        let teks = format!("    Personal    REG_EXPAND_SZ    {}\r\n", hilang.display());
        assert!(
            urai_documents(&teks).is_none(),
            "folder yang tidak ada ditolak"
        );
        // Jalur absolut yang ada: dipakai.
        let teks = format!(
            "    Personal    REG_EXPAND_SZ    {}\r\n",
            dir.path().display()
        );
        assert_eq!(urai_documents(&teks).as_deref(), Some(dir.path()));
        // Tidak ada baris Personal sama sekali.
        assert!(urai_documents("tidak ada apa-apa\r\n").is_none());
    }

    #[test]
    fn documents_memperluas_variabel_registri() {
        let dir = crate::testutil::tempdir_aman();
        // Variabel yang pasti ada di mesin uji: HOME (Linux) atau USERPROFILE.
        let (nama, nilai) = if let Ok(home) = std::env::var("HOME") {
            ("HOME", home)
        } else {
            (
                "USERPROFILE",
                std::env::var("USERPROFILE").unwrap_or_default(),
            )
        };
        if nilai.is_empty() {
            return;
        }
        let teks = format!("    Personal    REG_EXPAND_SZ    %{nama}%\r\n");
        assert_eq!(
            urai_documents(&teks).as_deref(),
            Some(Path::new(&nilai)),
            "variabel harus diperluas dulu"
        );
        // Variabel yang tidak dikenal dibiarkan apa adanya, bukan dihapus.
        assert_eq!(perluas_env("%TIDAKADA_VAR%\\x"), "%TIDAKADA_VAR%\\x");
        let _ = dir;
    }

    /// Butir 5: kalau berkas sementara tidak bisa dibuat, pesannya harus
    /// menyebut berkas TUJUAN dan sebabnya, bukan nama berkas sementara.
    #[cfg(unix)]
    #[test]
    fn galat_tulis_atomik_menyebut_berkas_tujuan_bukan_berkas_sementara() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().expect("tempdir");
        let folder = dir.path().join("terkunci");
        std::fs::create_dir_all(&folder).expect("folder");
        let tujuan = folder.join("state.json");
        // Folder dibuat hanya-baca, jadi create_new di dalamnya ditolak.
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o555)).expect("chmod");

        let pesan = write_atomic(&tujuan, b"{}")
            .expect_err("menulis di folder hanya-baca harus gagal")
            .to_string();
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o755)).expect("chmod");

        assert!(
            pesan.contains("state.json"),
            "pesan harus menyebut berkas tujuan: {pesan}"
        );
        assert!(
            !pesan.contains(".larasan-"),
            "nama berkas sementara tidak boleh muncul di pesan: {pesan}"
        );
        assert!(
            pesan.to_lowercase().contains("permission") || pesan.to_lowercase().contains("denied"),
            "pesan harus menyebut sebabnya: {pesan}"
        );
    }

    #[test]
    fn galat_berkas_ditahan_program_lain_memberi_jalan_keluar() {
        let err = std::io::Error::from_raw_os_error(32);
        let pesan = pesan_galat_tulis(Path::new("C:/larasan/data/state.json"), &err);
        assert!(pesan.contains("another program"), "{pesan}");
        assert!(!pesan.contains("os error"), "{pesan}");
    }

    #[test]
    fn galat_disk_penuh_menyebut_ruang() {
        let err = std::io::Error::from(std::io::ErrorKind::StorageFull);
        let pesan = pesan_galat_tulis(Path::new("C:/larasan/data/state.json"), &err);
        assert!(pesan.contains("disk is full"), "{pesan}");
    }

    #[test]
    fn galat_izin_menyebut_read_only_dan_administrator() {
        let err = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
        let pesan = pesan_galat_tulis(Path::new("C:/Windows/System32/drivers/etc/hosts"), &err);
        assert!(pesan.contains("read-only"), "{pesan}");
        assert!(pesan.contains("Administrator"), "{pesan}");
    }

    #[test]
    fn galat_folder_tidak_bisa_dibuat_menyebut_langkahnya() {
        let err = std::io::Error::from_raw_os_error(5);
        let pesan =
            pesan_folder_tidak_bisa_dibuat(Path::new("C:/Program Files/Larasan/data"), &err);
        assert!(pesan.contains("move the Larasan folder"), "{pesan}");
    }
}
