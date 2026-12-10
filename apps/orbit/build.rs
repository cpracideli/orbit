fn main() {
    println!("cargo:rerun-if-changed=../../assets/icons/orbit.ico");

    #[cfg(windows)]
    {
        if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
            let mut res = winresource::WindowsResource::new();
            res.set_icon("../../assets/icons/orbit.ico");
            res.set("ProductName", "Orbit");
            res.set("FileDescription", "Orbit Native Terminal");
            res.set("OriginalFilename", "orbit.exe");
            res.set("InternalName", "orbit");
            res.compile()
                .expect("failed to embed Windows application icon resource");
        }
    }
}
