fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");

    #[cfg(windows)]
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icon.ico");
        let ver = option_env!("APP_VERSION").unwrap_or(env!("CARGO_PKG_VERSION"));
        res.set("ProductName", "LLMs Drive Analyzer");
        res.set(
            "FileDescription",
            "LLMs Drive Analyzer — Cross-platform AI Ecosystem, Config Doctor & Hardware Profiler",
        );
        res.set("OriginalFilename", "llms-drive-analyzer.exe");
        res.set("CompanyName", "leodamac");
        res.set("LegalCopyright", "MIT License");
        res.set("FileVersion", ver);
        res.set("ProductVersion", ver);
        res.compile()
            .expect("failed to compile Windows icon resource");
    }
}
