fn main() {
    println!("cargo:rerun-if-changed=assets/setup-icon.ico");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=WINDRES");
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        winresource::WindowsResource::new()
            .set_icon("assets/setup-icon.ico")
            .set("FileDescription", "XL Tools")
            .set("ProductName", "XL Tools")
            .compile_for("xl-tools")
            .expect("failed to embed the XL Tools application icon");
    }
}
