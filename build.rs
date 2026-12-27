fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        if std::path::Path::new("assets/icon.ico").exists() { res.set_icon("assets/icon.ico"); }
        res.set("ProductName", "Ally FrameGen");
        res.set("FileDescription", "Ally FrameGen — Real-Time Game Frame Generation on AMD XDNA 2 NPU");
        if let Err(e) = res.compile() {
            eprintln!("cargo:warning=winresource failed: {e}");
        }
    }
}

