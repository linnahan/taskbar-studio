fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=app.manifest");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icon.ico");
        // The manifest is applied with embed-manifest (or none at all); winresource's
        // own manifest embedding produced an invalid side-by-side configuration on
        // our toolchain, so we leave it out here.
        res.set("ProductName", "Taskbar Studio");
        res.set("FileDescription", "Taskbar Studio - 任务栏工坊");
        res.set("CompanyName", "Taskbar Studio");
        res.set("OriginalFilename", "TaskbarStudio.exe");
        let _ = res.compile();
    }
}
