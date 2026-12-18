//! Tes adversarial dari audit keamanan independen atas jalur repair.
//!
//! Berkas ini berasal dari audit yang dijalankan pada a484ded. Sebagian tes
//! menuliskan keadaan BUG sebagai perilaku yang diharapkan; tes yang cacatnya
//! sudah diperbaiki di sini dibalik supaya sekarang mengunci perilaku yang
//! benar, dan namanya diberi catatan. Tes lain dibiarkan apa adanya sebagai
//! penjaga regresi.

//! Uji adversarial jalur repair (audit keamanan, bukan tes milik proyek).
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use larasan_core::catalog;
use larasan_core::download::{self, Prepared};
use larasan_core::engine::Larasan;
use larasan_core::paths::Layout;
use larasan_core::state::State;

fn zip_bytes(entries: &[(&str, &[u8], u32)]) -> Vec<u8> {
    let mut buf = std::io::Cursor::new(Vec::new());
    {
        let mut w = zip::ZipWriter::new(&mut buf);
        for (name, content, mode) in entries {
            let opts = zip::write::SimpleFileOptions::default().unix_permissions(*mode);
            w.start_file(*name, opts).unwrap();
            w.write_all(content).unwrap();
        }
        w.finish().unwrap();
    }
    buf.into_inner()
}

fn walk(dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    if let Ok(rd) = fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                out.extend(
                    walk(&p)
                        .into_iter()
                        .map(|n| format!("{}/{}", e.file_name().to_string_lossy(), n)),
                );
            } else {
                out.push(e.file_name().to_string_lossy().to_string());
            }
        }
    }
    out
}

#[test]
fn t1_zip_menolak_entri_keluar_folder() {
    let base = tempfile::tempdir().unwrap();
    let luar = base.path().join("luar");
    fs::create_dir_all(&luar).unwrap();
    let abs = format!("{}/luar/abs.txt", base.path().display());
    let kasus = vec![
        "../luar/parent.txt".to_string(),
        "sub/../../luar/nested.txt".to_string(),
        abs,
        "sub/./biasa.txt".to_string(),
        "..\\luar\\backslash.txt".to_string(),
        "C:/luar/drive.txt".to_string(),
        "\\\\srv\\share\\unc.txt".to_string(),
    ];
    for nama in kasus {
        let dest = base.path().join("dest");
        let _ = fs::remove_dir_all(&dest);
        let bytes = zip_bytes(&[
            ("ok.txt", b"isi", 0o100644),
            (nama.as_str(), b"pwn", 0o100644),
        ]);
        let arsip = base.path().join("x.zip");
        fs::write(&arsip, &bytes).unwrap();
        let hasil = download::extract_zip(&arsip, &dest);
        let ditulis: Vec<String> = walk(&dest);
        println!(
            "ENTRI {nama:?} => {:?} | dest={:?}",
            hasil.as_ref().map(|n| *n).map_err(|e| e.to_string()),
            ditulis
        );
    }
    assert!(!luar.join("parent.txt").exists());
    assert!(!luar.join("nested.txt").exists());
    assert!(!luar.join("abs.txt").exists());
}

#[test]
fn t2_zip_symlink_jadi_berkas_biasa() {
    let base = tempfile::tempdir().unwrap();
    let dest = base.path().join("dest");
    let luar = base.path().join("luar");
    fs::create_dir_all(&luar).unwrap();
    let bytes = zip_bytes(&[
        ("link", b"../../luar/target.txt", 0o120777),
        ("dirlink", b"/etc", 0o120777),
        ("modules/mod_x.so", b"stub", 0o100644),
    ]);
    let arsip = base.path().join("s.zip");
    fs::write(&arsip, &bytes).unwrap();
    let hasil = download::extract_zip(&arsip, &dest);
    println!(
        "HASIL ekstrak zip symlink: {:?}",
        hasil.as_ref().map(|n| *n).map_err(|e| e.to_string())
    );
    let link = dest.join("link");
    let md = fs::symlink_metadata(&link).unwrap();
    println!(
        "link: is_symlink={} is_file={} isi={:?}",
        md.file_type().is_symlink(),
        md.is_file(),
        fs::read_to_string(&link).unwrap_or_default()
    );
    assert!(!md.file_type().is_symlink());
}

