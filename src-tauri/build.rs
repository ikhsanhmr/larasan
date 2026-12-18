fn main() {
    // B-20: tanpa manifest ini Larasan tidak pernah meminta hak Administrator,
    // padahal ia menulis blok hosts dan memakai port 80/443. Tanpa hak itu,
    // start pertama di mesin bersih terlihat rusak sejak awal.
    let attributes = tauri_build::Attributes::new().windows_attributes(
        tauri_build::WindowsAttributes::new().app_manifest(include_str!("app.manifest")),
    );
    tauri_build::try_build(attributes).expect("failed to run tauri build script");
}
