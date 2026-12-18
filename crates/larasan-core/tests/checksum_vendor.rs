// Membuktikan checksum yang ditanam di aplikasi cocok dengan arsip vendor
// yang asli. Kalau vendor mengganti arsipnya, tes ini merah dan kita tahu
// sebelum pengguna tahu.
//
// Tes ini butuh jaringan. Di CI ia wajib berjalan (gagal kalau unduhan tidak
// bisa); di mesin pengembang tanpa jaringan ia melewati versi itu dengan
// pesan, bukan lulus diam-diam.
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

    for baris in checksum_bawaan::DAFTAR {
        let template = catalog::find_template(baris.id).expect("templat komponen");
        let component = catalog::resolve(&template, baris.version, Some(baris.sha256))
            .expect("komponen dari katalog");
        let nama = catalog::file_name_from_url(&component.url).expect("nama berkas");
        let berkas = dir.join(nama);
        // URL cadangan (archives/) ikut dicoba, sama seperti pemasangan.
        if let Err(err) = larasan_core::download::ambil_arsip(&component, &berkas, &fetcher) {
            assert!(
                !di_ci,
                "gagal mengunduh {} di CI: {err}. Checksum tertanam tidak bisa dibuktikan.",
                component.url
            );
            println!("dilewati (di luar CI, tanpa jaringan): {}", component.url);
            continue;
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
    if di_ci {
        assert!(
            diperiksa >= checksum_bawaan::DAFTAR.len(),
            "hanya {diperiksa} dari {} versi yang diperiksa di CI",
            checksum_bawaan::DAFTAR.len()
        );
    }
}