#[test]
fn t3_targz_menolak_symlink() {
    let base = tempfile::tempdir().unwrap();
    let dest = base.path().join("dest");
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    {
        let mut b = tar::Builder::new(&mut gz);
        let mut h = tar::Header::new_gnu();
        h.set_entry_type(tar::EntryType::Symlink);
        h.set_size(0);
        h.set_mode(0o777);
        h.set_path("link").unwrap();
        h.set_link_name("../../luar/x").unwrap();
        h.set_cksum();
        b.append(&h, std::io::empty()).unwrap();
        b.finish().unwrap();
    }
    let arsip = base.path().join("t.tar.gz");
    fs::write(&arsip, gz.finish().unwrap()).unwrap();
    let hasil = download::extract_tar_gz(&arsip, &dest);
    println!(
        "HASIL ekstrak tar.gz symlink: {:?}",
        hasil.as_ref().map(|n| *n).map_err(|e| e.to_string())
    );
    assert!(hasil.is_err());
}

fn engine(dir: &Path) -> Larasan {
    let layout = Layout::new(dir);
    layout.ensure().unwrap();
    let mut state = State::default();
    state.settings.hosts_path = Some(dir.join("hosts-uji"));
    state.save(&layout.state_file()).unwrap();
    Larasan::open(layout).unwrap()
}

fn apache_lama(e: &mut Larasan, versi: &str) -> PathBuf {
    let d = e.layout().component_version_dir("apache", versi);
    fs::create_dir_all(d.join("bin")).unwrap();
    fs::create_dir_all(d.join("conf")).unwrap();
    fs::create_dir_all(d.join("modules")).unwrap();
    fs::write(d.join("bin/httpd.exe"), "stub").unwrap();
    fs::write(
        d.join("conf/httpd.conf"),
        "ServerRoot \"C:/Apache24\"\nListen 80\n",
    )
    .unwrap();
    fs::write(d.join("modules/mod_rewrite.so"), "stub").unwrap();
    fs::write(d.join("PENANDA-LAMA.txt"), "versi lama").unwrap();
    {
        let c = e.state_mut().components.entry("apache".into()).or_default();
        c.versions = vec![versi.to_string()];
        c.active = Some(versi.to_string());
    }
    e.save().unwrap();
    d
}

fn paket_apache(e: &Larasan, versi: &str, modul: usize, tandai: &str) -> Prepared {
    let mut entries: Vec<(String, Vec<u8>, u32)> = vec![
        (
            "Apache24/bin/httpd.exe".into(),
            b"exe baru".to_vec(),
            0o100644,
        ),
        (
            "Apache24/conf/httpd.conf".into(),
            b"ServerRoot \"C:/Apache24\"\nListen 80\n".to_vec(),
            0o100644,
        ),
    ];
    for i in 0..modul {
        entries.push((
            format!("Apache24/modules/mod_m{i}.so"),
            b"so baru".to_vec(),
            0o100644,
        ));
    }
    entries.push((
        format!("Apache24/BARU-{tandai}.txt"),
        b"baru".to_vec(),
        0o100644,
    ));
    let refs: Vec<(&str, &[u8], u32)> = entries
        .iter()
        .map(|(n, c, m)| (n.as_str(), c.as_slice(), *m))
        .collect();
    let bytes = zip_bytes(&refs);
    let path = e.layout().tmp().join(format!("apache-{versi}-paket.zip"));
    fs::write(&path, bytes).unwrap();
    Prepared {
        path,
        file_name: "paket.zip".into(),
        checksum: "0".repeat(64),
        url: "https://contoh.invalid/paket.zip".into(),
    }
}

fn komponen(versi: &str) -> larasan_core::catalog::Component {
    let t = catalog::find_template("apache").unwrap();
    catalog::resolve(&t, versi, Some(&"0".repeat(64))).unwrap()
}

#[test]
fn t4_repair_berhasil_menukar_folder() {
    let dir = tempfile::tempdir().unwrap();
    let mut e = engine(dir.path());
    let versi = "2.4.72-261209";
    let lama = apache_lama(&mut e, versi);
    let prepared = paket_apache(&e, versi, 3, "SUKSES");
    let r = e.repair_prepared(&komponen(versi), &prepared);
    println!(
        "repair: {:?}",
        r.as_ref()
            .map(|x| format!("{:?}", x))
            .map_err(|x| x.to_string())
    );
    println!("isi folder versi sesudah repair: {:?}", walk(&lama));
    println!(
        "sisa di induk: {:?}",
        walk(lama.parent().unwrap().to_path_buf().as_path())
    );
    assert!(lama.join("BARU-SUKSES.txt").exists());
    assert!(!lama.join("PENANDA-LAMA.txt").exists());
}

