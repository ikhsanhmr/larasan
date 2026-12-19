# Paket gerbang Larasan

Cabang ini hanya menyimpan paket gerbang penerimaan Larasan, supaya berkas ujinya
tidak pernah masuk ke pohon kerja cabang fitur. Berkas gerbang sendiri tidak boleh
di-commit ke cabang kerja: `cargo clippy --all-targets -D warnings` gagal pada
berkas gerbang itu, sehingga job clippy akan merah karena alat ujinya, bukan
karena produknya.

- `gerbang-larasan-52c0bc31-v3.zip` - paket gerbang v3 (skrip `jalankan-gerbang.sh`,
  22 berkas uji, `common-mod.rs`, `fixtures/` 18 berkas PEM, `CATATAN.md`).
  sha256 paket: `4120ecc8f720c1b00ce007edc86b5d8259032926adc7c0235287520682c4318e`
  sha256 skrip `jalankan-gerbang.sh` di dalamnya: `5ddbb2d83e93e1c419f48e1999573c439a5d84a61421605336725b7935eaec47`

Job "Gerbang Windows" di workflow CI mengambil paket ini lewat `actions/checkout`
dengan ref commit cabang ini, memeriksa sha256-nya, lalu menyalin berkas uji ke
`crates/larasan-core/tests` hanya di dalam runner.
