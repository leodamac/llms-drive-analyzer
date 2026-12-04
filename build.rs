fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");

    #[cfg(windows)]
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icon.ico");
        res.set("ProductName", "Drive Analyzer");
        res.set("FileDescription", "Drive Analyzer — Disk Space & Duplicate Cleaner");
        res.set("OriginalFilename", "drive-analyzer.exe");
        res.compile()
            .expect("failed to compile Windows icon resource");
    }
}