#[test]
fn t5_paket_tidak_lengkap_tidak_menukar() {
    let dir = tempfile::tempdir().unwrap();
    let mut e = engine(dir.path());
    let versi = "2.4.72-261209";
    let lama = apache_lama(&mut e, versi);
    let prepared = paket_apache(&e, versi, 0, "GAGAL");
    let r = e.repair_prepared(&komponen(versi), &prepared);
    println!(
        "repair paket tanpa modul: {:?}",
        r.as_ref()
            .map(|x| format!("{:?}", x))
            .map_err(|x| x.to_string())
    );
    println!("isi folder versi: {:?}", walk(&lama));
    assert!(lama.join("PENANDA-LAMA.txt").exists());
}

#[cfg(unix)]
#[cfg(unix)]
#[test]
fn t6_folder_sementara_berupa_berkas_dan_cadangan_symlink() {
    let dir = tempfile::tempdir().unwrap();
    let mut e = engine(dir.path());
    let versi = "2.4.72-261209";
    let lama = apache_lama(&mut e, versi);
    let induk = lama.parent().unwrap().to_path_buf();
    fs::write(
        induk.join(format!(".repair-apache-{versi}")),
        "bukan folder",
    )
    .unwrap();
    let prepared = paket_apache(&e, versi, 3, "S1");
    let r = e.repair_prepared(&komponen(versi), &prepared);
    println!(
        "T6a sementara=berkas: {:?}",
        r.as_ref()
            .map(|x| format!("{:?}", x))
            .map_err(|x| x.to_string())
    );
    assert!(lama.join("PENANDA-LAMA.txt").exists());
    fs::remove_file(induk.join(format!(".repair-apache-{versi}"))).unwrap();

    let luar = dir.path().join("luar-cadangan");
    fs::create_dir_all(&luar).unwrap();
    fs::write(luar.join("berharga.txt"), "jangan dihapus").unwrap();
    std::os::unix::fs::symlink(&luar, induk.join(format!(".lama-apache-{versi}"))).unwrap();
    let prepared = paket_apache(&e, versi, 3, "S2");
    let r = e.repair_prepared(&komponen(versi), &prepared);
    println!(
        "T6b cadangan=symlink: {:?}",
        r.as_ref()
            .map(|x| format!("{:?}", x))
            .map_err(|e| e.to_string())
    );
    println!(
        "folder luar masih ada: {} isi: {:?}",
        luar.exists(),
        walk(&luar)
    );
    println!("isi folder versi: {:?}", walk(&lama));
}

/// Dibalik sesudah diperbaiki: versi yang seluruhnya titik sekarang DITOLAK
/// (dulu diterima lalu gagal saat rename dengan pesan sistem). Bagian tes lama
/// yang memanggil repair dengan versi ".." tidak bisa dijalankan lagi, karena
/// versi itu tidak pernah sampai ke repair.
#[test]
fn t7_versi_titik_titik() {
    let t = catalog::find_template("apache").unwrap();
    for v in ["..", ".", "...", "../luar"] {
        let r = catalog::resolve(&t, v, Some(&"0".repeat(64)));
        println!(
            "resolve({v:?}) => {:?}",
            r.as_ref()
                .map(|c| c.version.clone())
                .map_err(|e| e.to_string())
        );
        assert!(r.is_err(), "versi {v:?} harus ditolak");
    }
}

