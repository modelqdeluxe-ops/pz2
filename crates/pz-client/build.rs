//! Los datos del motor en Windows (clic derecho, «Propiedades», «Detalles»): qué programa es.
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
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
