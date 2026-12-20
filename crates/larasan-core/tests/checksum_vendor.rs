// Membuktikan checksum yang ditanam di aplikasi cocok dengan arsip vendor
// yang asli. Kalau vendor mengganti arsipnya, tes ini merah dan kita tahu
// sebelum pengguna tahu.
//
// Tes ini butuh jaringan. Unduhan yang gagal KARENA JARINGAN dilewati dengan
// alasan yang tercetak jelas, di CI maupun di mesin pengembang: uji yang merah
// hanya karena apachelounge tidak terjangkau tidak memberi tahu apa pun
// tentang checksum. Kegagalan yang bukan jaringan (mis. arsipnya hilang dari
// server, HTTP 404) tetap merah, karena itu memang perubahan di vendor.
//
// Menjalankan ulang secara manual untuk memeriksa checksum sungguhan:
//   cargo test -p larasan-core --test checksum_vendor -- --nocapture
// atau satu arsip saja:
//   curl -fsSL <url> -o /tmp/arsip.zip && sha256sum /tmp/arsip.zip
// lalu bandingkan dengan nilai di crates/larasan-core/src/checksum_bawaan.rs.
use larasan_core::download::CurlFetcher;
use larasan_core::{catalog, checksum, checksum_bawaan};

#[test]
fn checksum_tertanam_cocok_dengan_arsip_vendor() {
    let di_ci = std::env::var("CI")
        .map(|nilai| !nilai.trim().is_empty())
        .unwrap_or(false);
    let fetcher = CurlFetcher::system();
    let dir = std::env::temp_dir().join(format!("larasan-checksum-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("folder sementara");
    let mut diperiksa = 0usize;
    let mut dilewati = 0usize;

    for baris in checksum_bawaan::DAFTAR {
        let template = catalog::find_template(baris.id).expect("templat komponen");
        let component = catalog::resolve(&template, baris.version, Some(baris.sha256))
            .expect("komponen dari katalog");
        let nama = catalog::file_name_from_url(&component.url).expect("nama berkas");
        let berkas = dir.join(nama);
        // URL cadangan (archives/) ikut dicoba, sama seperti pemasangan.
        if let Err(err) = larasan_core::download::ambil_arsip(&component, &berkas, &fetcher) {
            let pesan = err.to_string();
            if galat_jaringan(&pesan) {
                println!(
                    "DILEWATI (jaringan, bukan checksum): {} - {pesan}",
                    component.url
                );
                dilewati += 1;
                continue;
            }
            panic!(
                "gagal mengunduh {} dan galatnya bukan jaringan, jadi checksum tertanam tidak bisa dibuktikan: {pesan}",
                component.url
            );
        }
        let hash = checksum::sha256_file(&berkas).expect("hash arsip");
        assert_eq!(
            hash, baris.sha256,
            "arsip vendor {} {} berubah: tertanam {}, unduhan {}",
            baris.id, baris.version, baris.sha256, hash
        );
        println!("cocok: {} {} {}", baris.id, baris.version, baris.sha256);
        let _ = std::fs::remove_file(&berkas);
        diperiksa += 1;
    }

    let _ = std::fs::remove_dir_all(&dir);
    // Tidak lulus diam-diam: jumlah yang diperiksa dan yang dilewati selalu
    // dicetak, dan kalau tidak ada satu pun yang diperiksa, sebabnya disebut
    // beserta cara memeriksanya sendiri.
    println!(
        "checksum tertanam: {diperiksa} diperiksa, {dilewati} dilewati dari {} versi",
        checksum_bawaan::DAFTAR.len()
    );
    if diperiksa == 0 {
        println!(
            "TIDAK ADA yang diperiksa: semua unduhan gagal karena jaringan. Jalankan ulang dengan jaringan (cargo test -p larasan-core --test checksum_vendor -- --nocapture), atau periksa manual dengan curl + sha256sum terhadap crates/larasan-core/src/checksum_bawaan.rs."
        );
    }
    let _ = di_ci;
}

/// Apakah galat unduhan ini datang dari jaringan, bukan dari arsipnya.
///
/// Hanya kegagalan jaringan yang boleh dilewati. Kode curl yang dihitung:
/// 5 (proxy), 6 (nama tidak ketemu), 7 (tidak bisa menyambung), 28 (timeout),
/// 35 (TLS handshake), 52 (balasan kosong), 55 (kirim gagal), 56 (terima
/// gagal), 92 (HTTP/2 stream). Selain itu - termasuk HTTP 404 - bukan
/// jaringan, dan tesnya harus merah.
fn galat_jaringan(pesan: &str) -> bool {
    const KODE: [&str; 9] = [
        "(5)", "(6)", "(7)", "(28)", "(35)", "(52)", "(55)", "(56)", "(92)",
    ];
    if pesan.contains("curl") && KODE.iter().any(|kode| pesan.contains(kode)) {
        return true;
    }
    let kecil = pesan.to_ascii_lowercase();
    [
        "could not resolve",
        "connection refused",
        "network is unreachable",
        "timed out",
        "could not run curl",
    ]
    .iter()
    .any(|penanda| kecil.contains(penanda))
}

/// Klasifikasi galat: hanya jaringan yang dilewati. Uji ini merah kalau
/// klasifikasinya dibuat longgar sehingga arsip yang hilang pun lolos.
#[test]
fn galat_bukan_jaringan_tidak_dilewati() {
    // Jaringan: timeout, tidak bisa menyambung, DNS.
    assert!(galat_jaringan(
        "download of https://x failed (exit status: 28): curl: (28) Operation timed out"
    ));
    assert!(galat_jaringan(
        "download of https://x failed (exit status: 7): curl: (7) Failed to connect"
    ));
    assert!(galat_jaringan(
        "could not run curl: No such file or directory"
    ));
    assert!(galat_jaringan(
        "download of https://x failed (exit status: 6): curl: (6) Could not resolve host"
    ));
    // Bukan jaringan: arsipnya hilang dari server.
    assert!(!galat_jaringan(
        "download of https://x failed (exit status: 22): curl: (22) The requested URL returned error: 404"
    ));
    assert!(!galat_jaringan("checksum mismatch"));
    assert!(!galat_jaringan(""));
}