#[test]
fn t8_conf_utama_dipakai_ulang_tanpa_periksa_listen() {
    let dir = tempfile::tempdir().unwrap();
    let mut e = engine(dir.path());
    let versi = "2.4.72-261209";
    let d = e.layout().component_version_dir("apache", versi);
    fs::create_dir_all(d.join("bin")).unwrap();
    fs::create_dir_all(d.join("conf")).unwrap();
    fs::create_dir_all(d.join("modules")).unwrap();
    fs::write(d.join("bin/httpd.exe"), "stub").unwrap();
    let vendor = "ServerRoot \"C:/Apache24\"\nListen 80\nLoadModule rewrite_module modules/mod_rewrite.so\nLoadModule proxy_module modules/mod_proxy.so\nLoadModule proxy_fcgi_module modules/mod_proxy_fcgi.so\nLoadModule headers_module modules/mod_headers.so\nLoadModule ssl_module modules/mod_ssl.so\nLoadModule socache_shmcb_module modules/mod_socache_shmcb.so\n";
    fs::write(d.join("conf/httpd.conf"), vendor).unwrap();
    for m in [
        "mod_rewrite.so",
        "mod_proxy.so",
        "mod_proxy_fcgi.so",
        "mod_headers.so",
        "mod_ssl.so",
        "mod_socache_shmcb.so",
    ] {
        fs::write(d.join("modules").join(m), "stub").unwrap();
    }
    {
        let c = e.state_mut().components.entry("apache".into()).or_default();
        c.versions = vec![versi.to_string()];
        c.active = Some(versi.to_string());
    }
    let target = e.layout().etc().join("apache").join("httpd.conf");
    e.rebuild_specs();
    let awal = fs::read_to_string(&target).unwrap_or_default();
    println!("--- conf awal (dibuat Larasan) ---\n{awal}");
    let disunting = awal.replace("Listen 127.0.0.1:80", "Listen 0.0.0.0:80");
    fs::write(&target, &disunting).unwrap();
    let r = e.rebuild_specs();
    let sesudah = fs::read_to_string(&target).unwrap();
    println!("rebuild catatan: {:?}", r);
    println!("--- conf sesudah rebuild ---\n{sesudah}");
    // Dibalik sesudah diperbaiki: conf terkelola yang disunting tangan harus
    // dikembalikan ke loopback, bukan dipakai apa adanya.
    assert!(
        !sesudah.contains("0.0.0.0:80"),
        "conf terkelola dengan Listen 0.0.0.0 harus dikembalikan ke loopback, isinya: {sesudah}"
    );
}

#[test]
fn t9_include_berupa_folder_tidak_dipindai() {
    let dir = tempfile::tempdir().unwrap();
    let mut e = engine(dir.path());
    let versi = "2.4.72-261209";
    let d = e.layout().component_version_dir("apache", versi);
    fs::create_dir_all(d.join("bin")).unwrap();
    fs::create_dir_all(d.join("conf/extra")).unwrap();
    fs::create_dir_all(d.join("modules")).unwrap();
    fs::write(d.join("bin/httpd.exe"), "stub").unwrap();
    fs::write(
        d.join("conf/httpd.conf"),
        "ServerRoot \"C:/Apache24\"\nListen 80\n",
    )
    .unwrap();
    for m in [
        "mod_rewrite.so",
        "mod_proxy.so",
        "mod_proxy_fcgi.so",
        "mod_headers.so",
        "mod_ssl.so",
        "mod_socache_shmcb.so",
    ] {
        fs::write(d.join("modules").join(m), "stub").unwrap();
    }
    fs::write(
        d.join("conf/extra/httpd-ssl.conf"),
        "Listen 443\n<VirtualHost *:443>\n</VirtualHost>\n",
    )
    .unwrap();
    {
        let c = e.state_mut().components.entry("apache".into()).or_default();
        c.versions = vec![versi.to_string()];
        c.active = Some(versi.to_string());
    }
    let target = e.layout().etc().join("apache").join("httpd.conf");
    fs::create_dir_all(target.parent().unwrap()).unwrap();
    let modul = "LoadModule rewrite_module modules/mod_rewrite.so\nLoadModule proxy_module modules/mod_proxy.so\nLoadModule proxy_fcgi_module modules/mod_proxy_fcgi.so\nLoadModule headers_module modules/mod_headers.so\nLoadModule ssl_module modules/mod_ssl.so\nLoadModule socache_shmcb_module modules/mod_socache_shmcb.so\n";
    let dasi = format!(
        "ServerRoot \"{}\"\nListen 127.0.0.1:80\n{modul}Include conf/extra\n",
        e.layout().config_path(&d)
    );
    fs::write(&target, &dasi).unwrap();
    let r = e.rebuild_specs();
    let sesudah = fs::read_to_string(&target).unwrap();
    let extra = fs::read_to_string(d.join("conf/extra/httpd-ssl.conf")).unwrap();
    println!(
        "[folder] conf dipakai ulang? {}",
        sesudah.contains("Include conf/extra")
    );
    println!("[folder] catatan={:?}", r);
    println!("[folder] isi httpd-ssl.conf: {extra:?}");

    let wild = format!(
        "ServerRoot \"{}\"\nListen 127.0.0.1:80\n{modul}Include conf/extra/*.conf\n",
        e.layout().config_path(&d)
    );
    fs::write(&target, &wild).unwrap();
    fs::write(
        d.join("conf/extra/httpd-ssl.conf"),
        "Listen 443\n<VirtualHost *:443>\n</VirtualHost>\n",
    )
    .unwrap();
    let r2 = e.rebuild_specs();
    let sesudah2 = fs::read_to_string(&target).unwrap();
    let extra2 = fs::read_to_string(d.join("conf/extra/httpd-ssl.conf")).unwrap();
    println!(
        "[wildcard] conf dipakai ulang? {}",
        sesudah2.contains("Include conf/extra/*.conf")
    );
    println!("[wildcard] catatan={:?}", r2);
    println!("[wildcard] isi httpd-ssl.conf: {extra2:?}");
}

