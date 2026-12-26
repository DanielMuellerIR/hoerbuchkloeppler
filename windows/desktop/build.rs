fn main() {
    println!("cargo:rerun-if-changed=../ui");
    println!("cargo:rerun-if-changed=app.manifest");
    let attrs = tauri_build::WindowsAttributes::new().app_manifest(include_str!("app.manifest"));
    tauri_build::try_build(tauri_build::Attributes::new().windows_attributes(attrs))
        .expect("Fehler beim Einbetten von Oberfläche und Manifest");
}
