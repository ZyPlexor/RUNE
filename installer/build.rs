fn main() {
    println!("cargo:rerun-if-changed=../assets/rune.ico");
    #[cfg(windows)] {
        let mut resource = winresource::WindowsResource::new();
        resource.set_icon("../assets/rune.ico");
        resource.set("ProductName", "RUNE Setup");
        resource.set("FileDescription", "Instalador de RUNE");
        resource.compile().expect("No se pudo incrustar el icono de RUNE");
    }
}