#[cfg(unix)]
#[test]
fn t10_include_diarahkan_ke_berkas_di_luar_folder_konfigurasi() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let mut e = engine(dir.path());
    let versi = "2.4.72-261209";
    let d = e.layout().component_version_dir("apache", versi);
    fs::create_dir_all(d.join("bin")).unwrap();
    fs::create_dir_all(d.join("conf")).unwrap();
    fs::create_dir_all(d.join("modules")).unwrap();
    fs::write(d.join("bin/httpd.exe"), "stub").unwrap();
    fs::write(
        d.join("conf/httpd.conf"),
        "ServerRoot \"C:/Apache24\"\nListen 80\n",
    )
    .unwrap();
    for m in [
        "mod_rewrite.so",
        "mod_proxy.so",
        "mod_proxy_fcgi.so",
        "mod_headers.so",
        "mod_ssl.so",
        "mod_socache_shmcb.so",
    ] {
        fs::write(d.join("modules").join(m), "stub").unwrap();
    }
    {
        let c = e.state_mut().components.entry("apache".into()).or_default();
        c.versions = vec![versi.to_string()];
        c.active = Some(versi.to_string());
    }
    // berkas di luar folder aplikasi sama sekali
    let luar = dir
        .path()
        .parent()
        .unwrap()
        .join(format!("luar-{}.conf", std::process::id()));
    fs::write(&luar, "Listen 9999\n# catatan pengguna yang harus utuh\n").unwrap();
    fs::set_permissions(&luar, fs::Permissions::from_mode(0o600)).unwrap();
    let ino_sebelum = std::os::unix::fs::MetadataExt::ino(&fs::metadata(&luar).unwrap());
    println!("berkas luar: {luar:?} mode=600 inode={ino_sebelum}");

    let target = e.layout().etc().join("apache").join("httpd.conf");
    fs::create_dir_all(target.parent().unwrap()).unwrap();
    let modul = "LoadModule rewrite_module modules/mod_rewrite.so\nLoadModule proxy_module modules/mod_proxy.so\nLoadModule proxy_fcgi_module modules/mod_proxy_fcgi.so\nLoadModule headers_module modules/mod_headers.so\nLoadModule ssl_module modules/mod_ssl.so\nLoadModule socache_shmcb_module modules/mod_socache_shmcb.so\n";
    let isi = format!(
        "ServerRoot \"{}\"\nListen 127.0.0.1:80\n{modul}Include \"{}\"\n",
        e.layout().config_path(&d),
        luar.display()
    );
    fs::write(&target, &isi).unwrap();
    let r = e.rebuild_specs();
    let sesudah = fs::read_to_string(&luar).unwrap();
    let md = fs::metadata(&luar).unwrap();
    println!("catatan rebuild: {r:?}");
    println!(
        "berkas luar sesudah: {sesudah:?} mode={:o} inode={}",
        md.permissions().mode() & 0o777,
        std::os::unix::fs::MetadataExt::ino(&md)
    );
    let _ = fs::remove_file(&luar);
}

#[test]
fn t11_nama_entri_aneh() {
    let base = tempfile::tempdir().unwrap();
    let abs = format!("{}/luar", base.path().display());
    let kasus = vec![
        "..",
        ".",
        "",
        "a//b.txt",
        "a/./../b.txt",
        "sub/..",
        "modules/mod_x.so/",
        "C:",
        "a/b/../../../luar/x.txt",
        abs.as_str(),
    ];
    for nama in kasus {
        let dest = base.path().join("dest");
        let _ = fs::remove_dir_all(&dest);
        let bytes = zip_bytes(&[(nama, b"pwn", 0o100644)]);
        let arsip = base.path().join("y.zip");
        fs::write(&arsip, &bytes).unwrap();
        let hasil = download::extract_zip(&arsip, &dest);
        println!(
            "ENTRI {nama:?} => {:?} isi dest={:?}",
            hasil.as_ref().map(|n| *n).map_err(|e| e.to_string()),
            walk(&dest)
        );
    }
    println!("luar ada? {}", base.path().join("luar").exists());
}
