//! Uji ujung-ke-ujung di Windows: pasang Apache dan MariaDB dari manifes resmi
//! vendor, nyalakan lewat engine, lalu buktikan port 80 dan 3306 benar-benar
//! listen dan prosesnya masih hidup beberapa detik kemudian.
//!
//! Tes ini meniru bug yang dilaporkan pemilik 22 Des: Apache berhenti sebelum
//! port 80 siap ("Cannot load modules/mod_access_compat.so"), dan MySQL tidak
//! bereaksi sama sekali saat Start diklik. Karena itu yang diperiksa bukan
//! "start_service mengembalikan Ok", melainkan soket yang benar-benar terbuka.
//!
//! Di Linux tes ini tidak melakukan apa pun: komponen yang dipasang adalah
//! build Windows, dan seluruh jalurnya khusus Windows.

use std::net::TcpStream;
use std::time::{Duration, Instant};

use larasan_core::download::CurlFetcher;
use larasan_core::engine::Larasan;
use larasan_core::Layout;

/// Menunggu sampai port benar-benar menerima koneksi.
fn tunggu_port(port: u16, batas: Duration) -> bool {
    let mulai = Instant::now();
    while mulai.elapsed() < batas {
        if TcpStream::connect(("127.0.0.1", port)).is_ok() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    false
}

fn port_terbuka(port: u16) -> bool {
    TcpStream::connect(("127.0.0.1", port)).is_ok()
}

#[test]
fn apache_dan_mysql_bawaan_benar_benar_menyala() {
    if !cfg!(windows) {
        return;
    }

    let akar = tempfile::tempdir().expect("folder sementara untuk uji");
    let layout = Layout::new(akar.path().join("larasan"));
    let mut engine = Larasan::open(layout).expect("engine terbuka");
    let fetcher = CurlFetcher::system();

    // Manifes resmi vendor: Apache Lounge, windows.php.net, archive.mariadb.org.
    let items = engine
        .bootstrap_items(&fetcher)
        .expect("manifes vendor terbaca");
    for id in ["apache", "mariadb"] {
        let item = items
            .iter()
            .find(|item| item.id == id)
            .unwrap_or_else(|| panic!("komponen {id} tidak ada di manifes vendor"));
        engine
            .bootstrap_install(item, &fetcher)
            .unwrap_or_else(|err| panic!("komponen {id} gagal dipasang: {err}"));
    }

    // Susunan service dibangun ulang, persis seperti sesudah komponen dipasang.
    engine.rebuild_specs();

    engine
        .start_service("apache")
        .unwrap_or_else(|err| panic!("Apache gagal dinyalakan: {err}"));
    engine
        .start_service("mysql")
        .unwrap_or_else(|err| panic!("MySQL/MariaDB gagal dinyalakan: {err}"));

    assert!(
        tunggu_port(80, Duration::from_secs(60)),
        "port 80 tidak pernah listen sesudah Apache dinyalakan"
    );
    assert!(
        tunggu_port(3306, Duration::from_secs(60)),
        "port 3306 tidak pernah listen sesudah MySQL/MariaDB dinyalakan"
    );

    // Proses yang langsung mati sesudah sempat listen tetap harus ketahuan.
    std::thread::sleep(Duration::from_secs(5));
    assert!(
        port_terbuka(80),
        "Apache berhenti lagi dalam 5 detik sesudah port 80 terbuka"
    );
    assert!(
        port_terbuka(3306),
        "MySQL/MariaDB berhenti lagi dalam 5 detik sesudah port 3306 terbuka"
    );

    let status = engine.services();
    let apache = status.iter().find(|s| s.id == "apache");
    let mysql = status.iter().find(|s| s.id == "mysql");
    assert!(
        apache.is_some_and(|s| s.running),
        "panel tidak melaporkan Apache menyala padahal port 80 terbuka"
    );
    assert!(
        mysql.is_some_and(|s| s.running),
        "panel tidak melaporkan MySQL menyala padahal port 3306 terbuka"
    );

    // Entri ngrok tidak boleh lagi muncul sebagai service di panel (laporan
    // pemilik 22 Des). Kode tunnel-nya tetap ada, hanya tidak didaftarkan.
    assert!(
        status.iter().all(|s| !s.id.contains("ngrok")),
        "entri ngrok masih muncul di daftar service: {:?}",
        status.iter().map(|s| s.id.clone()).collect::<Vec<_>>()
    );

    engine.stop_all();
}
