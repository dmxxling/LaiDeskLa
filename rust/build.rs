fn main() {
    let icon = std::path::PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap())
        .join("assets/app-icon.ico");
    println!("cargo:rerun-if-changed={}", icon.display());
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    if !icon.is_file() {
        panic!("application icon resource not found: {}", icon.display());
    }
    let crate_version = std::env::var("CARGO_PKG_VERSION").expect("Cargo must set package version");
    let file_version = format!("{crate_version}.0");
    let mut resource = winres::WindowsResource::new();
    resource
        .set_icon(icon.to_str().expect("icon path must be valid UTF-8"))
        .set("FileDescription", "LaiDeskLa 来桌面啦")
        .set("ProductName", "LaiDeskLa 来桌面啦")
        .set("FileVersion", &file_version)
        .set("ProductVersion", &file_version)
        .set("OriginalFilename", "LaiDeskLa.exe");
    let target_env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if target_env == "gnu" && std::env::var("HOST").ok() != std::env::var("TARGET").ok() {
        // Cross build (MinGW or gnullvm): use $WINDRES/$AR when set, else
        // prefer LLVM tools when present, else MinGW-prefixed names.
        fn on_path(name: &str) -> bool {
            std::env::var_os("PATH")
                .map(|paths| std::env::split_paths(&paths).any(|dir| dir.join(name).is_file()))
                .unwrap_or(false)
        }
        let windres = std::env::var("WINDRES").unwrap_or_else(|_| {
            if on_path("llvm-windres") {
                "llvm-windres".to_owned()
            } else {
                "x86_64-w64-mingw32-windres".to_owned()
            }
        });
        let ar = std::env::var("AR").unwrap_or_else(|_| {
            if on_path("llvm-ar") {
                "llvm-ar".to_owned()
            } else {
                "x86_64-w64-mingw32-ar".to_owned()
            }
        });
        resource.set_windres_path(&windres).set_ar_path(&ar);
    }
    if let Err(error) = resource.compile() {
        panic!("failed to embed LaiDeskLa 来桌面啦 icon/version resource: {error}");
    }
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("gnu") {
        // GNU ld may omit the resource-only object from winres' static archive
        // because it defines no referenced symbols. Link it as a direct object.
        let out_dir = std::env::var("OUT_DIR").expect("Cargo must set OUT_DIR");
        println!("cargo:rustc-link-arg-bins={out_dir}/resource.o");
    }
}
