fn main() {
    // The deep iced layout and text stacks in unoptimized Windows builds
    // can exceed the default 1 MiB main thread stack.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc")
    {
        println!("cargo:rustc-link-arg-bins=/STACK:16777216");
        #[cfg(windows)]
        if env!("CARGO_PKG_NAME") == "keywave" {
            println!("cargo:rerun-if-changed=packaging/Keywave.ico");
            winresource::WindowsResource::new()
                .set_icon("packaging/Keywave.ico")
                .set("ProductName", "Keywave")
                .set("FileDescription", "Keywave")
                .compile()
                .expect("embed the Keywave icon");
        }
    }
}
