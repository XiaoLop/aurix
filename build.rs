fn main() {
    println!("cargo:rerun-if-changed=assets/setup-icon.ico");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=WINDRES");
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        winresource::WindowsResource::new()
            .set_icon("assets/setup-icon.ico")
            .set("FileDescription", "AURIX")
            .set("ProductName", "AURIX")
            .compile_for("aurix")
            .expect("failed to embed the AURIX application icon");
    }
}
