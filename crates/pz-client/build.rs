//! Los datos del motor en Windows (clic derecho, «Propiedades», «Detalles»): qué programa es.
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    // `the_powerful_card` in `main.rs`: seen from outside the program.
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        for what in ["NvOptimusEnablement", "AmdPowerXpressRequestHighPerformance"] {
            println!("cargo:rustc-link-arg-bins=/EXPORT:{what},DATA");
        }
    }
    #[cfg(windows)]
    {
        let mut recurso = winresource::WindowsResource::new();
        recurso.set("FileDescription", "Motor de Majestic Z para Project Zomboid (pz-rs)");
        recurso.set("ProductName", "Majestic Z");
        recurso.set("OriginalFilename", "pz-client.exe");
        recurso.set("LegalCopyright", "Licencia MIT");
        recurso.compile().expect("los datos del .exe");
    }
}
